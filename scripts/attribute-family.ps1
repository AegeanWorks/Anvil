# Attribute one exam family's change to the steps of an adoption chain (ADR-160).
#
# The adopted model is a sequence of edits, and a family that moved between base
# and current moved at one specific step. This scores a single exam file on each
# named model, serially and deterministically, then pairs item outcomes between
# consecutive models so the loss is attributed to the edit that caused it.
#
#   powershell -File scripts/attribute-family.ps1 `
#       -Exam exam/v4-split/bugfix-long.json `
#       -Models base-smollm2-135m-instruct-q8_0.gguf,adopted-r72-95.gguf,adopt-plus-r144.gguf,adopt-current.gguf `
#       -Wave wave38
#
# A caveat the caller must keep in mind: models quantized with a different tool
# run are not step-comparable, so the first pair may mix quantization with an
# edit (ADR-157). Every later pair is clean.
param(
    [Parameter(Mandatory = $true)][string]$Exam,
    # Comma-separated chain from oldest to newest. Kept as a string and split
    # here because `powershell -File` delivers "-Models a,b,c" as one string and
    # never binds it to [string[]], which silently made the whole list a single
    # model name (found by the first run failing on a path that contained commas).
    [Parameter(Mandatory = $true)][string]$Models,
    [Parameter(Mandatory = $true)][string]$Wave,
    [int]$Threads = 8
)
. "$PSScriptRoot\lib.ps1"
Set-Location $Root
$examPath = if ([IO.Path]::IsPathRooted($Exam)) { $Exam } else { Join-Path $Root $Exam }
if (-not (Test-Path $examPath)) { throw "Why: $examPath does not exist. Fix: name an exam file under exam/." }
$family = [IO.Path]::GetFileNameWithoutExtension($examPath) -replace '^v4-', ''
$chain = @($Models -split ',' | ForEach-Object { $_.Trim() } | Where-Object { $_ })
if ($chain.Count -lt 2) { throw "Why: -Models needs at least two models in chain order. Fix: name base first, then each adopted step." }
$dir = Join-Path $Root "runs\$Wave"
New-Item -ItemType Directory -Force $dir | Out-Null
$reports = [ordered]@{}

foreach ($model in $chain) {
    $path = if ([IO.Path]::IsPathRooted($model)) { $model } else { Join-Path $ModelsDir $model }
    if (-not (Test-Path $path)) { throw "Why: $path does not exist. Fix: name a model in the store." }
    $out = Join-Path $dir ("{0}.json" -f ($model -replace '\.gguf$', ''))
    # Never name a local $server: PowerShell variables are case-insensitive,
    # so it would overwrite lib.ps1's $Server (the llama-server path) and every
    # Start-Llama call would then fail on a null path (found the hard way).
    $serverProcess = $null
    try {
        # One port, one model at a time, serial jobs: evidence stays serial
        # because --jobs 4 flips items (ADR-159).
        $serverProcess = Start-Llama $path $IncumbentPort $Threads
        Invoke-Anvil @('probe-exam', '--exam', $examPath, '--probe-http',
            "http://127.0.0.1:$IncumbentPort/v1/chat/completions",
            '--grader', 'node probes/grade_checks.mjs', '--rust-grading', '--persistent-grading',
            '--deterministic', '--timeout-ms', '300000', '--out', $out) | Out-Null
    } finally {
        Stop-Llama $serverProcess
    }
    $report = Get-Content $out -Raw | ConvertFrom-Json
    if ($report.failed_probes -ne 0) { throw "Why: $out has $($report.failed_probes) failed probes. Fix: rerun; a failed probe is not a result." }
    $reports[$model] = $report
    "{0,-45} {1,3}/{2}" -f $model, $report.checks_passed, $report.checks_total
}

# Exact two-sided McNemar on paired item outcomes.
function Get-McNemarP([int]$Lost, [int]$Gained) {
    $n = $Lost + $Gained
    if ($n -eq 0) { return 1.0 }
    $tail = 0.0
    $small = [Math]::Min($Lost, $Gained)
    $choose = 1.0
    for ($k = 0; $k -le $small; $k++) {
        if ($k -gt 0) { $choose = $choose * ($n - $k + 1) / $k }
        $tail += $choose * [Math]::Pow(0.5, $n)
    }
    [Math]::Min(1.0, 2.0 * $tail)
}

$steps = @()
for ($i = 1; $i -lt $chain.Count; $i++) {
    $before = $reports[$chain[$i - 1]]
    $after = $reports[$chain[$i]]
    $beforeById = @{}
    foreach ($item in $before.outcomes) { $beforeById["$($item.id)"] = [bool]$item.passed }
    $lost = 0
    $gained = 0
    foreach ($item in $after.outcomes) {
        $was = $beforeById["$($item.id)"]
        if ($null -eq $was) { continue }
        if ($was -and -not $item.passed) { $lost++ }
        elseif (-not $was -and $item.passed) { $gained++ }
    }
    $step = [ordered]@{
        before = $chain[$i - 1]; after = $chain[$i]
        before_pass = $before.checks_passed; after_pass = $after.checks_passed
        delta = $after.checks_passed - $before.checks_passed
        items_lost = $lost; items_gained = $gained
        mcnemar_p = [Math]::Round((Get-McNemarP $lost $gained), 6)
    }
    $steps += $step
    "  {0} -> {1}: {2} -> {3} ({4}) lost {5}, gained {6}, mcnemar p={7}" -f $step.before, $step.after,
        $step.before_pass, $step.after_pass, $step.delta, $lost, $gained, $step.mcnemar_p
}

$line = [ordered]@{
    kind = 'family_attribution'; family = $family; exam = $Exam
    models = $chain; steps = $steps
    pass = [ordered]@{}
    host = 'windows'; ts = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
}
foreach ($model in $chain) { $line.pass[$model] = "$($reports[$model].checks_passed)/$($reports[$model].checks_total)" }
Write-Measurement $line
"attribution written to $dir and runs/measurements.jsonl"
