# Promote a measured candidate to the live incumbent (ADR-149/-152).
#
# Adoption is a sequence, not a copy: the measured bytes become a versioned
# adopted file, the live alias is replaced, the identity sidecar is updated,
# and both reference sets (tuning baselines and the v4 cache) are re-recorded,
# because gate reuse keys on the model fingerprint. Done by hand once already;
# this script replaces the hand sequence so it cannot be done incompletely.
#
#   powershell -File scripts/promote.ps1 -Model wave27/keep-l1-down-scale50-rows72-87.gguf -Version r144-l1down50-r72-87
#
# -Preflight checks every precondition and prints the plan without writing.
param(
    # Path relative to the model store, or an absolute path.
    [Parameter(Mandatory = $true)][string]$Model,
    # Short label for the versioned adopted file: adopt-<Version>.gguf.
    [Parameter(Mandatory = $true)][string]$Version,
    # Check and report only; nothing is copied or recorded.
    [switch]$Preflight,
    # Copy the model and the identity sidecar but leave both baselines alone.
    [switch]$SkipBaselines,
    # Point at a different store, so scripts/tests/promote-preflight.ps1 can
    # exercise every refusal without touching the live one.
    [string]$ModelsDirOverride = '',
    # Probe ports to require free before the baselines run. Overridable so the
    # fixture test can use ports that are certainly idle.
    [int]$IncumbentProbePort = 0,
    [int]$CandidateProbePort = 0,
    # Where the outgoing reference sets are archived. Defaults to runs/wave11;
    # overridable so the fixture test never writes into the repository.
    [string]$ArchiveRoot = ''
)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\lib.ps1"
Set-Location $Root
if ($ModelsDirOverride) { $ModelsDir = (Resolve-Path $ModelsDirOverride).Path }
if ($IncumbentProbePort -gt 0) { $IncumbentPort = $IncumbentProbePort }
if ($CandidateProbePort -gt 0) { $CandidatePort = $CandidateProbePort }
if (-not $ArchiveRoot) { $ArchiveRoot = Join-Path $Root 'runs\wave11' }
if ($Version -notmatch '^[a-z0-9][a-z0-9.-]*$') {
    throw "Why: version '$Version' is not a safe file label. Fix: use lowercase letters, digits, dot and dash, e.g. r144-l1down50-r72-87."
}

function Resolve-InputModel([string]$Value) {
    if ([IO.Path]::IsPathRooted($Value)) { $Value } else { Join-Path $ModelsDir $Value }
}

function Get-GgufMagic([string]$Path) {
    # Read four bytes instead of the file: an adopted GGUF is ~145 MB.
    $stream = [IO.File]::OpenRead($Path)
    try {
        $buffer = New-Object byte[] 4
        $read = $stream.Read($buffer, 0, 4)
        if ($read -lt 4) { return '' }
        [Text.Encoding]::ASCII.GetString($buffer)
    } finally {
        $stream.Dispose()
    }
}

function Get-PortState([int]$Port) {
    # A TCP connect is the ground truth: an open socket means the port is in
    # use even when /health answers with an error or nothing at all, which the
    # old health-request probe misread as a free port.
    $client = New-Object Net.Sockets.TcpClient
    try {
        $client.Connect('127.0.0.1', $Port)
        "busy"
    } catch { "free" } finally { $client.Dispose() }
}

$source = Resolve-InputModel $Model
$adoptedPath = Join-Path $ModelsDir "adopt-$Version.gguf"
$livePath = Join-Path $ModelsDir 'adopt-current.gguf'
$identityPath = Join-Path $ModelsDir 'adopt-current.json'

if (-not (Test-Path $source)) {
    throw "Why: $source does not exist. Fix: name the kept model with its wave, e.g. -Model wave27/keep-<name>.gguf."
}
$magic = Get-GgufMagic $source
if ($magic -ne 'GGUF') {
    throw "Why: $source does not start with the GGUF magic. Fix: promote the kept .gguf, not a report or a spec."
}
$hash = (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash
$size = (Get-Item -LiteralPath $source).Length

# The identity sidecar names what is currently live, so the outgoing reference
# sets can be archived under a meaningful label.
$current = if (Test-Path $identityPath) { Get-Content $identityPath -Raw | ConvertFrom-Json } else { $null }
$currentLabel = if ($current -and $current.version) { "$($current.version)" } else { 'pre-promote' }
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$tuningArchive = Join-Path $ArchiveRoot ("tuning-{0}" -f $currentLabel)
$v4Archive = Join-Path $ArchiveRoot ("incumbent-v4-baseline-{0}.json" -f $currentLabel)
if (Test-Path $tuningArchive) { $tuningArchive = "$tuningArchive-$stamp" }
if (Test-Path $v4Archive) { $v4Archive = $v4Archive -replace '\.json$', "-$stamp.json" }

$incumbentBusy = Get-PortState $IncumbentPort
$candidateBusy = Get-PortState $CandidatePort

"source      $source"
"sha256      $hash"
"size        $size bytes"
"versioned   $adoptedPath"
"live alias  $livePath"
"identity    $identityPath"
"outgoing    $currentLabel"
"archive to  $tuningArchive"
"            $v4Archive"
"ports       $IncumbentPort=$incumbentBusy $CandidatePort=$candidateBusy"
if ($Preflight) {
    "preflight   ok (nothing written)"
    exit 0
}

if ($incumbentBusy -ne 'free' -or $candidateBusy -ne 'free') {
    throw "Why: a server is already answering on $IncumbentPort or $CandidatePort. Fix: stop it; re-recording the baselines starts its own servers."
}
$liveHash = if (Test-Path $livePath) { (Get-FileHash -LiteralPath $livePath -Algorithm SHA256).Hash } else { '' }
if ($liveHash -eq $hash -and (Test-Path $identityPath)) {
    "adopt        already live (sha256 matches); re-recording baselines only"
} else {
    Copy-Item -LiteralPath $source -Destination $adoptedPath -Force
    Copy-Item -LiteralPath $source -Destination $livePath -Force
    foreach ($copy in $adoptedPath, $livePath) {
        $copyHash = (Get-FileHash -LiteralPath $copy -Algorithm SHA256).Hash
        if ($copyHash -ne $hash) { throw "Why: $copy has sha256 $copyHash, expected $hash. Fix: re-run promote; do not use the copy." }
    }
    # The reference sets change together, so they are archived together: a
    # tuning directory that exists means a real set is being replaced.
    # $tuningDir, not $tuning: PowerShell variables are case-insensitive and
    # lib.ps1 already owns $Tuning (the live baseline directory).
    $tuningDir = Join-Path $ArchiveRoot 'tuning'
    if (Test-Path $tuningDir) {
        New-Item -ItemType Directory -Force $ArchiveRoot | Out-Null
        Copy-Item $tuningDir $tuningArchive -Recurse -Force
        if (Test-Path $V4Baseline) { Copy-Item $V4Baseline $v4Archive -Force }
    }
    $identity = [ordered]@{ version = $Version; sha256 = $hash; source = $Model; adopted = (Get-Date).ToString('s'); size = $size }
    $identity | ConvertTo-Json -Depth 4 | Set-Content -Path $identityPath -Encoding utf8
    "adopt        copied and verified ($Version)"
}

if (-not $SkipBaselines) {
    "baselines    re-recording the 16 tuning baselines"
    & powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'baselines.ps1') -Count 30
    if ($LASTEXITCODE -ne 0) { throw "Why: tuning baselines failed. Fix: rerun scripts/baselines.ps1; the adopted files are already in place." }
    "baselines    re-recording the v4 cache"
    & powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'baseline-v4.ps1')
    if ($LASTEXITCODE -ne 0) { throw "Why: the v4 cache failed. Fix: rerun scripts/baseline-v4.ps1; the adopted files are already in place." }
}
"promote      done; record the adoption ADR and archive label $currentLabel"
