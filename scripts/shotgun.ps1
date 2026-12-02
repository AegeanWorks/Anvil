# Shotgun stage: rank 16-row bands of one tensor from the declared edge on a
# small fixed exam, then keep the top candidates. A screen is a filter, never
# adoption evidence (docs/SCREENING.md, ADR-169). The winner must be rebuilt
# with edge_chain child and take the full serial gate.
param(
    [string]$Tensor = 'blk.0.ffn_down.weight',
    [int]$Layer = 0,
    [ValidateSet('down_proj', 'up_proj', 'gate_proj', 'o_proj')][string]$Matrix = 'down_proj',
    [ValidateSet('row', 'col')][string]$Axis = 'row',
    [int]$Start = 0,
    # 0 means sweep the whole tensor extent (default). A positive value limits it.
    [int]$End = 0,
    [int]$Step = 16,
    [int]$Width = 16,
    [string]$AdjacentTo = '',
    [int]$Top = 3,
    [string]$Wave = 'shotgun',
    [string[]]$Categories = @('comprehension', 'reasoning', 'context', 'code-long'),
    [switch]$KeepLosers
)
$ErrorActionPreference = 'Stop'
$TopCount = [int]$Top
. "$PSScriptRoot\lib.ps1"
Set-Location $Root

$edgeState = Join-Path $Root 'runs\science\edge_chain.json'
if (-not (Test-Path $edgeState)) { throw "no declared edge at $edgeState" }
$Edge = (Get-Content $edgeState -Raw | ConvertFrom-Json).model
$EdgeExperiment = (Get-Content $edgeState -Raw | ConvertFrom-Json).experiment

$waveDir = Join-Path $Root "runs\$Wave"
$specDir = Join-Path $waveDir 'specs'
$modelDir = Join-Path $ModelsDir "shotgun\$Wave"
$reportDir = Join-Path $waveDir 'reports'
New-Item -ItemType Directory -Force $waveDir, $specDir, $modelDir, $reportDir | Out-Null

$shotgunExe = Join-Path $Root 'target\release\shotgun.exe'
if (-not (Test-Path $shotgunExe)) { throw "missing $shotgunExe; build with cargo build --release --bins" }

if ($AdjacentTo) {
    & $shotgunExe adjacent --rows $AdjacentTo --layer $Layer --matrix $Matrix --width $Width --out $specDir | Out-Null
} elseif ($End -le 0) {
    & $shotgunExe sweep --gguf $Edge --tensor $Tensor --axis $Axis --layer $Layer --matrix $Matrix --start $Start --step $Step --width $Width --out $specDir | Out-Null
} else {
    & $shotgunExe plan --tensor $Tensor --axis $Axis --layer $Layer --matrix $Matrix --start $Start --end $End --step $Step --width $Width --out $specDir | Out-Null
}

$specs = @(Get-ChildItem $specDir -Filter '*.json' | Sort-Object Name)
if ($specs.Count -eq 0) { throw "no specs generated in $specDir" }
Write-Output "screening $($specs.Count) bands of $Tensor (layer $Layer, $Matrix) from edge $Edge"

$examDir = Join-Path $Root 'exam\shotgun'
foreach ($spec in $specs) {
    $name = $spec.BaseName
    $gguf = Join-Path $modelDir ($name + '.gguf')
    & $Anvil edit --spec $spec.FullName --gguf $Edge --tensor $Tensor --out $gguf | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "edit failed for $name" }
    $proc = Start-Llama $gguf $CandidatePort -SlotCount 1
    try {
        $rd = Join-Path $reportDir $name
        New-Item -ItemType Directory -Force $rd | Out-Null
        foreach ($category in $Categories) {
            $exam = Join-Path $examDir ($category + '.json')
            & $Anvil probe-exam --exam $exam --probe-http "http://127.0.0.1:$CandidatePort/v1/chat/completions" --jobs 1 --timeout-ms 120000 --out (Join-Path $rd ($category + '.json')) | Out-Null
            if ($LASTEXITCODE -ne 0) { throw "probe failed for $name/$category" }
        }
    } finally {
        Stop-Llama $proc
    }
    Write-Output ("screened " + $name)
}

$rankText = & $shotgunExe rank --root $reportDir --json
$rank = $rankText | ConvertFrom-Json
$rankText | Set-Content (Join-Path $waveDir 'ranked.json')
& $shotgunExe rank --root $reportDir

$all = @($rank)
$limit = $TopCount
if ($limit -is [array]) { $limit = @($limit)[0] }
$limit = [int]$limit
$selected = @()
for ($i = 0; $i -lt $all.Count -and $i -lt $limit; $i++) { $selected += $all[$i] }
$summary = [ordered]@{
    wave = $Wave
    edge = $Edge
    edge_experiment = $EdgeExperiment
    tensor = $Tensor
    layer = $Layer
    matrix = $Matrix
    specs = $specs.Count
    categories = $Categories
    top = $selected
    screened_at = (Get-Date).ToString('s')
}
$summary | ConvertTo-Json -Depth 6 | Set-Content (Join-Path $waveDir 'shotgun.json')

if (-not $KeepLosers) {
    $keep = @{}
    foreach ($row in $selected) { $keep[$row.candidate] = $true }
    foreach ($spec in $specs) {
        if (-not $keep.ContainsKey($spec.BaseName)) {
            Remove-Item (Join-Path $modelDir ($spec.BaseName + '.gguf')) -Force -ErrorAction SilentlyContinue
        }
    }
}
Write-Output ("top: " + (($selected | ForEach-Object { "$($_.candidate) $($_.rate)%" }) -join '; '))
Write-Output ("artifacts: " + $waveDir)
