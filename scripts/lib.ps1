# Shared helpers for anvil's measurement pipeline (screen, confirm, decide).
# Canonical location: scripts/. Reports stay under runs/ (git-ignored); every
# GGUF the pipeline reads or writes lives in the model store below.
#
# Environment overrides, so the pipeline is not tied to one machine:
#   ANVIL_MODELS_DIR    model store for candidates, incumbents and scratch
#                       edits (default E:\CodingWorkspace\AI-Models\Anvil-Models)
#   ANVIL_LLAMA_SERVER  path to llama-server.exe
#   ANVIL_INCUMBENT     path to a specific incumbent GGUF (default
#                       <model store>/adopt-current.gguf)
#   ANVIL_BACKEND       auto | cpu | vulkan (default auto: Vulkan when its
#                       build exists, else CPU). Vulkan and CPU use different
#                       default ports so a baseline cache is never reused
#                       across backends.
#   ANVIL_PORT_INCUMBENT / ANVIL_PORT_CANDIDATE  server ports (default 8270/8271
#                       for CPU, 8290/8291 for Vulkan)
$ErrorActionPreference = 'Stop'
$Root = (Resolve-Path "$PSScriptRoot\..").Path
$Anvil = Join-Path $Root 'target\release\anvil.exe'

$Engines = Join-Path (Split-Path $Root -Parent) 'modelduck\engines\bin'
$CpuServer = Join-Path $Engines 'llama.cpp-cpu\llama-server.exe'
$VulkanServer = Join-Path $Engines 'llama.cpp-vulkan\llama-server.exe'
$Backend = if ($env:ANVIL_BACKEND) { $env:ANVIL_BACKEND.ToLowerInvariant() } else { 'auto' }
$Server = if ($env:ANVIL_LLAMA_SERVER) {
    $env:ANVIL_LLAMA_SERVER
} elseif ($Backend -eq 'cpu') {
    $CpuServer
} elseif ($Backend -eq 'vulkan') {
    if (-not (Test-Path $VulkanServer)) { throw "ANVIL_BACKEND=vulkan but '$VulkanServer' is missing" }
    $VulkanServer
} elseif (Test-Path $VulkanServer) {
    # Measured on this host: Vulkan 554-607 tok/s versus CPU 250-268 tok/s,
    # with comprehension -2.2pp (p=0.45) and reasoning +2.9pp (p=0.22).
    $VulkanServer
} else {
    $CpuServer
}
$IsVulkan = $Server -match 'vulkan'
$env:ANVIL_BACKEND_NAME = if ($IsVulkan) { 'vulkan' } else { 'cpu' }
$ModelsDir = if ($env:ANVIL_MODELS_DIR) { $env:ANVIL_MODELS_DIR } else { 'E:\CodingWorkspace\AI-Models\Anvil-Models' }
# adopt-current.gguf is the one incumbent path every script reads. It is a
# plain copy, replaced (never edited in place) when a candidate is adopted, so
# an edit through the alias cannot corrupt a versioned adopted file; the
# versioned sibling, e.g. adopt-r144-l1down50-r72-87.gguf, is the provenance
# copy named in the ADR (ADR-149).
$Incumbent = if ($env:ANVIL_INCUMBENT) { $env:ANVIL_INCUMBENT } else { Join-Path $ModelsDir 'adopt-current.gguf' }
# Separate default ports keep CPU and Vulkan baseline caches distinct; a
# cache proves the model, exam and probe identity, not the backend build.
$IncumbentPort = if ($env:ANVIL_PORT_INCUMBENT) { [int]$env:ANVIL_PORT_INCUMBENT } elseif ($IsVulkan) { 8290 } else { 8270 }
$CandidatePort = if ($env:ANVIL_PORT_CANDIDATE) { [int]$env:ANVIL_PORT_CANDIDATE } elseif ($IsVulkan) { 8291 } else { 8271 }
$Slots = 4
$Tuning = Join-Path $Root 'runs\wave11\tuning'
$V4Baseline = Join-Path $Root 'runs\wave11\incumbent-v4-baseline.json'
$Measurements = Join-Path $Root 'runs\measurements.jsonl'

# Resolve a model path inside the store and make its directory. One function so
# the store can move by changing ANVIL_MODELS_DIR (or the default above); no
# script writes a GGUF under runs/ any more.
function Get-ModelPath([string]$Relative) {
    $path = Join-Path $ModelsDir $Relative
    New-Item -ItemType Directory -Force (Split-Path $path -Parent) | Out-Null
    $path
}

function Get-Served-Model([int]$Port) {
    (Invoke-RestMethod -Uri "http://127.0.0.1:$Port/props" -TimeoutSec 2).model_path
}

function Start-Llama([string]$Model, [int]$Port, [int]$Threads = 8, [int]$SlotCount = $Slots) {
    # 8 threads is measured, not assumed: on the i5-14400F (10c/16t) the
    # incumbent scored 131.6 tok/s median and 547 ms median item latency with
    # t=8 versus 118.4 tok/s and 595 ms with t=4 (40-item calibrated bugfix,
    # ABBA, runs/wave13/threads.jsonl). Historical waves ran with t=4.
    # A server already answering on this port would be measured in place of
    # $Model, so refuse to start rather than trust the health check.
    if (-not (Test-Path $Server)) { throw "missing llama-server at '$Server'; set ANVIL_LLAMA_SERVER" }
    $busy = $false
    # hygiene: allow any failure here means the port is free to start on
    try { Invoke-RestMethod -Uri "http://127.0.0.1:$Port/health" -TimeoutSec 2 | Out-Null; $busy = $true } catch { }
    if ($busy) { throw "port $Port already serves a model; stop that server before starting another" }
    $logDir = Join-Path $Root 'runs\logs'
    New-Item -ItemType Directory -Force $logDir | Out-Null
    $log = Join-Path $logDir "server-$Port.log"
    $args = @('-m', $Model, '--host', '127.0.0.1', '--port', "$Port", '-t', "$Threads", '-np', "$SlotCount",
        '-c', "$(1024 * $SlotCount)", '--no-webui')
    if ($Server -match 'vulkan') { $args += @('-ngl', '99') }
    $process = Start-Process -FilePath $Server -ArgumentList $args -PassThru -WindowStyle Hidden `
        -RedirectStandardOutput $log -RedirectStandardError "$log.err"
    $deadline = (Get-Date).AddSeconds(120)
    while ((Get-Date) -lt $deadline) {
        if ($process.HasExited) { throw "llama-server on $Port exited early; see $log.err" }
        try {
            $health = Invoke-RestMethod -Uri "http://127.0.0.1:$Port/health" -TimeoutSec 2
            if ($health.status -eq 'ok') {
                # A stale server on this port would answer both /health and the
                # probes, so prove it serves the model that was asked for.
                $served = Get-Served-Model $Port
                if (-not $served) { throw "port $Port has a healthy server with no model_path" }
                $want = [IO.Path]::GetFullPath($Model)
                $got = [IO.Path]::GetFullPath($served)
                if (-not [string]::Equals($got, $want, [StringComparison]::OrdinalIgnoreCase)) {
                    Stop-Llama $process
                    throw "port $Port serves '$served', expected '$Model'"
                }
                return $process
            }
        # hygiene: allow a failed poll is retried until the deadline; only the
        # stale-server refusals above (messages starting "port ") rethrow
        } catch {
            if ($_.Exception.Message -like "port *") { throw }
        }
        Start-Sleep -Milliseconds 250
    }
    Stop-Llama $process
    throw "llama-server on $Port did not become healthy"
}

function Stop-Llama($Process) {
    if ($Process -and -not $Process.HasExited) {
        Stop-Process -Id $Process.Id -Force -ErrorAction SilentlyContinue
        $Process.WaitForExit(10000) | Out-Null
    }
}

function Invoke-Anvil([string[]]$Arguments) {
    # A native command's stderr becomes a terminating NativeCommandError under
    # $ErrorActionPreference = 'Stop', which dies before the exit code is read
    # and reports an empty "anvil.exe :" line instead of the real message. Two
    # wave-22 attempts failed that way with no diagnostic. Scoping the
    # preference to Continue keeps stderr in the output and lets the exit code
    # decide, which is what the throw below is for.
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $output = & $Anvil @Arguments 2>&1 | ForEach-Object { "$_" }
        $code = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $previous
    }
    if ($code -ne 0) { throw "anvil failed ($code): $($Arguments -join ' ')`n$($output | Select-Object -Last 5)" }
    $output
}

function Write-Measurement([object]$Line) {
    # One JSON object per line, appended to the shared measurement log (G-001).
    New-Item -ItemType Directory -Force (Split-Path $Measurements -Parent) | Out-Null
    Add-Content $Measurements ($Line | ConvertTo-Json -Depth 8 -Compress) -Encoding utf8
}

function Test-FloorStop([double]$DeltaPp, [int]$BeforePasses, [int]$Total, [double]$FloorPp, [int]$MinItems = 3) {
    # A floor trip is decisive only when the family can resolve it twice over.
    # Headroom: at 4/30 a two-item dip reads as -6.7pp, so the same weights can
    # stop on one seed and pass on another (ADR-126); families under a third
    # passing are measured on instead of stopping the run. Granularity: at n=30
    # the -5pp floor is 1.5 items, so any two-item swing trips it while a paired
    # test on two discordant items can never be significant; a stop therefore
    # needs at least MinItems net item losses, and a smaller dip is recorded and
    # measured past (ADR-129).
    if ($DeltaPp -gt $FloorPp) { return $false }
    if ($BeforePasses -lt [int][Math]::Ceiling($Total / 3.0)) { return $false }
    $lostItems = [int][Math]::Round($DeltaPp * $Total / 100.0)
    return (-$lostItems) -ge $MinItems
}
