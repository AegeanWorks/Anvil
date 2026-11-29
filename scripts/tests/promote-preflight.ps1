# Fixture-driven test for scripts/promote.ps1's refusals (ADR-152).
# Promotion changes the live incumbent, so every refusal path is pinned here
# against a temporary model store: a missing model, a non-GGUF file, an unsafe
# version label and a valid preflight. No server is started and no live file is
# touched. Exit 0 means every case matched.
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path "$PSScriptRoot\..\..").Path
$promote = Join-Path $repo 'scripts\promote.ps1'
$script:passed = 0
$script:failures = @()

function New-Store([bool]$WithModel = $true, [bool]$WithMagic = $true) {
    $root = Join-Path ([IO.Path]::GetTempPath()) ('anvil-promote-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
    New-Item -ItemType Directory -Force $root | Out-Null
    if ($WithModel) {
        $bytes = if ($WithMagic) { [byte[]](0x47,0x47,0x55,0x46,0,0,0,0) } else { [byte[]](1,2,3,4,5,6,7,8) }
        [IO.File]::WriteAllBytes((Join-Path $root 'keep-test.gguf'), $bytes)
    }
    $root
}

function Invoke-Promote([string]$Store, [string]$Model, [string]$Version, [switch]$Preflight) {
    $arguments = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $promote, '-Model', $Model, '-Version', $Version, '-ModelsDirOverride', $Store)
    if ($Preflight) { $arguments += '-Preflight' }
    # A refusal writes a "Why:" line to stderr, which is a terminating
    # NativeCommandError under Stop; keep it as data so the case can assert it.
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $output = & powershell @arguments 2>&1
        $code = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $previous
    }
    [pscustomobject]@{ code = $code; text = ($output | Out-String) }
}

function Check([string]$Name, [bool]$Ok, [string]$Detail = '') {
    if ($Ok) { $script:passed += 1; "PASS $Name" }
    else { $script:failures += $Name; "FAIL $Name $Detail" }
}

$store = New-Store
try {
    $result = Invoke-Promote $store 'keep-test.gguf' 'test-v1' -Preflight
    Check 'valid-preflight-exits-zero' ($result.code -eq 0 -and $result.text.Contains('preflight')) $result.text.Trim()
    Check 'preflight-writes-nothing' (-not (Test-Path (Join-Path $store 'adopt-test-v1.gguf')) -and -not (Test-Path (Join-Path $store 'adopt-current.gguf')) -and -not (Test-Path (Join-Path $store 'adopt-current.json')))
} finally { Remove-Item $store -Recurse -Force -ErrorAction SilentlyContinue }

$store = New-Store -WithModel $false
try {
    $result = Invoke-Promote $store 'missing.gguf' 'test-v1' -Preflight
    Check 'missing-model-refused' ($result.code -ne 0 -and $result.text.Contains('does not exist')) $result.text.Trim()
} finally { Remove-Item $store -Recurse -Force -ErrorAction SilentlyContinue }

$store = New-Store -WithMagic $false
try {
    $result = Invoke-Promote $store 'keep-test.gguf' 'test-v1' -Preflight
    Check 'non-gguf-refused' ($result.code -ne 0 -and $result.text.Contains('GGUF magic')) $result.text.Trim()
} finally { Remove-Item $store -Recurse -Force -ErrorAction SilentlyContinue }

$store = New-Store
try {
    $result = Invoke-Promote $store 'keep-test.gguf' 'Bad Label!' -Preflight
    Check 'unsafe-version-refused' ($result.code -ne 0 -and $result.text.Contains('not a safe file label')) $result.text.Trim()
} finally { Remove-Item $store -Recurse -Force -ErrorAction SilentlyContinue }

"$($script:passed) case(s) passed, $($script:failures.Count) failed"
if ($script:failures.Count) { "Failed: $($script:failures -join ', ')"; exit 1 }
exit 0
