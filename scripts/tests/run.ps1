# The project's one test command, run by `aikit check anvil` (PRINCIPLE-014).
# Cargo owns the Rust tiers; scripts/tests/decide-rules.ps1 pins the adoption
# rules every model decision goes through (ADR-148), and
# scripts/tests/promote-preflight.ps1 pins promotion's refusals (ADR-152).
# Every tier must pass.
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path "$PSScriptRoot\..\..").Path
Set-Location $repo

cargo +stable-x86_64-pc-windows-gnu test
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

foreach ($suite in 'decide-rules.ps1', 'promote-preflight.ps1', 'lib-shadow.ps1') {
    & powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot $suite)
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}
exit 0
