# Compare the live incumbent against a named previous model on the authored v4
# surface (ADR-154).
#
# Adoption is decided on generated n=240 items (ADR-149), and the authored v4
# surface is the one decide.ps1's cross-surface rule consults, so every adoption
# owes one direct authored comparison of the new model against the old one. Both
# arms are probed fresh in one deterministic run, so no cached arm can bias it.
# The v4 exam is fixed tuning material: this corroborates, it does not confirm
# (G-004).
#
#   powershell -File scripts/compare-incumbents.ps1 -BeforeModel adopt-plus-r144.gguf -Out runs/wave32/incumbent-vs-r144.json
param(
    # Model to compare against the live incumbent: store-relative or absolute.
    [Parameter(Mandatory = $true)][string]$BeforeModel,
    [string]$Out = '',
    [int]$Threads = 8
)
. "$PSScriptRoot\lib.ps1"
Set-Location $Root
$before = if ([IO.Path]::IsPathRooted($BeforeModel)) { $BeforeModel } else { Join-Path $ModelsDir $BeforeModel }
if (-not (Test-Path $before)) { throw "Why: $before does not exist. Fix: name a model in the store, e.g. adopt-plus-r144.gguf." }
if (-not (Test-Path $Incumbent)) { throw "Why: the live incumbent $Incumbent is missing. Fix: restore adopt-current.gguf (ADR-149)." }
if (-not $Out) {
    $stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
    $Out = Join-Path $Root "runs\compare-incumbent-$stamp.json"
}
New-Item -ItemType Directory -Force (Split-Path $Out -Parent) | Out-Null
$beforeServer = $null
$afterServer = $null
try {
    $beforeServer = Start-Llama $before $IncumbentPort $Threads
    $afterServer = Start-Llama $Incumbent $CandidatePort $Threads
    Invoke-Anvil @('gate', '--exams', (Join-Path $Root 'exam\v4-split'),
        '--before-http', "http://127.0.0.1:$IncumbentPort/v1/chat/completions",
        '--after-http', "http://127.0.0.1:$CandidatePort/v1/chat/completions",
        '--grader', 'node probes/grade_checks.mjs', '--rust-grading', '--persistent-grading',
        '--deterministic', '--timeout-ms', '300000', '--out', $Out) | Out-Null
} finally {
    Stop-Llama $afterServer
    Stop-Llama $beforeServer
}
$report = Get-Content $Out -Raw | ConvertFrom-Json
if (-not $report.complete) { throw "Why: the comparison stopped early. Fix: rerun without --stop-on-floor; this script never passes it." }
$line = [ordered]@{
    kind = 'incumbent_comparison'; before_model = $BeforeModel; after_model = 'adopt-current.gguf'
    verdict = $report.verdict; pooled_p = $report.pooled_p; items = $report.items
    before_pass = ($report.categories | Measure-Object before_pass -Sum).Sum
    after_pass = ($report.categories | Measure-Object after_pass -Sum).Sum
    categories = $report.categories; surface = 'exam/v4-split (fixed tuning material)'
    deterministic = $report.deterministic; out = $Out
    host = 'windows'; ts = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
}
Write-Measurement $line
"{0} vs {1}: {2} pooled p={3}, {4} items, {5} -> {6} passed" -f 'adopt-current.gguf', $BeforeModel,
    $report.verdict, $report.pooled_p, $report.items, $line.before_pass, $line.after_pass
$report.categories | Sort-Object delta_pp | ForEach-Object {
    "{0,-16} {1,4} -> {2,4} of {3,-4} {4,8}pp" -f $_.category, $_.before_pass, $_.after_pass, $_.n, $_.delta_pp
}
