# Fixture-driven regression test for scripts/decide.ps1's adoption rules.
# Each case builds a throw-away work tree (confirm sweeps, arm reports and a
# screen line), runs the real script against it with -RootOverride, and checks
# the verdict and the reason it printed. The adoption rules are the project's
# only go/no-go gate for a model, so every branch they can take is pinned here
# (ADR-148). Exit 0 means every case matched; exit 1 names the first mismatch.
param(
    [string]$KeepFixtures = ''
)
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path "$PSScriptRoot\..\..").Path
$decide = Join-Path $repo 'scripts\decide.ps1'
$script:passed = 0
$failures = @()

function Write-Json([string]$Path, $Value) {
    New-Item -ItemType Directory -Force (Split-Path $Path -Parent) | Out-Null
    $Value | ConvertTo-Json -Depth 8 -Compress | Set-Content -Path $Path -Encoding utf8
}

# One complete, clean surface: every family flat, the requested verdict.
function New-Surface([double]$Delta = 0.0, [string]$Verdict = 'Adopt', [bool]$Complete = $true, [string]$Generator = 'generated-v4') {
    @{
        verdict = $Verdict; quality_verdict = $Verdict; complete = $Complete
        pooled_p = 0.01; skipped_categories = 0
        categories = @(@{ category = 'reasoning'; n = 60; delta_pp = $Delta; holm_p = 0.01 })
        generator = $Generator
    }
}

function New-Case([string]$Name, [hashtable]$Options = @{}) {
    $root = if ($KeepFixtures) { Join-Path $KeepFixtures $Name } else { Join-Path ([IO.Path]::GetTempPath()) ("anvil-decide-$Name-" + [guid]::NewGuid().ToString('N').Substring(0, 8)) }
    if (Test-Path $root) { Remove-Item $root -Recurse -Force }
    $wave = 'wave99'
    $confirm = Join-Path $root "runs\$wave\confirm-candidate"
    $gen = if ($Options.Gen) { $Options.Gen } else { New-Surface }
    $cal = if ($Options.Cal) { $Options.Cal } else { New-Surface }
    Write-Json (Join-Path $confirm 'gen-sweep.json') $gen
    Write-Json (Join-Path $confirm 'cal-sweep.json') $cal
    $deterministic = if ($Options.ContainsKey('Deterministic')) { $Options.Deterministic } else { $true }
    $generator = if ($Options.ContainsKey('Generator')) { $Options.Generator } else { 'generated-v4' }
    foreach ($arm in 'gen-reasoning-before', 'gen-reasoning-after', 'cal-reasoning-before', 'cal-reasoning-after') {
        # A per-arm override is what makes an item-generation mix possible.
        $armGenerator = if ($Options.ArmGenerators -and $Options.ArmGenerators.ContainsKey($arm)) { $Options.ArmGenerators[$arm] } else { $generator }
        Write-Json (Join-Path $confirm "$arm.json") @{
            deterministic = $deterministic; generator = $armGenerator; checks_total = 60; failed_probes = 0
        }
    }
    $screenWave = 'wave99'
    $screen = if ($Options.ScreenDecision) {
        @{ kind = 'fast_screen'; candidate = 'candidate'; decision = $Options.ScreenDecision; reason = 'screen said no'; v4_categories = @() }
    } else {
        @{ kind = 'fast_screen'; candidate = 'candidate'; decision = 'Advance'; reason = $null
           v4_categories = if ($Options.ScreenCategories) { $Options.ScreenCategories } else { @(@{ category = 'reasoning'; delta_pp = 1.0 }) } }
    }
    $resultsDir = Join-Path $root "runs\$screenWave"
    New-Item -ItemType Directory -Force $resultsDir | Out-Null
    Add-Content (Join-Path $resultsDir 'fast-results.jsonl') ($screen | ConvertTo-Json -Depth 6 -Compress) -Encoding utf8
    if ($Options.Resolutions) {
        foreach ($resolution in $Options.Resolutions) {
            Add-Content (Join-Path $root 'runs\measurements.jsonl') ($resolution | ConvertTo-Json -Depth 6 -Compress) -Encoding utf8
        }
    }
    [pscustomobject]@{ name = $Name; root = $root; wave = $wave }
}

function Invoke-Case([pscustomobject]$Case, [string]$Expect, [string]$MustContain) {
    $output = & powershell -NoProfile -ExecutionPolicy Bypass -File $decide -Name 'candidate' -Wave $Case.wave -ScreenWave $Case.wave -RootOverride $Case.root 2>&1
    $text = ($output | Out-String)
    $ok = ($LASTEXITCODE -eq 0) -and ("candidate : $Expect" -and $text.Contains("candidate : $Expect")) -and $text.Contains($MustContain)
    if ($ok) { $script:passed += 1; "PASS $($Case.name)" }
    else {
        $script:failures += $Case.name
        "FAIL $($Case.name): expected '$Expect' containing '$MustContain'"
        $text.Trim() -split "`r?`n" | ForEach-Object { "      $_" }
    }
    if (-not $KeepFixtures) { Remove-Item $Case.root -Recurse -Force -ErrorAction SilentlyContinue }
}

# 1. The happy path is the only way to Adopt.
$case = New-Case 'clean-adopt'
Invoke-Case $case 'Adopt' ''

# 2. Any -5pp family on a fresh surface rejects, and the reason names it.
$gen = New-Surface
$gen.categories = @(@{ category = 'recall'; n = 60; delta_pp = -6.0; holm_p = 0.5 })
$case = New-Case 'floor-breach' @{ Gen = $gen }
Invoke-Case $case 'Reject' 'gen recall -6pp'

# 3. A floor breach that a high-n resolution adjudicated says so in the reason.
$resolution = @{ kind = 'family_resolution'; candidate = 'candidate'; family = 'gen/recall'
    items = 200; delta_pp = -0.5; mcnemar_p = 1.0; significant = $false }
$case = New-Case 'floor-resolved' @{ Gen = $gen; Resolutions = @($resolution) }
Invoke-Case $case 'Reject' 'resolved at n=200'

# 4. Two Tradeoff surfaces cannot adopt even with no floor breach.
$case = New-Case 'no-adopt' @{ Gen = (New-Surface -Verdict 'Tradeoff'); Cal = (New-Surface -Verdict 'Tradeoff') }
Invoke-Case $case 'Reject' 'no fresh surface reached Adopt'

# 5. An incomplete surface is not evidence.
$case = New-Case 'incomplete' @{ Cal = (New-Surface -Complete $false) }
Invoke-Case $case 'Reject' 'cal sweep incomplete'

# 6. Concurrent arms are a filter, never evidence.
$case = New-Case 'nondeterministic' @{ Deterministic = $false }
Invoke-Case $case 'Reject' 'not deterministic'

# 7. Arms from two item generations cannot be pooled.
$case = New-Case 'generator-mix' @{ ArmGenerators = @{ 'gen-reasoning-after' = 'generated-v3' } }
Invoke-Case $case 'Reject' 'mix item generators'

# 8. A candidate without a completed screen line has no screen evidence.
$case = New-Case 'no-screen'
Remove-Item (Join-Path $case.root "runs\$($case.wave)\fast-results.jsonl") -Force -ErrorAction SilentlyContinue
Invoke-Case $case 'Reject' 'no screen result'

# 9. A generated gain the authored v4 surface contradicts rejects cross-surface.
$gen = New-Surface
$gen.categories = @(@{ category = 'bugfix'; n = 60; delta_pp = 8.0; holm_p = 0.01 })
$case = New-Case 'cross-surface' @{ Gen = $gen; ScreenCategories = @(@{ category = 'bugfix'; delta_pp = 0.0 }) }
Invoke-Case $case 'Reject' 'cross-surface'

# 10. A screen rejection is carried into the decision.
$case = New-Case 'screen-reject' @{ ScreenDecision = 'Reject' }
Invoke-Case $case 'Reject' 'screen: screen said no'

"$($script:passed) case(s) passed, $($script:failures.Count) failed"
if ($script:failures.Count) { "Failed: $($script:failures -join ', ')"; exit 1 }
exit 0
