# Composite candidate builder: stack N single-tensor edits into one GGUF.
# Reads a JSON list of {tensor, action, rows/cols, value} ops; chains
# `anvil edit` so op k writes the input for op k+1. Writes the final GGUF to
# the model store and a provenance JSON next to it.
param(
    [Parameter(Mandatory = $true)][string]$Ops,
    [Parameter(Mandatory = $true)][string]$Out,
    [string]$Parent = ''
)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\lib.ps1"
Set-Location $Root

$ops = Get-Content $Ops -Raw | ConvertFrom-Json
if (-not $Parent) { throw "missing -Parent <gguf>: composites are built from the declared edge (G-006/G-009)" }
$edge = (Get-Content (Join-Path $Root 'runs\science\edge_chain.json') -Raw | ConvertFrom-Json).model
$chainParent = $edge
$work = $null
$n = 0
foreach ($op in $ops) {
    $n++
    $spec = [ordered]@{}
    if ($op.tensor) { $spec.tensor = $op.tensor }
    if ($op.op) { $spec.op = $op.op }
    if ($null -ne $op.rows) { $spec.rows = $op.rows }
    if ($null -ne $op.scale) { $spec.scale = $op.scale }
    $specPath = Join-Path $waveDir ("{0}-op{1}.json" -f $out, $n)
    $spec | ConvertTo-Json -Depth 4 | Set-Content $specPath
    $outGguf = if ($n -eq $ops.Count) { Join-Path $ModelsDir $out } else { Join-Path $waveDir ("{0}-op{1}.gguf" -f $out, $n) }
    & $Anvil edit --spec $specPath --gguf $chainParent --out $outGguf | Select-Object -Last 1
    if ($LASTEXITCODE -ne 0) { throw "edit failed for op $n" }
    if ($work) { Remove-Item $work -Force }
    $work = $outGguf
    $chainParent = $outGguf
}
Write-Output ("BUILT {0} ({1} ops from parent)" -f $out, $ops.Count)
