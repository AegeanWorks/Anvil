# Rebuild one candidate's model from its spec chain. The screen reuses a single
# candidate file per port, so an earlier survivor's model is gone; this makes
# the exact model again from the incumbent plus the candidate's edits, which is
# deterministic (the spec digest is recorded in the screen line).
param(
    [Parameter(Mandatory = $true)][string]$Candidates,
    [Parameter(Mandatory = $true)][string]$Name,
    [string]$Wave = 'wave14',
    # Where to write the model. Default: <model store>\<wave>\keep-<name>.gguf,
    # the path confirm.ps1 and resolve.ps1 expect.
    [string]$Out = ''
)
. "$PSScriptRoot\lib.ps1"
Set-Location $Root
$c = (Get-Content $Candidates -Raw | ConvertFrom-Json | ForEach-Object { $_ }) |
    Where-Object { $_.name -eq $Name }
if (-not $c) { throw "candidate $Name not found in $Candidates" }
$dir = Join-Path $Root ("runs\{0}\f-{1}" -f $Wave, $Name)
New-Item -ItemType Directory -Force $dir | Out-Null
$target = if ($Out) { $Out } else { Get-ModelPath ("{0}\keep-{1}.gguf" -f $Wave, $Name) }
$source = $Incumbent
$steps = @($c.chain)
for ($k = 0; $k -lt $steps.Count; $k++) {
    $spec = Join-Path $dir "spec-$k.json"
    @{ edits = @($steps[$k].edits) } | ConvertTo-Json -Depth 6 -Compress | Set-Content -Path $spec -Encoding ascii
    $stepOut = if ($k -eq $steps.Count - 1) { $target } else { Get-ModelPath ("_scratch\rebuild\{0}\f-{1}\chain-{2}.gguf" -f $Wave, $Name, $k) }
    Invoke-Anvil @('edit', '--spec', $spec, '--gguf', $source, '--tensor', $steps[$k].tensor, '--out', $stepOut) | Out-Null
    $source = $stepOut
}
if (-not (Test-Path $target)) { throw "edit did not produce $target" }
Get-Item $target | Select-Object FullName, Length
