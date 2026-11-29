# The project's one test command, run by `aikit check anvil` (PRINCIPLE-014).
# Cargo owns the Rust tiers; scripts/tests/decide-rules.ps1 pins the adoption
# rules every model decision goes through (ADR-148). Both must pass.
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path "$PSScriptRoot\..\..").Path
Set-Location $repo

cargo +stable-x86_64-pc-windows-gnu test
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

& powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'decide-rules.ps1')
exit $LASTEXITCODE
