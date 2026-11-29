# Staged screen for manual weight-edit candidates. Spends the least evidence
# first, and reaches the same screen decision a complete gate would:
#   Q0 quick all-fail: 4 calibrated bugfix items (a prefix of the tuning seed)
#   Q1 quick fragility: 10 calibrated bugfix + 10 calibrated context items
#   Q2 collapse probe: 30 generated code-long items at the tuning seed; rejects
#      only at the -20pp floor with six net losses (p=0.02), because the authored
#      code-long family is blind to a three-argument code-generation collapse
#      (ADR-130/-146)
#   S1 full fragility: 30 calibrated items per family (only if Q passes); rejects
#      a floor breach only with headroom and a paired McNemar p<0.05 (ADR-144)
#   F  full fixed-v4 gate with --stop-on-floor: same files, order and cached
#      baseline as the ordinary gate, tail skipped once a family falls below
#      the floor (ADR-107/-108)
# Tuning seeds are reused, so passing here is tuning evidence only: adoption
# needs scripts/confirm.ps1 (fresh OS seeds, deterministic arms) and
# scripts/decide.ps1. Concurrent arms are a filter, never evidence (ADR-112).
param(
    [Parameter(Mandatory = $true)][string]$Candidates,
    [ValidateSet('quick', 's1', 'full')][string]$StopAfter = 'full',
    [double]$GateFloor = -5.0,
    [switch]$Force,
    [string]$Wave = 'wave14',
    # Sharding: run several screens, each owning one port and its own model
    # file. Shard i takes every Shards-th candidate so drift spreads evenly.
    [int]$Shard = 0,
    [int]$Shards = 1,
    [int]$Port = 0,
    [int]$Threads = 8,
    # Keep the scratch chain and final candidate GGUF under the model store for
    # inspection. Off by default: an editable chain is reproducible from the
    # spec with scripts/rebuild.ps1, and leaving ~290 MB per candidate behind
    # had quietly filled the store with 1.6 GB of unreferenced weights
    # (ADR-147).
    [switch]$KeepScratch
)
. "$PSScriptRoot\lib.ps1"
Set-Location $Root
$waveDir = Join-Path $Root ('runs\' + $Wave)
New-Item -ItemType Directory -Force $waveDir | Out-Null
$seeds = Get-Content (Join-Path $Tuning 'tuning-seeds.json') -Raw | ConvertFrom-Json
$CandidatePort = if ($Port -gt 0) { $Port } else { $CandidatePort }
$results = Join-Path $waveDir $(if ($Shards -gt 1) { "fast-results-$Shard.jsonl" } else { 'fast-results.jsonl' })
$QuickFloor = -30.0
$Floor = -5.0
# Q2 runs 30 generated code-long items: at n=30 the -20pp floor is six net
# losses (McNemar p=0.02), where ten items made the same floor two items and
# p=0.5 (ADR-146). The point is to catch a collapse, not a small loss.
$QuickCodeFloor = -20.0
$done = @{}
if (Test-Path $results) { Get-Content $results | ForEach-Object { $done[($_ | ConvertFrom-Json).candidate] = $true } }

function Incumbent-Prefix([string]$Surface, [string]$Category, [int]$Count, [string]$Generator) {
    # A baseline is only evidence if it measured the same items. The generator
    # version is written into every generated report, so a baseline recorded
    # before a generator change is refused instead of being compared item for
    # item against different prompts (ADR-135). One wave was screened that way:
    # scale 0.75 and below looked like code-long collapses only because the
    # baseline predated the seeded-draw generator.
    $file = Join-Path $Tuning "inc-$Surface-$Category.json"
    $before = Get-Content $file -Raw | ConvertFrom-Json
    $recorded = "$($before.generator)"
    if ($recorded -ne $Generator) {
        throw "stale baseline $file : recorded generator '$recorded' but this run generates '$Generator'. Fix: re-record it with scripts/baselines.ps1 (ADR-135)."
    }
    @($before.outcomes | Where-Object { [int]($_.id.Substring($_.id.LastIndexOf('-') + 1)) -lt $Count })
}

function Get-McNemarP([int]$Lost, [int]$Gained) {
    # Exact two-sided McNemar (binomial sign test) on paired item outcomes. The
    # confirmation already refuses to treat a two-item dip at n=30 as evidence
    # (ADR-126/-129), but S1 still rejected on any -5pp family at n=30, where
    # four net items give p=0.125. Wave 23's control row proved the cost: the
    # known-good half-scale was rejected by a four-item calibrated-context dip
    # on the re-recorded items. S1 now rejects only on a breach the paired test
    # supports; anything else is recorded and left to the full gate, which has
    # 105-139 items per family (ADR-144).
    $n = $Lost + $Gained
    if ($n -eq 0) { return 1.0 }
    $tail = 0.0
    $small = [Math]::Min($Lost, $Gained)
    $choose = 1.0
    for ($k = 0; $k -le $small; $k++) {
        if ($k -gt 0) { $choose = $choose * ($n - $k + 1) / $k }
        $tail += $choose * [Math]::Pow(0.5, $n)
    }
    [Math]::Min(1.0, 2.0 * $tail)
}

function Probe-Count([string]$OutDir, [string]$Surface, [string]$Category, [int]$Count) {
    $out = Join-Path $OutDir "probe-$Surface-$Category-$Count.json"
    # Deterministic arms: concurrent requests change batch composition and flip
    # items, so a stage that rejects must be reproducible (ADR-112).
    $probeArgs = @('probe-exam', '--generate', '--category', $Category, '--count', "$Count", '--probe-http',
        "http://127.0.0.1:$CandidatePort/v1/chat/completions", '--grader', 'node probes/grade_checks.mjs',
        '--rust-grading', '--persistent-grading', '--deterministic', '--timeout-ms', '300000',
        '--seed', $seeds."$Surface/$Category", '--out', $out)
    if ($Surface -eq 'cal') { $probeArgs += '--calibrated' }
    $started = Get-Date
    Invoke-Anvil $probeArgs | Out-Null
    $report = Get-Content $out -Raw | ConvertFrom-Json
    if ($report.failed_probes -ne 0) { throw "failed probes in $out" }
    $before = Incumbent-Prefix $Surface $Category $Count "$($report.generator)"
    $beforePass = @($before | Where-Object { $_.passed }).Count
    # Pair by item id so the breach can be tested, not only counted.
    $afterById = @{}
    foreach ($item in $report.outcomes) { $afterById["$($item.id)"] = [bool]$item.passed }
    $lost = 0; $gained = 0
    foreach ($item in $before) {
        $afterPassed = $afterById["$($item.id)"]
        if ($null -eq $afterPassed) { continue }
        if ($item.passed -and -not $afterPassed) { $lost++ }
        elseif (-not $item.passed -and $afterPassed) { $gained++ }
    }
    [ordered]@{
        family = "$Surface/$Category"; count = $Count
        before = $beforePass; after = $report.checks_passed; total = $report.checks_total
        delta_pp = [Math]::Round(100.0 * ($report.checks_passed - $beforePass) / $report.checks_total, 3)
        items_lost = $lost; items_gained = $gained; mcnemar_p = [Math]::Round((Get-McNemarP $lost $gained), 6)
        wall_ms = [Math]::Round(((Get-Date) - $started).TotalMilliseconds)
    }
}

function Invoke-Stages([string]$Dir, [bool]$Retry) {
    # Runs Q0/Q1/S1/F for one candidate and returns the outcome. The retry path
    # re-runs the same stages after an infrastructure failure; the only
    # difference is that its rejection reasons say so.
    $suffix = if ($Retry) { ' (after retry)' } else { '' }
    $result = @{ stage = 'Q1'; reason = $null; families = @(); q0 = $null; quick = @(); gate = $null; stopped = $false; floorLimited = @() }
    $q0 = Probe-Count $Dir 'cal' 'bugfix' 4
    $result.q0 = $q0
    if ($q0.after -eq 0) {
        $result.stage = 'Q0'
        $result.reason = "quick all-fail on 4: cal/bugfix 0/$($q0.total)$suffix"
        return $result
    }
    foreach ($key in 'cal/bugfix', 'cal/context') {
        $result.quick += Probe-Count $Dir 'cal' ($key -split '/')[1] 10
    }
    $badQuick = @($result.quick | Where-Object { $_.delta_pp -le $QuickFloor })
    if ($badQuick.Count) {
        $result.reason = "quick fragility$suffix : " + (($badQuick | ForEach-Object { "$($_.family) $($_.delta_pp)pp" }) -join ', ')
        $result.reason = $result.reason -replace ' : ', ': '
        return $result
    }
    # Q2: generated code-long. The authored v4 code-long family cannot see a
    # collapse in three-argument code generation (the wave-17 layer-1 down edit
    # scored -2.9pp there while generated code-long fell 28/30 to 18/30), so a
    # generated code-long probe at the tuning seed is the cheapest place to
    # catch it (ADR-130). It runs 30 items, not 10: at n=10 the -20pp floor is
    # two items (McNemar p=0.5), which is not distinguishable from noise, and
    # wave 25 rejected two candidates on exactly that motion. At n=30 the same
    # floor is six items (p=0.02), the tuning baseline already holds 30 items,
    # and the first ten of the 30-item draw reproduce the old 10-item prefix
    # because the generator draws sequentially from the seeded stream (ADR-146).
    $result.codeLong = Probe-Count $Dir 'gen' 'code-long' 30
    if ($result.codeLong.delta_pp -le $QuickCodeFloor) {
        if ($result.codeLong.items_lost -ge 6) {
            $result.stage = 'Q2'
            $result.reason = "generated code-long$suffix : $($result.codeLong.after)/$($result.codeLong.total) vs $($result.codeLong.before)/$($result.codeLong.total) ($($result.codeLong.delta_pp)pp, lost $($result.codeLong.items_lost), mcnemar p=$($result.codeLong.mcnemar_p))"
            return $result
        }
        # A smaller dip cannot be told apart from noise at this size, so it is
        # recorded and the full gate decides (ADR-146).
        $result.floorLimited += $result.codeLong
    }
    $result.stage = 'S1'
    foreach ($key in 'cal/bugfix', 'cal/context') {
        $row = Probe-Count $Dir 'cal' ($key -split '/')[1] 30
        $result.families += $row
        if ($row.delta_pp -le $Floor) {
            # A floor breach is only a rejection if the paired test supports it.
            # At n=30 a four-item dip is p=0.125, and wave 23's control row was
            # rejected by exactly that motion; the full gate has 105-139 items
            # per family and is the stage allowed to reject at the floor.
            $headroom = $row.before -ge ($row.total / 3.0)
            if ($headroom -and $row.mcnemar_p -lt 0.05) {
                $result.reason = "fragility: $($row.family) $($row.delta_pp)pp (mcnemar p=$($row.mcnemar_p))$suffix"
                return $result
            }
            $result.floorLimited += $row
        }
    }
    if ($StopAfter -ne 'full') { return $result }
    $result.stage = 'F'
    $gateOut = Join-Path $Dir 'fullgate.json'
    # Deterministic arms, matching how the cached baseline was recorded: the
    # cache identity includes the job count, and a concurrent probe changes
    # batch composition (ADR-112). A screen that mixed the two could not reuse
    # the baseline at all.
    Invoke-Anvil @('gate', '--exams', (Join-Path $Root 'exam\v4-split'),
        '--before-http', "http://127.0.0.1:$IncumbentPort/v1/chat/completions",
        '--after-http', "http://127.0.0.1:$CandidatePort/v1/chat/completions",
        '--grader', 'node probes/grade_checks.mjs', '--rust-grading', '--persistent-grading',
        '--deterministic', '--timeout-ms', '300000', '--out', $gateOut,
        '--baseline-model', $Incumbent, '--reuse-before', $V4Baseline,
        '--stop-on-floor', "$GateFloor") | Out-Null
    $gate = Get-Content $gateOut -Raw | ConvertFrom-Json
    $result.gate = $gate
    $result.stopped = [bool]$gate.stopped_early
    if ($gate.stopped_early) {
        $result.reason = "v4 floor: $($gate.stop_category) $($gate.stop_delta_pp)pp at $($gate.stop_exam) ($($gate.items) items)"
        return $result
    }
    $bad = @($gate.categories | Where-Object { $_.delta_pp -le $Floor })
    if ($bad.Count) {
        $result.reason = "v4 floor: " + (($bad | ForEach-Object { "$($_.category) $($_.delta_pp)pp" }) -join ', ')
        return $result
    }
    $before = ($gate.categories | Measure-Object before_pass -Sum).Sum
    $after = ($gate.categories | Measure-Object after_pass -Sum).Sum
    # A loss and a tie are different: a tie means the edit did nothing, a loss
    # means it did harm. The message says which, and names the families that
    # moved down most.
    if ($after -lt $before) {
        $worst = ($gate.categories | Sort-Object delta_pp | Select-Object -First 2 |
            ForEach-Object { "$($_.category) $($_.delta_pp)pp" }) -join ', '
        $result.reason = "v4 loss: $before -> $after ($worst)"
    } elseif ($after -eq $before) {
        $result.reason = "v4 tie: $before -> $after (the edit changed nothing measurable)"
    }
    return $result
}

# ConvertFrom-Json emits a top-level array as one object under PowerShell 5.1,
# so enumerate through ForEach-Object before indexing candidates by shard.
$all = @(Get-Content $Candidates -Raw | ConvertFrom-Json | ForEach-Object { $_ })
$index = -1
$consecutiveInfra = 0
foreach ($c in $all) {
    $index++
    if ($Shards -gt 1 -and ($index % $Shards) -ne $Shard) { continue }
    if ($done[$c.name] -and -not $Force) { continue }
    $dir = Join-Path $waveDir "f-$($c.name)"
    New-Item -ItemType Directory -Force $dir | Out-Null
    $steps = @($c.chain)
    $model = Get-ModelPath ("_scratch\{0}\fast-candidate-{1}.gguf" -f $Wave, $CandidatePort)
    if (Test-Path $model) { Remove-Item $model -Force }
    $source = $Incumbent
    $digests = @()
    $editStarted = Get-Date
    try {
        for ($k = 0; $k -lt $steps.Count; $k++) {
            $spec = Join-Path $dir "spec-$k.json"
            @{ edits = @($steps[$k].edits) } | ConvertTo-Json -Depth 6 -Compress | Set-Content -Path $spec -Encoding ascii
            $digests += ((Invoke-Anvil @('plan', '--spec', $spec)) -join ' ') -replace '.*digest ([0-9a-f]+).*', '$1'
            $target = if ($k -eq $steps.Count - 1) { $model } else { Get-ModelPath ("_scratch\{0}\chain-{1}-{2}.gguf" -f $Wave, $Shard, $k) }
            Invoke-Anvil @('edit', '--spec', $spec, '--gguf', $source, '--tensor', $steps[$k].tensor, '--out', $target) | Out-Null
            $source = $target
        }
        if ($digests.Count -ne $steps.Count -or $steps.Count -eq 0 -or -not (Test-Path $model)) { throw "no edit step ran for $($c.name)" }
        $editMs = [Math]::Round(((Get-Date) - $editStarted).TotalMilliseconds)
    } catch {
        # An invalid candidate (a row index past the tensor) rejects itself
        # rather than aborting the screen.
        $errLine = [ordered]@{ kind = 'fast_screen_error'; candidate = $c.name
            error = ($_.Exception.Message -replace '\s+', ' ').Trim()
            host = 'windows'; ts = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds() }
        $errJson = $errLine | ConvertTo-Json -Compress
        Add-Content $results $errJson -Encoding utf8
        Write-Measurement $errLine
        "{0,-30} ERR {1}" -f $c.name, $errLine.error
        continue
    }
    $started = Get-Date
    $timings = [ordered]@{ edit_ms = $editMs }
    $cand = $null
    $outcome = $null
    $infra = $null
    try {
        $loadStarted = Get-Date
        $cand = Start-Llama $model $CandidatePort $Threads
        $timings.load_ms = [Math]::Round(((Get-Date) - $loadStarted).TotalMilliseconds)
        $stageStarted = Get-Date
        $outcome = Invoke-Stages $dir $false
        if ($outcome.stage -eq 'F') { $timings.full_ms = [Math]::Round(((Get-Date) - $stageStarted).TotalMilliseconds) }
    } catch {
        $infra = ($_.Exception.Message -replace '\s+', ' ').Trim()
    } finally {
        Stop-Llama $cand
    }
    if ($infra) {
        # Infrastructure failure (probe timeout under host load, a server that
        # died) costs one retry, not the run (ADR-117).
        $first = $infra
        $second = $null
        if (-not $env:ANVIL_SCREEN_NO_RETRY) {
            "{0,-30} RETRY {1}" -f $c.name, $first
            $cand = $null
            try {
                $cand = Start-Llama $model $CandidatePort $Threads
                $outcome = Invoke-Stages $dir $true
            } catch {
                $second = ($_.Exception.Message -replace '\s+', ' ').Trim()
            } finally {
                Stop-Llama $cand
            }
        } else {
            $second = $first
        }
        if ($second) {
            $errLine = [ordered]@{ kind = 'fast_screen_infra_error'; candidate = $c.name
                first_error = $first; retry_error = $second
                host = 'windows'; ts = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds() }
            Add-Content $results ($errLine | ConvertTo-Json -Compress) -Encoding utf8
            Write-Measurement $errLine
            "{0,-30} INFRA {1}" -f $c.name, $second
            $consecutiveInfra++
            if ($consecutiveInfra -ge 3) {
                throw "screen stopped after $consecutiveInfra consecutive infrastructure failures; last: $second"
            }
            continue
        }
    }
    $line = [ordered]@{
        kind = 'fast_screen'; candidate = $c.name; spec_chain = @('incumbent') + $digests
        tensors = @($steps | ForEach-Object { $_.tensor } | Select-Object -Unique)
        quick_floor_pp = $QuickFloor; floor_pp = $Floor
        q0_bugfix = $outcome.q0; quick_families = $outcome.quick; code_long_quick = $outcome.codeLong
        tuning_families = $outcome.families
        floor_limited = $outcome.floorLimited
        stage_reached = $outcome.stage; decision = $(if ($outcome.reason) { 'Reject' } else { 'Advance' })
        reason = $outcome.reason
    }
    if ($outcome.gate) {
        $line.v4_categories = $outcome.gate.categories
        $line.v4_stopped_early = $outcome.stopped
        if (-not $outcome.stopped) {
            $line.v4_before = ($outcome.gate.categories | Measure-Object before_pass -Sum).Sum
            $line.v4_after = ($outcome.gate.categories | Measure-Object after_pass -Sum).Sum
            $line.v4_pooled_p = $outcome.gate.pooled_p
            $line.v4_verdict = $outcome.gate.verdict
        }
    }
    $timings.total_ms = [Math]::Round(((Get-Date) - $started).TotalMilliseconds)
    $line.stage_ms = $timings
    $line.wall_ms = $timings.total_ms
    $line.stop_after = $StopAfter
    $line.seed_source = 'tuning seeds (runs/wave11/tuning); not confirmation evidence'
    $line.transport = "rust-http deterministic slots=$Slots ctx=1024/slot t=$Threads temp=0 max_tokens=160"
    $line.shard = $Shard; $line.shards = $Shards
    $line.host = 'windows'; $line.cpu = 'Intel i5-14400F'; $line.threads = $Threads
    $line.ts = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
    $consecutiveInfra = 0
    Add-Content $results ($line | ConvertTo-Json -Depth 8 -Compress) -Encoding utf8
    Write-Measurement $line
    "{0,-30} {1} {2} {3} {4} ms" -f $c.name, $outcome.stage, $line.decision, $(if ($outcome.reason) { $outcome.reason } else { 'clean' }), $line.wall_ms
    # The candidate GGUF and its chain are reproducible from the spec, so they
    # are removed once the row is recorded unless -KeepScratch asked otherwise.
    if (-not $KeepScratch) {
        $scratchDir = Join-Path $ModelsDir ("_scratch\{0}" -f $Wave)
        Remove-Item $model, (Join-Path $scratchDir "chain-$Shard-*.gguf") -Force -ErrorAction SilentlyContinue
    }
}
