# Static guard: no script may assign a variable that scripts/lib.ps1 owns.
#
# PowerShell variables are case-insensitive, and every pipeline script
# dot-sources lib.ps1, so a local `$server = $null` silently overwrites lib's
# `$Server` (the llama-server path) and every later Start-Llama call fails on a
# null path. That exact bug cost a run of scripts/attribute-family.ps1; this
# test makes the class of mistake impossible to reintroduce (ADR-160).
$ErrorActionPreference = 'Stop'
$scripts = (Resolve-Path "$PSScriptRoot\..").Path
$lib = Join-Path $scripts 'lib.ps1'
$script:passed = 0
$script:failures = @()

# Names lib.ps1 assigns at top level, excluding its own definitions.
$owned = @(Select-String -Path $lib -Pattern '^\$([A-Za-z_]\w*)\s*=' | ForEach-Object { $_.Matches[0].Groups[1].Value })
if ($owned.Count -lt 5) { throw "Why: only $($owned.Count) lib.ps1 variables were detected. Fix: check the pattern against lib.ps1." }

$offenders = @()
foreach ($file in Get-ChildItem $scripts -Filter '*.ps1' -File) {
    if ($file.Name -eq 'lib.ps1') { continue }
    $text = [IO.File]::ReadAllText($file.FullName)
    if ($text -notmatch 'lib\.ps1') { continue }
    foreach ($name in $owned) {
        # Any assignment to the name, including inside a function or loop.
        if ($text -match "(?im)^\s*\$$name\s*=") {
            $offenders += "$($file.Name) assigns \$$name, which lib.ps1 owns"
        }
    }
}

foreach ($offender in $offenders) {
    $script:failures += $offender
    "FAIL $offender"
}
if (-not $offenders.Count) { $script:passed += 1; "PASS no pipeline script shadows a lib.ps1 variable ($($owned.Count) names checked)" }
"$($script:passed) case(s) passed, $($script:failures.Count) failed"
if ($script:failures.Count) { exit 1 }
exit 0
