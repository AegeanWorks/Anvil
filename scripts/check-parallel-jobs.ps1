# Does four-way parallel probing change item outcomes? (ADR-159)
# The screen spends most of its time in the 1244-item authored gate, run one item
# at a time; the served model has four slots. This records a no-op arm at
# --jobs 4 and compares every item against the serial cache, so the speedup is
# adopted only if the outcomes are identical.
param(
    [int]$Jobs = 4,
    [int]$Threads = 8
)
. "$PSScriptRoot\lib.ps1"
Set-Location $Root
$dir = Join-Path $Root 'runs\wave37'
New-Item -ItemType Directory -Force $dir | Out-Null
$out = Join-Path $dir "noop-jobs$Jobs.json"
$cache = Join-Path $dir "v4-jobs$Jobs-baseline.json"
$beforeServer = $null
$afterServer = $null
try {
    $beforeServer = Start-Llama $Incumbent $IncumbentPort $Threads
    $afterServer = Start-Llama $Incumbent $CandidatePort $Threads
    Invoke-Anvil @('gate', '--exams', (Join-Path $Root 'exam\v4-split'),
        '--before-http', "http://127.0.0.1:$IncumbentPort/v1/chat/completions",
        '--after-http', "http://127.0.0.1:$CandidatePort/v1/chat/completions",
        '--grader', 'node probes/grade_checks.mjs', '--rust-grading', '--persistent-grading',
        '--jobs', "$Jobs", '--timeout-ms', '300000', '--out', $out,
        '--baseline-model', $Incumbent, '--save-baseline', $cache) | Out-Null
} finally {
    Stop-Llama $afterServer
    Stop-Llama $beforeServer
}
$report = Get-Content $out -Raw | ConvertFrom-Json
$serial = Get-Content (Join-Path $Root 'runs\wave11\incumbent-v4-baseline.json') -Raw | ConvertFrom-Json
$parallel = Get-Content $cache -Raw | ConvertFrom-Json
$serialById = @{}
foreach ($item in $serial.outcomes) { $serialById["$($item.id)"] = [bool]$item.passed }
$flips = @()
foreach ($item in $parallel.outcomes) {
    $was = $serialById["$($item.id)"]
    if ($null -ne $was -and $was -ne [bool]$item.passed) { $flips += "$($item.id) serial=$was jobs${Jobs}=$($item.passed)" }
}
$summary = [ordered]@{
    kind = 'parallel_probe_equivalence'; jobs = $Jobs; items = $report.items
    failed_probes = $report.failed_probes; flips = $flips.Count
    serial_passed = @($serial.outcomes | Where-Object { $_.passed }).Count
    parallel_passed = @($parallel.outcomes | Where-Object { $_.passed }).Count
    wall_ms = $report.wall_elapsed_ms; jobs_reported = $report.jobs
    examples = @($flips | Select-Object -First 10)
    host = 'windows'; ts = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
}
Write-Measurement $summary
"items=$($report.items) failed=$($report.failed_probes) flips=$($flips.Count) serial=$($summary.serial_passed) jobs$Jobs=$($summary.parallel_passed) wall_ms=$($report.wall_elapsed_ms)"
if ($flips.Count) { $flips | Select-Object -First 10 }
