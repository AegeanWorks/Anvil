# Composite candidate builder: stack N single-tensor edits into one GGUF.
# Reads a JSON list of ops; chains `anvil edit` so op k writes the input for
# op k+1. Writes the final GGUF to the model store and a provenance JSON next
# to it.
#
# Each op is one single-tensor edit, translated into the schema spec_from_json
# (src/lib.rs) requires for `anvil edit --spec` -- {"edits": [{"layer",
# "matrix", "axis", "indices", "value"}]} -- which refuses anything else:
#   "tensor": "blk.0.ffn_down.weight"   layer and matrix are parsed from the
#                                       GGUF tensor name (only the seven
#                                       matrices spec_from_json accepts are
#                                       expressible)
#   "action": "zero" | "mean" | "scale" -> value: "zero" | "mean" |
#                                          {"scale": <number>}
#   "rows": 474 | [474, 486) | "474-485" -> axis "row", indices expanded
#   "cols": <same forms>                 -> axis "col-gguf", i.e. true
#                                           input-coordinate columns
#                                           (ADR-188); the plain "col" axis
#                                           steps by dims[1] and was the
#                                           stride-576 scatter documented in
#                                           docs/TARGETING.md
#   "scale": 0.5                         required when action is "scale"
# Per-op specs and intermediate GGUFs land under runs\<wave> (git-ignored);
# the final GGUF goes to the model store named by -Out.
param(
    [Parameter(Mandatory = $true)][string]$Ops,
    [Parameter(Mandatory = $true)][string]$Out,
    [string]$Parent = '',
    [string]$Wave = 'wave128'
)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\lib.ps1"
Set-Location $Root

$ops = Get-Content $Ops -Raw | ConvertFrom-Json
if (-not $Parent) { throw "missing -Parent <gguf>: composites are built from the declared edge (G-006/G-009)" }
$edge = (Get-Content (Join-Path $Root 'runs\science\edge_chain.json') -Raw | ConvertFrom-Json).model
$waveDir = Join-Path $Root ("runs\" + $Wave)
New-Item -ItemType Directory -Force $waveDir | Out-Null
$chainParent = $edge
$work = $null
$n = 0

# One range field -> indices. Accepts a single index, a [from, to) pair, or a
# "from-to" inclusive string, so a wave spec can be written either way.
function Get-OpIndices([object]$Range) {
    if ($Range -is [array]) { return @( [int]$Range[0]..([int]$Range[1] - 1) ) }
    $text = "$Range"
    if ($text -match '^(\d+)\s*-\s*(\d+)$') { return @( [int]$Matches[1]..[int]$Matches[2] ) }
    return @([int]$text)
}

# GGUF tensor-name part -> matrix label, as accepted by spec_from_json.
$MatrixByPart = @{
    'ffn_down'    = 'down_proj'
    'ffn_up'      = 'up_proj'
    'ffn_gate'    = 'gate_proj'
    'attn_output' = 'o_proj'
    'attn_q'      = 'q_proj'
    'attn_k'      = 'k_proj'
    'attn_v'      = 'v_proj'
}

foreach ($op in $ops) {
    $n++
    if ($op.tensor -notmatch '^blk\.(\d+)\.([^.]+)\.weight$') {
        throw "op ${n}: cannot parse tensor '$($op.tensor)' as blk.<layer>.<part>.weight"
    }
    $layer = [int]$Matches[1]
    $part = $Matches[2]
    if (-not $MatrixByPart.ContainsKey($part)) {
        throw "op ${n}: tensor part '$part' has no matrix mapping. Fix: use one of $($MatrixByPart.Keys -join ', ')."
    }
    $action = if ($op.action) { $op.action } elseif ($op.op) { $op.op } else { 'zero' }
    $edit = [ordered]@{ layer = $layer; matrix = $MatrixByPart[$part] }
    if ($null -ne $op.rows) {
        $edit.axis = 'row'
        $edit.indices = Get-OpIndices $op.rows
    } elseif ($null -ne $op.cols) {
        $edit.axis = 'col-gguf'
        $edit.indices = Get-OpIndices $op.cols
    } else {
        throw "op ${n}: no rows or cols given. Fix: add 'rows' (or 'cols' for input coordinates)."
    }
    switch ($action) {
        'zero' { $edit.value = 'zero' }
        'mean' { $edit.value = 'mean' }
        'scale' {
            if ($null -eq $op.scale) { throw "op ${n}: action 'scale' needs a 'scale' number." }
            $edit.value = @{ scale = [double]$op.scale }
        }
        default { throw "op ${n}: unknown action '$action'. Fix: use zero, mean or scale." }
    }
    $spec = @{ edits = @($edit) }
    $specPath = Join-Path $waveDir ("{0}-op{1}.json" -f $out, $n)
    $spec | ConvertTo-Json -Depth 6 | Set-Content $specPath
    $outGguf = if ($n -eq $ops.Count) { Join-Path $ModelsDir $out } else { Join-Path $waveDir ("{0}-op{1}.gguf" -f $out, $n) }
    Invoke-Anvil @('edit', '--spec', $specPath, '--gguf', $chainParent, '--tensor', $op.tensor, '--out', $outGguf) | Select-Object -Last 1
    if ($work) { Remove-Item $work -Force }
    $work = $outGguf
    $chainParent = $outGguf
}
Write-Output ("BUILT {0} ({1} ops from parent)" -f $out, $ops.Count)
