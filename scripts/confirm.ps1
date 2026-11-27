# Fresh confirmation (G-004) for one kept candidate. For each category the
# first arm draws its seed from OS entropy (--random-seed) and the other arm
# reuses that seed, so both see identical unseen items. Arm order alternates by
# category so drift does not favour either arm. Both arms are deterministic
# (ADR-112): concurrent requests change batch composition and flip items.
param(
    [Parameter(Mandatory = $true)][string]$Name,
    [string]$Wave = 'wave14',
    # Prompt to switch the mode when the candidate was kept by another wave.
    [switch]$AllowConcurrent
)
. "$PSScriptRoot\lib.ps1"
Set-Location $Root
$model = Join-Path $Root ("runs\{0}\keep-{1}.gguf" -f $Wave, $Name)
if (-not (Test-Path $model)) { throw "missing $model; rebuild it from its spec chain first (scripts/rebuild.ps1)" }
$dir = Join-Path $Root ("runs\{0}\confirm-{1}" -f $Wave, $Name)
New-Item -ItemType Directory -Force $dir | Out-Null
$generated = @('reasoning', 'recall', 'context', 'comprehension', 'coding', 'code-long', 'bugfix', 'bugfix-long', 'bugfix-repo', 'public-code', 'code-repo')
$calibrated = @('reasoning', 'recall', 'context', 'comprehension', 'bugfix')
$url = @{ before = "http://127.0.0.1:$IncumbentPort/v1/chat/completions"; after = "http://127.0.0.1:$CandidatePort/v1/chat/completions" }

function Arm([string]$Surface, [string]$Category, [string]$ArmName, [string]$Seed) {
    $out = Join-Path $dir "$Surface-$Category-$ArmName.json"
    $armArgs = @('probe-exam', '--generate', '--category', $Category, '--count', '30', '--probe-http', $url[$ArmName],
        '--grader', 'node probes/grade_checks.mjs', '--rust-grading', '--persistent-grading',
        '--timeout-ms', '300000', '--out', $out)
    if (-not $AllowConcurrent) { $armArgs += '--deterministic' }
    if ($Surface -eq 'cal') { $armArgs += '--calibrated' }
    $armArgs += $(if ($Seed) { @('--seed', $Seed) } else { @('--random-seed') })
    Invoke-Anvil $armArgs | Out-Null
    Get-Content $out -Raw | ConvertFrom-Json
}

$inc = $null
$cand = $null
$summary = @()
try {
    $inc = Start-Llama $Incumbent $IncumbentPort
    $cand = Start-Llama $model $CandidatePort
    foreach ($surface in 'gen', 'cal') {
        $categories = if ($surface -eq 'gen') { $generated } else { $calibrated }
        $merged = @{ before = @(); after = @() }
        $timing = @{ before = @(); after = @() }
        $seeds = [ordered]@{}
        $index = 0
        foreach ($category in $categories) {
            $order = if ($index % 2 -eq 0) { @('before', 'after') } else { @('after', 'before') }
            $first = Arm $surface $category $order[0] $null
            $seed = "$($first.seed)"
            $second = Arm $surface $category $order[1] $seed
            $seeds[$category] = $seed
            $reports = @{ $order[0] = $first; $order[1] = $second }
            foreach ($armName in 'before', 'after') {
                if ($reports[$armName].failed_probes -ne 0) { throw "$surface $category $armName had failed probes" }
                $merged[$armName] += $reports[$armName].outcomes
                $timing[$armName] += [double]$reports[$armName].median_item_ms
            }
            $index += 1
        }
        foreach ($armName in 'before', 'after') {
            @{ outcomes = $merged[$armName] } | ConvertTo-Json -Depth 5 -Compress | Set-Content (Join-Path $dir "$surface-$armName-merged.json") -Encoding ascii
        }
        $beforeMs = ($timing.before | Sort-Object)[[int]($timing.before.Count / 2)]
        $afterMs = ($timing.after | Sort-Object)[[int]($timing.after.Count / 2)]
        $ratio = $beforeMs / $afterMs
        $sweepOut = Join-Path $dir "$surface-sweep.json"
        $text = Invoke-Anvil @('stats', 'sweep', '--before', (Join-Path $dir "$surface-before-merged.json"),
            '--after', (Join-Path $dir "$surface-after-merged.json"), '--speed-ratio', "$ratio", '--out', $sweepOut)
        $sweep = Get-Content $sweepOut -Raw | ConvertFrom-Json
        $line = [ordered]@{
            kind = 'fresh_confirmation'; candidate = $Name
            surface = $(if ($surface -eq 'gen') { 'generated' } else { 'calibrated' })
            deterministic = (-not $AllowConcurrent)
            seed_source = 'OS entropy (--random-seed on the first arm of each category)'; seeds = $seeds
            before_ms = $beforeMs; after_ms = $afterMs; speed_ratio = $ratio; sweep = $sweep
            transport = $(if ($AllowConcurrent) { 'rust-http concurrent slots=4 ctx=1024/slot t=8 temp=0 max_tokens=160' } else { 'rust-http deterministic slots=4 ctx=1024/slot t=8 temp=0 max_tokens=160' })
            host = 'windows'; cpu = 'Intel i5-14400F'; ts = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
        }
        Write-Measurement $line
        $summary += "$surface : $(($text | Select-Object -Last 1))"
    }
} finally {
    Stop-Llama $cand
    Stop-Llama $inc
}
$summary
