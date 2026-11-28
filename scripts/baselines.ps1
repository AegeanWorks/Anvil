# Record every screening baseline the screen compares against, at the tuning
# seeds. A baseline describes which items a seed produced under one generator
# version, so it must be re-recorded whenever the generator changes; screen.ps1
# refuses a mismatched baseline instead of comparing different items (ADR-135).
param(
    [int]$Count = 30,
    [int]$Threads = 8
)
. "$PSScriptRoot\lib.ps1"
Set-Location $Root
$seeds = Get-Content (Join-Path $Tuning 'tuning-seeds.json') -Raw | ConvertFrom-Json
$surfaceCategories = [ordered]@{
    gen = 'reasoning', 'recall', 'context', 'comprehension', 'coding', 'code-long',
        'bugfix', 'bugfix-long', 'bugfix-repo', 'public-code', 'code-repo'
    cal = 'reasoning', 'recall', 'context', 'comprehension', 'bugfix'
}
$inc = $null
try {
    $inc = Start-Llama $Incumbent $IncumbentPort $Threads
    foreach ($surface in $surfaceCategories.Keys) {
        foreach ($category in $surfaceCategories[$surface]) {
            $out = Join-Path $Tuning "inc-$surface-$category.json"
            $seed = "$($seeds."$surface/$category")"
            if (-not $seed) { throw "missing tuning seed for $surface/$category" }
            $probeArgs = @('probe-exam', '--generate', '--category', $category, '--count', "$Count",
                '--probe-http', "http://127.0.0.1:$IncumbentPort/v1/chat/completions",
                '--grader', 'node probes/grade_checks.mjs', '--rust-grading', '--persistent-grading',
                '--deterministic', '--timeout-ms', '300000', '--seed', $seed, '--out', $out)
            if ($surface -eq 'cal') { $probeArgs += '--calibrated' }
            Invoke-Anvil $probeArgs | Out-Null
            $report = Get-Content $out -Raw | ConvertFrom-Json
            if ($report.failed_probes -ne 0) { throw "failed probes recording $out" }
            "{0,-25} {1,2}/{2} generator={3}" -f "$surface/$category", $report.checks_passed, $report.checks_total, $report.generator
        }
    }
} finally {
    Stop-Llama $inc
}
