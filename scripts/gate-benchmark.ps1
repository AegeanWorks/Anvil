# Canonical end-to-end gate benchmark. One measured number: total gate wall,
# with the probe/grade split from ANVIL_GATE_TIMING. Fixed affinity, a discarded
# warmup, then ABBA blocks. The before arm must already be cached.
param(
    [string]$Exams = 'exam\v4-split',
    [Parameter(Mandatory = $true)][string]$BeforeHttp,
    [Parameter(Mandatory = $true)][string]$AfterHttp,
    [Parameter(Mandatory = $true)][string]$Cache,
    [string]$BaselineModel = $null,
    [string]$Grader = 'node probes/grade_checks.mjs',
    [string]$BinaryA = $null,
    [string]$BinaryB = $null,
    [int]$Blocks = 2,
    [int]$AffinityMask = 0x00FF,
    [string]$OutDir = 'runs\bench'
)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\lib.ps1"
Set-Location $Root
if (-not $BinaryA) { $BinaryA = $Anvil }
if (-not $BaselineModel) { $BaselineModel = $Incumbent }
if (-not (Test-Path $Cache)) { throw "missing cached baseline $Cache; save one first" }
New-Item -ItemType Directory -Force $OutDir | Out-Null
$env:ANVIL_GATE_TIMING = '1'
$env:ANVIL_BACKEND_NAME = if ($IsVulkan) { 'vulkan' } else { 'cpu' }

function Quote-Arg([string]$value) {
    if ($value -match '[\s"]') { return '"' + ($value -replace '"', '\"') + '"' }
    return $value
}

function Invoke-One([string]$label, [string]$binary, [int]$index) {
    $report = Join-Path $OutDir ("$label-$index.json")
    $err = Join-Path $OutDir ("$label-$index.err")
    $argv = @('gate', '--exams', $Exams, '--before-http', $BeforeHttp, '--after-http', $AfterHttp,
        '--grader', $Grader, '--rust-grading', '--batch-grading', '--persistent-grading',
        '--jobs', '1', '--baseline-model', $BaselineModel, '--reuse-before', $Cache,
        '--out', $report, '--timeout-ms', '300000')
    $line = ($argv | ForEach-Object { Quote-Arg $_ }) -join ' '
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $proc = Start-Process -FilePath $binary -ArgumentList $line -PassThru -NoNewWindow `
        -RedirectStandardOutput (Join-Path $OutDir ("$label-$index.out")) -RedirectStandardError $err
    if ($AffinityMask -gt 0) { $proc.ProcessorAffinity = [IntPtr]$AffinityMask }
    $proc.WaitForExit()
    $watch.Stop()
    if ($proc.ExitCode -ne 0) { throw ("$label run failed: " + (Get-Content $err -Raw)) }
    $probe = 0.0; $grade = 0.0
    foreach ($logLine in Get-Content $err) {
        if ($logLine -match 'gate-probe .* ms=([0-9.]+)') { $probe += [double]$matches[1] }
        if ($logLine -match 'gate-grade .* ms=([0-9.]+)') { $grade += [double]$matches[1] }
    }
    $doc = Get-Content $report -Raw | ConvertFrom-Json
    [pscustomobject]@{
        label = $label; run = $index; wall_ms = [math]::Round($watch.Elapsed.TotalMilliseconds)
        probe_ms = [math]::Round($probe); grade_ms = [math]::Round($grade)
        items = $doc.items; verdict = $doc.verdict; pooled_p = $doc.pooled_p
    }
}

function Median([double[]]$values) {
    if ($values.Count -eq 0) { return 0 }
    $sorted = @($values | Sort-Object)
    $n = $sorted.Count
    if ($n % 2 -eq 1) { return $sorted[[int][math]::Floor($n / 2)] }
    return ($sorted[$n / 2 - 1] + $sorted[$n / 2]) / 2
}

# Discard a warmup: first model load, page cache and grader start.
Invoke-One 'warmup' $BinaryA 0 | Out-Null

$labels = if ($BinaryB) { @('A', 'B') } else { @('A') }
$runs = @()
for ($block = 1; $block -le $Blocks; $block++) {
    $order = if ($BinaryB) { @('A', 'B', 'B', 'A') } else { @('A', 'A', 'A', 'A') }
    foreach ($label in $order) {
        $binary = if ($label -eq 'B') { $BinaryB } else { $BinaryA }
        $run = Invoke-One $label $binary ($runs.Count + 1)
        $runs += $run
        Write-Output ("{0}/{1} wall={2}ms probe={3}ms grade={4}ms verdict={5}" -f $run.label, $run.run, $run.wall_ms, $run.probe_ms, $run.grade_ms, $run.verdict)
    }
}

$summary = foreach ($label in $labels) {
    $subset = @($runs | Where-Object { $_.label -eq $label })
    [pscustomobject]@{
        label = $label
        runs = $subset.Count
        wall_ms = [math]::Round((Median @($subset | ForEach-Object { $_.wall_ms })))
        probe_ms = [math]::Round((Median @($subset | ForEach-Object { $_.probe_ms })))
        grade_ms = [math]::Round((Median @($subset | ForEach-Object { $_.grade_ms })))
    }
}
$result = [ordered]@{
    exams = $Exams
    backend = $env:ANVIL_BACKEND_NAME
    blocks = $Blocks
    affinity_mask = ('0x{0:x}' -f $AffinityMask)
    summary = $summary
    runs = $runs
    generated_at = (Get-Date).ToString('s')
}
$path = Join-Path $OutDir 'gate-benchmark.json'
$result | ConvertTo-Json -Depth 6 | Set-Content $path
$summary | Format-Table -AutoSize
Write-Output ("wrote " + $path)
