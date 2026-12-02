# Gate-first candidate testing (ADR-174). Build each spec from the declared
# edge, run the full 11-family gate with a cached baseline and early stop, then
# keep only candidates that survive. A rejected candidate costs one file.
param(
    [Parameter(Mandatory = $true)][string]$Specs,
    [Parameter(Mandatory = $true)][string]$Tensor,
    [Parameter(Mandatory = $true)][string]$Cache,
    [string]$BeforeHttp = 'http://127.0.0.1:8290/v1/chat/completions',
    [string]$Exams = 'exam\v4-split',
    [string]$Grader = 'node probes/grade_checks.mjs',
    [double]$StopFloor = -5.0,
    # Hard ceiling per candidate. A pathological answer can make the grader spin
    # forever (no grader timeout exists), which stalls the whole wave; the
    # watchdog kills that gate and records a Timeout row instead (ADR-183).
    [int]$GateTimeoutSec = 900,
    [string]$Wave = 'gate-sweep',
    # Build from another parent instead of the declared edge. Used for branches
    # measured against a different before-arm (e.g. doses from the baseline).
    [string]$Parent = '',
    [switch]$KeepRejected
)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\lib.ps1"
Set-Location $Root
$edgeState = Join-Path $Root 'runs\science\edge_chain.json'
$DeclaredEdge = (Get-Content $edgeState -Raw | ConvertFrom-Json).model
$Edge = if ($Parent) { $Parent } else { $DeclaredEdge }
if (-not (Test-Path $Edge)) { throw "missing parent model $Edge" }
if (-not (Test-Path $Cache)) { throw "missing cached baseline $Cache for parent $Edge" }
$Chain = Join-Path $Root 'target\release\edge_chain.exe'
# G-009: only the declared edge may be edited directly; any other store model is
# built through edge_chain child, which records the real parent and experiment.
$FromEdge = [string]::Equals([IO.Path]::GetFullPath($Edge), [IO.Path]::GetFullPath($DeclaredEdge), [StringComparison]::OrdinalIgnoreCase)

$waveDir = Join-Path $Root "runs\$Wave"
$modelDir = Join-Path $ModelsDir "gate-sweep\$Wave"
New-Item -ItemType Directory -Force $waveDir, $modelDir | Out-Null

function Quote-Arg([string]$value) {
    if ($value -match '\s') { '"' + $value + '"' } else { $value }
}
$specList = @(Get-ChildItem $Specs -Filter '*.json' | Sort-Object Name)
if ($specList.Count -eq 0) { throw "no specs in $Specs (a directory of subdirectories matches nothing; flatten it)" }
# Multiple-comparison guard: a wave that tests K candidates expects about K*0.05
# false passes at the 5% level, so a lone p=0.04 among 95 is not evidence. Each
# row records the Bonferroni threshold 0.05/K and whether it clears it (ADR-176).
$alpha = 0.05 / [math]::Max(1, $specList.Count)
$rows = @()
foreach ($spec in $specList) {
    $name = $spec.BaseName
    $gguf = Join-Path $modelDir ($name + '.gguf')
    $report = Join-Path $waveDir ($name + '.json')
    if ($FromEdge) {
        & $Anvil edit --spec $spec.FullName --gguf $Edge --tensor $Tensor --out $gguf | Out-Null
    } else {
        & $Chain child --parent $Edge --spec $spec.FullName --tensor $Tensor --out $gguf --wave $Wave --title $name | Out-Null
    }
    if ($LASTEXITCODE -ne 0) { throw "build failed for $name" }
    # A scale applied to values that are already zero produces the parent byte
    # for byte. Gate on it and every result is a rerun of the parent, so refuse
    # instead of spending a gate on a model identical to its parent (ADR-177).
    $builtHash = (Get-FileHash -Path $gguf -Algorithm SHA256).Hash
    if ($builtHash -eq (Get-FileHash -Path $Edge -Algorithm SHA256).Hash) {
        throw "no-op build: $name is byte-identical to $Edge (the edit changed nothing)"
    }
    # $llama, not $server: dot-sourcing lib.ps1 shares one scope, where $Server is
    # the llama-server path. Assigning $server here replaced it with a Process and
    # the second candidate died in Start-Llama (ADR-175).
    $llama = $null
    $row = $null
    try {
        $llama = Start-Llama $gguf $CandidatePort -SlotCount 1
        $watch = [Diagnostics.Stopwatch]::StartNew()
        $afterUrl = "http://127.0.0.1:$CandidatePort/v1/chat/completions"
        # --deterministic removes the run-to-run item noise that the baseline
        # self-run exposed (346 vs 348 on v5-fresh); with it the self-run is
        # exactly 346 vs 346 (ADR-187).
        $gateArgs = @('gate', '--exams', (Quote-Arg $Exams), '--before-http', (Quote-Arg $BeforeHttp),
            '--after-http', (Quote-Arg $afterUrl), '--grader', (Quote-Arg $Grader), '--rust-grading',
            '--batch-grading', '--persistent-grading', '--deterministic', '--jobs', '1', '--timeout-ms', '300000',
            '--stop-on-floor', "$StopFloor", '--baseline-model', (Quote-Arg $Edge),
            '--reuse-before', (Quote-Arg $Cache), '--out', (Quote-Arg $report)) -join ' '
        $gateLog = Join-Path $waveDir ($name + '.gate.log')
        $gate = Start-Process -FilePath $Anvil -ArgumentList $gateArgs -PassThru -NoNewWindow `
            -RedirectStandardOutput $gateLog -RedirectStandardError "$gateLog.err"
        $exited = $gate.WaitForExit($GateTimeoutSec * 1000)
        $watch.Stop()
        if (-not $exited) {
            Stop-Process -Id $gate.Id -Force -ErrorAction SilentlyContinue
            $row = [pscustomobject]@{
                candidate = $name; verdict = 'Timeout'; complete = $false; stopped = $true
                items = 0; pooled_p = $null; alpha = [math]::Round($alpha, 8); passes_bonferroni = $false
                wall_ms = [math]::Round($watch.Elapsed.TotalMilliseconds); category = 'timeout'
                delta_pp = 0; top_gain = ''; top_loss = ''; model = $gguf; parent = $Edge
            }
            $rows += $row
            Write-Output ("{0}: Timeout after {1}s (gate watchdog)" -f $name, $GateTimeoutSec)
            continue
        }
        # Process.ExitCode is not populated reliably after WaitForExit(ms) in
        # Windows PowerShell, and the gate only writes its report on success, so
        # the report is the success signal (ADR-183).
        if (-not (Test-Path $report)) { throw "gate failed for $name (no report)" }
        $doc = Get-Content $report -Raw | ConvertFrom-Json
        # A complete run can be net-zero yet move families in opposite directions
        # (Tradeoff). Record the significant movers so the next wave can act on
        # them instead of reading only the pooled total.
        $sig = @()
        if ($doc.category_p) {
            foreach ($cp in $doc.category_p) {
                $stat = $doc.categories | Where-Object { $_.category -eq $cp.category } | Select-Object -First 1
                if ($stat -and [double]$cp.p -lt 0.05) {
                    $sig += [pscustomobject]@{ category = $cp.category; delta_pp = $stat.delta_pp; p = [double]$cp.p }
                }
            }
        }
        $gain = $sig | Where-Object { $_.delta_pp -gt 0 } | Sort-Object p | Select-Object -First 1
        $loss = $sig | Where-Object { $_.delta_pp -lt 0 } | Sort-Object p | Select-Object -First 1
        $row = [pscustomobject]@{
            candidate = $name
            verdict = $doc.verdict
            complete = $doc.complete
            stopped = $doc.stopped_early
            items = $doc.items
            pooled_p = $doc.pooled_p
            alpha = [math]::Round($alpha, 8)
            passes_bonferroni = ($null -ne $doc.pooled_p -and [double]$doc.pooled_p -lt $alpha)
            wall_ms = [math]::Round($watch.Elapsed.TotalMilliseconds)
            category = $(if ($doc.stopped_early) { $doc.stop_category } else { '' })
            delta_pp = $(if ($doc.stopped_early) { $doc.stop_delta_pp } else { 0 })
            top_gain = $(if ($gain) { "{0} {1:+0.0;-0.0}pp p={2:0.000}" -f $gain.category, $gain.delta_pp, $gain.p } else { '' })
            top_loss = $(if ($loss) { "{0} {1:+0.0;-0.0}pp p={2:0.000}" -f $loss.category, $loss.delta_pp, $loss.p } else { '' })
            model = $gguf
            parent = $Edge
        }
        $rows += $row
        Write-Output ("{0}: {1} items={2} wall={3}ms {4}" -f $name, $row.verdict, $row.items, $row.wall_ms, $row.category)
    } catch {
        Write-Output ("FAIL {0}: {1} at line {2}: {3}" -f $name,
            $_.Exception.GetType().Name, $_.InvocationInfo.ScriptLineNumber, $_.Exception.Message)
        throw
    } finally {
        Stop-Llama $llama
    }
    $keep = ($row -and $row.verdict -eq 'Adopt' -and $row.complete -eq $true)
    if (-not $keep -and -not $KeepRejected) { Remove-Item -Path $gguf -Force -ErrorAction SilentlyContinue }
}

$rows | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $waveDir 'gate-sweep.json')
$rows | Sort-Object { $_.verdict -ne 'Adopt' }, { -$_.items } | Format-Table -AutoSize
Write-Output ("artifacts: " + $waveDir)
