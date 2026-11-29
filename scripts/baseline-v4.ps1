# Record the v4 baseline cache against the live incumbent (ADR-149/-152).
# `gate --reuse-before` only accepts a cache whose model fingerprint, exam
# identity, endpoint, jobs and grader all match, so adopting a new incumbent
# invalidates it and it must be probed once. scripts/promote.ps1 calls this as
# part of an adoption; it is also usable on its own after a transport change.
param(
    [int]$Jobs = 1,
    [int]$Threads = 8,
    # Where the probe report lands. The cache itself always replaces
    # runs/wave11/incumbent-v4-baseline.json, which is what screen.ps1 reuses.
    [string]$Out = '',
    [string]$Baseline = ''
)
. "$PSScriptRoot\lib.ps1"
Set-Location $Root
if (-not $Out) { $Out = Join-Path $Root 'runs\wave11\baseline-probe.json' }
if (-not $Baseline) { $Baseline = $V4Baseline }
$before = $null
$after = $null
try {
    $before = Start-Llama $Incumbent $IncumbentPort $Threads
    $after = Start-Llama $Incumbent $CandidatePort $Threads
    # Deterministic arms: the cache identity includes the job count, and the
    # screen reuses this cache with the same options (ADR-112).
    $arguments = @('gate', '--exams', (Join-Path $Root 'exam\v4-split'),
        '--before-http', "http://127.0.0.1:$IncumbentPort/v1/chat/completions",
        '--after-http', "http://127.0.0.1:$CandidatePort/v1/chat/completions",
        '--grader', 'node probes/grade_checks.mjs', '--rust-grading', '--persistent-grading',
        '--deterministic', '--timeout-ms', '300000', '--out', $Out,
        '--baseline-model', $Incumbent, '--save-baseline', $Baseline)
    if ($Jobs -gt 1) { $arguments += @('--jobs', "$Jobs") }
    Invoke-Anvil $arguments | Out-Null
    $report = Get-Content $Out -Raw | ConvertFrom-Json
    if ($report.baseline_source -ne 'probed') { throw "baseline was not probed: source=$($report.baseline_source)" }
    if (-not $report.complete) { throw "baseline probe is not complete" }
    "{0} items, baseline_source={1}, cache={2}" -f $report.items, $report.baseline_source, $Baseline
} finally {
    Stop-Llama $after
    Stop-Llama $before
}
