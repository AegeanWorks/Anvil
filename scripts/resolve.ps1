# Resolve one ambiguous family at a larger sample size. A confirmation measures
# every fresh family at the same n, so a family whose baseline sits near a floor
# can report a -5pp dip that is only a few items and cannot be adjudicated. This
# measures that one family at an explicitly larger n on both arms with the same
# seed (so the arms are paired) and reports the paired statistics, which is the
# closest thing to a decisive answer the instrument can give (ADR-136).
param(
    [Parameter(Mandatory = $true)][string]$Name,
    [Parameter(Mandatory = $true)][string]$Family,
    [string]$Wave = 'wave21',
    # "gen/comprehension" or "cal/comprehension"; the surface selects the
    # calibrated generator and which report directory is read.
    [int]$Items = 200,
    # Per-request probe and grader timeout. Code-long items are long
    # generations, so a high-n run needs more headroom than the confirmation's
    # 300s default (a single slow grade otherwise fails the whole arm).
    [int]$TimeoutMs = 600000,
    [int]$Threads = 8
)
. "$PSScriptRoot\lib.ps1"
Set-Location $Root
$surface, $category = $Family -split '/'
if ($surface -notin 'gen', 'cal') { throw "Family must start with 'gen/' or 'cal/', got '$Family'" }
if (-not $category) { throw "Family must name a category, e.g. cal/comprehension" }
$model = Join-Path $Root ("runs\{0}\keep-{1}.gguf" -f $Wave, $Name)
if (-not (Test-Path $model)) { throw "missing $model; rebuild it from its spec chain first (scripts/rebuild.ps1)" }
$dir = Join-Path $Root ("runs\{0}\resolve-{1}-{2}-{3}" -f $Wave, $Name, $surface, $category)
New-Item -ItemType Directory -Force $dir | Out-Null
$url = @{ before = "http://127.0.0.1:$IncumbentPort/v1/chat/completions"; after = "http://127.0.0.1:$CandidatePort/v1/chat/completions" }

function Resolve-Arm([string]$ArmName, [string]$Seed) {
    $out = Join-Path $dir "$ArmName.json"
    $armArgs = @('probe-exam', '--generate', '--category', $category, '--count', "$Items", '--probe-http', $url[$ArmName],
        '--grader', 'node probes/grade_checks.mjs', '--rust-grading', '--persistent-grading', '--deterministic',
        '--timeout-ms', "$TimeoutMs", '--out', $out)
    if ($surface -eq 'cal') { $armArgs += '--calibrated' }
    $armArgs += $(if ($Seed) { @('--seed', $Seed) } else { @('--random-seed') })
    Invoke-Anvil $armArgs | Out-Null
    Get-Content $out -Raw | ConvertFrom-Json
}

$inc = $null
$cand = $null
try {
    $inc = Start-Llama $Incumbent $IncumbentPort $Threads
    $cand = Start-Llama $model $CandidatePort $Threads
    # One OS-drawn seed, reused by the second arm, so the arms see identical
    # items and the paired test is legitimate (ADR-112).
    $first = Resolve-Arm 'before' $null
    $seed = "$($first.seed)"
    $second = Resolve-Arm 'after' $seed
    foreach ($report in @($first, $second)) {
        if ($report.failed_probes -ne 0) { throw "$Family arm had $($report.failed_probes) failed probes" }
    }
    $stats = Invoke-Anvil @('stats', 'compare', '--before', (Join-Path $dir 'before.json'),
        '--after', (Join-Path $dir 'after.json'), '--out', (Join-Path $dir 'compare.json'))
    $compare = Get-Content (Join-Path $dir 'compare.json') -Raw | ConvertFrom-Json
    $row = @($compare.categories | Where-Object { $_.category -eq $category })[0]
    $line = [ordered]@{
        kind = 'family_resolution'; candidate = $Name; family = $Family; items = $Items; seed = $seed
        before = $first.checks_passed; after = $second.checks_passed; total = $first.checks_total
        delta_pp = if ($row) { $row.delta_pp } else { $null }
        mcnemar_p = if ($row) { $row.mcnemar_p } else { $null }
        holm_p = if ($row) { $row.holm_p } else { $null }
        # The paired test is the resolution that matters: a few discordant items
        # give a large p even when n is large, so this says whether the dip is
        # distinguishable from noise (ADR-136).
        significant = if ($row) { [bool]($row.mcnemar_p -lt 0.05) } else { $null }
        evidence = "runs/$Wave/resolve-$Name-$surface-$category"
        host = 'windows'; cpu = 'Intel i5-14400F'; ts = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
    }
    Add-Content (Join-Path $Root 'runs\measurements.jsonl') ($line | ConvertTo-Json -Depth 5 -Compress) -Encoding utf8
    "{0} at n={1}: {2} -> {3} ({4}pp, mcnemar p={5}, holm p={6})" -f $Family, $Items, $first.checks_passed, $second.checks_passed, $line.delta_pp, $line.mcnemar_p, $line.holm_p
} finally {
    Stop-Llama $cand
    Stop-Llama $inc
}
