# Fresh confirmation (G-004) for one kept candidate. For each category the
# first arm draws its seed from OS entropy (--random-seed) and the other arm
# reuses that seed, so both see identical unseen items. Arm order alternates by
# category so drift does not favour either arm. Both arms are deterministic
# (ADR-112): concurrent requests change batch composition and flip items.
param(
    [Parameter(Mandatory = $true)][string]$Name,
    [string]$Wave = 'wave14',
    # Prompt to switch the mode when the candidate was kept by another wave.
    [switch]$AllowConcurrent,
    # A fresh family at or below this delta (pp) already makes decide.ps1 reject,
    # so the rest of the run cannot change the verdict and is skipped (same logic
    # as the gate's --stop-on-floor, ADR-107). -NoEarlyStop measures every family.
    [double]$StopOnFloor = -5.0,
    # Items per family. 60 is the minimum at which a 5pp floor breach is always
    # three items, which is exactly the stop rule's minimum, so the stop stage
    # and decide.ps1's rejection rule cannot disagree about what is resolvable
    # (ADR-131). Smaller counts are refused unless -NoEarlyStop is given.
    [int]$Items = 60,
    # Reuse arm pairs left by an interrupted attempt in this wave directory when
    # they are valid evidence for this run (same seed in both arms, full item
    # count, no failed probes, same generator, same determinism mode). A crash
    # 20 minutes into a 120-item confirmation otherwise throws that work away.
    [switch]$Resume,
    # Start over even if arm reports exist: delete them and write fresh ones.
    [switch]$Fresh,
    [switch]$NoEarlyStop
)
. "$PSScriptRoot\lib.ps1"
Set-Location $Root
if (-not $NoEarlyStop -and $StopOnFloor -gt -5.0) {
    throw "-StopOnFloor $StopOnFloor would stop before decide.ps1's -5pp rejection rule; use -5 or lower, or -NoEarlyStop"
}
if (-not $NoEarlyStop -and $Items -lt 60) {
    throw "-Items $Items cannot resolve a $StopOnFloor pp floor: a breach would be fewer than three items, which scripts/decide.ps1 would reject while the stop rule calls it noise; use 60 or more, or -NoEarlyStop"
}
$model = Get-ModelPath ("{0}\keep-{1}.gguf" -f $Wave, $Name)
if (-not (Test-Path $model)) { throw "missing $model; rebuild it from its spec chain first (scripts/rebuild.ps1)" }
$dir = Join-Path $Root ("runs\{0}\confirm-{1}" -f $Wave, $Name)
New-Item -ItemType Directory -Force $dir | Out-Null
if ($Resume -and $Fresh) { throw "-Resume and -Fresh contradict each other; pick one" }
# Sweeps and merged reports are derived from arms, so a leftover copy from an
# interrupted attempt could be read by decide.ps1 as this run's result. Remove
# them unconditionally; raw arm reports stay unless -Fresh is given.
Remove-Item (Join-Path $dir '*-sweep.json'), (Join-Path $dir '*-merged.json') -Force -ErrorAction SilentlyContinue
$existingArms = @(Get-ChildItem $dir -Filter '*.json' -File | Where-Object { $_.Name -match '^(gen|cal)-.+-before\.json$' -or $_.Name -match '^(gen|cal)-.+-after\.json$' })
if ($existingArms.Count -and -not $Resume -and -not $Fresh) {
    throw "$($existingArms.Count) arm report(s) already exist in $dir from an interrupted attempt; use -Resume to reuse valid pairs or -Fresh to overwrite them"
}
if ($Fresh -and $existingArms.Count) {
    Remove-Item $existingArms.FullName -Force
}
# A resumed generated arm is only evidence if it measured the same items as
# this binary generates. The tuning baselines are re-recorded after any
# generator change (ADR-135), so their version is the trusted current one.
$expectedGenerator = ''
$baselineProbe = Join-Path $Tuning 'inc-gen-reasoning.json'
if (Test-Path $baselineProbe) {
    $expectedGenerator = (Get-Content $baselineProbe -Raw | ConvertFrom-Json).generator
}
$generated = @('reasoning', 'recall', 'context', 'comprehension', 'coding', 'code-long', 'bugfix', 'bugfix-long', 'bugfix-repo', 'public-code', 'code-repo')
$calibrated = @('reasoning', 'recall', 'context', 'comprehension', 'bugfix')
$url = @{ before = "http://127.0.0.1:$IncumbentPort/v1/chat/completions"; after = "http://127.0.0.1:$CandidatePort/v1/chat/completions" }
$resumedCategories = @()

function Get-ResumePair([string]$Surface, [string]$Category) {
    if (-not $Resume) { return $null }
    $beforePath = Join-Path $dir "$Surface-$Category-before.json"
    $afterPath = Join-Path $dir "$Surface-$Category-after.json"
    if (-not (Test-Path $beforePath) -or -not (Test-Path $afterPath)) { return $null }
    $reportBefore = Get-Content $beforePath -Raw | ConvertFrom-Json
    $reportAfter = Get-Content $afterPath -Raw | ConvertFrom-Json
    if ($reportBefore.failed_probes -ne 0 -or $reportAfter.failed_probes -ne 0) { return $null }
    if ("$($reportBefore.seed)" -ne "$($reportAfter.seed)") { return $null }
    if (@($reportBefore.outcomes).Count -ne $Items -or @($reportAfter.outcomes).Count -ne $Items) { return $null }
    if (-not $AllowConcurrent -and (-not $reportBefore.deterministic -or -not $reportAfter.deterministic)) { return $null }
    if ("$($reportBefore.generator)" -ne "$($reportAfter.generator)") { return $null }
    if ($Surface -eq 'gen' -and $expectedGenerator -and "$($reportBefore.generator)" -ne $expectedGenerator) { return $null }
    return @{ reports = @{ before = $reportBefore; after = $reportAfter }; seed = "$($reportBefore.seed)" }
}

function Arm([string]$Surface, [string]$Category, [string]$ArmName, [string]$Seed) {
    $out = Join-Path $dir "$Surface-$Category-$ArmName.json"
    $armArgs = @('probe-exam', '--generate', '--category', $Category, '--count', "$Items", '--probe-http', $url[$ArmName],
        '--grader', 'node probes/grade_checks.mjs', '--rust-grading', '--persistent-grading',
        '--timeout-ms', '300000', '--out', $out)
    if (-not $AllowConcurrent) { $armArgs += '--deterministic' }
    if ($Surface -eq 'cal') { $armArgs += '--calibrated' }
    $armArgs += $(if ($Seed) { @('--seed', $Seed) } else { @('--random-seed') })
    Invoke-Anvil $armArgs | Out-Null
    Get-Content $out -Raw | ConvertFrom-Json
}

$inc = $null
$cand = $null
$summary = @()
$stopped = $null
$floorLimited = @()
try {
    $inc = Start-Llama $Incumbent $IncumbentPort
    $cand = Start-Llama $model $CandidatePort
    foreach ($surface in 'gen', 'cal') {
        $categories = if ($surface -eq 'gen') { $generated } else { $calibrated }
        $merged = @{ before = @(); after = @() }
        $timing = @{ before = @(); after = @() }
        $seeds = [ordered]@{}
        $index = 0
        $surfaceGenerators = @()
        $surfaceResumed = @()
        foreach ($category in $categories) {
            # An interrupted attempt leaves arm pairs behind; a valid pair is
            # the same evidence a fresh probe would produce, so reuse it and
            # spend the time on the families that were never measured.
            $pair = Get-ResumePair $surface $category
            if ($pair) {
                $reports = $pair.reports
                $seed = $pair.seed
                $resumedCategories += "$surface/$category"
            } else {
                $order = if ($index % 2 -eq 0) { @('before', 'after') } else { @('after', 'before') }
                $first = Arm $surface $category $order[0] $null
                $seed = "$($first.seed)"
                $second = Arm $surface $category $order[1] $seed
                $reports = @{ $order[0] = $first; $order[1] = $second }
            }
            $seeds[$category] = $seed
            $surfaceGenerators += "$($reports.after.generator)"
            if ($pair) { $surfaceResumed += "$surface/$category" }
            foreach ($armName in 'before', 'after') {
                if ($reports[$armName].failed_probes -ne 0) { throw "$surface $category $armName had failed probes" }
                $merged[$armName] += $reports[$armName].outcomes
                $timing[$armName] += [double]$reports[$armName].median_item_ms
            }
            $index += 1
            $n = @($reports.before.outcomes).Count
            $passedBefore = @($reports.before.outcomes | Where-Object { $_.passed }).Count
            $passedAfter = @($reports.after.outcomes | Where-Object { $_.passed }).Count
            $delta = [math]::Round(100.0 * ($passedAfter - $passedBefore) / $n, 3)
            if (-not $NoEarlyStop -and $delta -le $StopOnFloor) {
                if (Test-FloorStop $delta $passedBefore $n $StopOnFloor) {
                    $stopped = [ordered]@{ surface = $surface; category = $category; delta_pp = $delta; floor_pp = $StopOnFloor }
                    break
                }
                # A family that cannot resolve the floor (too little headroom,
                # or a dip smaller than the stop's item minimum) is measured on
                # and the observation is recorded rather than acted on
                # (ADR-126/-129).
                $floorLimited += [ordered]@{ surface = $surface; category = $category; delta_pp = $delta
                    before_pass = $passedBefore; n = $n
                    items_lost = [int][Math]::Round(-$delta * $n / 100.0) }
            }
        }
        if ($stopped) {
            # Partial evidence: complete=false so decide.ps1 can never read it as a pass,
            # and its category row carries the delta that decide.ps1 rejects on.
            $other = if ($surface -eq 'gen') { 'cal' } else { 'gen' }
            $partial = [ordered]@{ verdict = 'Incomplete'; quality_verdict = 'Incomplete'; complete = $false; stopped_early = $true
                stop_category = $stopped.category; stop_delta_pp = $stopped.delta_pp; items_per_family = $Items
                categories = @(@{ category = $stopped.category; n = $n; delta_pp = $stopped.delta_pp }) }
            $skipped = [ordered]@{ verdict = 'Incomplete'; quality_verdict = 'Incomplete'; complete = $false; stopped_early = $true; categories = @() }
            $partial | ConvertTo-Json -Depth 5 -Compress | Set-Content (Join-Path $dir "$surface-sweep.json") -Encoding ascii
            if (-not (Test-Path (Join-Path $dir "$other-sweep.json")) -or $surface -eq 'gen') {
                $skipped | ConvertTo-Json -Depth 5 -Compress | Set-Content (Join-Path $dir "$other-sweep.json") -Encoding ascii
            }
            Write-Measurement ([ordered]@{ kind = 'fresh_confirmation_stopped'; candidate = $Name; surface = $surface; deterministic = (-not $AllowConcurrent)
                items_per_family = $Items; seeds = $seeds; resumed_categories = $surfaceResumed; stop = $stopped; floor_limited = $floorLimited; host = 'windows'; ts = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds() })
            $summary += "$surface : stopped early at $($stopped.category) $($stopped.delta_pp)pp"
            break
        }
        # One sweep may only pool arms that measured the same item generator.
        # A resumed pair from an older generator would otherwise mix item sets
        # silently; the screen already treats a mismatched baseline this way
        # (ADR-135), and evidence is held to the same rule.
        $distinctGenerators = @($surfaceGenerators | Sort-Object -Unique)
        if ($distinctGenerators.Count -gt 1) {
            throw "$surface surface mixes item generators ($($distinctGenerators -join ', ')); rerun this wave with -Fresh"
        }
        foreach ($armName in 'before', 'after') {
            @{ outcomes = $merged[$armName] } | ConvertTo-Json -Depth 5 -Compress | Set-Content (Join-Path $dir "$surface-$armName-merged.json") -Encoding ascii
        }
        $beforeMs = ($timing.before | Sort-Object)[[int]($timing.before.Count / 2)]
        $afterMs = ($timing.after | Sort-Object)[[int]($timing.after.Count / 2)]
        $ratio = $beforeMs / $afterMs
        $sweepOut = Join-Path $dir "$surface-sweep.json"
        $text = Invoke-Anvil @('stats', 'sweep', '--before', (Join-Path $dir "$surface-before-merged.json"),
            '--after', (Join-Path $dir "$surface-after-merged.json"), '--speed-ratio', "$ratio", '--out', $sweepOut)
        $sweep = Get-Content $sweepOut -Raw | ConvertFrom-Json
        # Only this surface's rows: the list is accumulated across both
        # surfaces, and the generated rows must not appear in the calibrated
        # sweep (a claim that surface never measured).
        $surfaceLimited = @($floorLimited | Where-Object { $_.surface -eq $surface })
        if ($surfaceLimited.Count) {
            # Keep the recorded breaches visible to decide.ps1 even when they
            # were not decisive enough to stop the run (ADR-126).
            $sweep | Add-Member -NotePropertyName floor_limited -NotePropertyValue @($surfaceLimited) -Force
            $sweep | ConvertTo-Json -Depth 5 -Compress | Set-Content $sweepOut -Encoding ascii
        }
        $line = [ordered]@{
            kind = 'fresh_confirmation'; candidate = $Name
            surface = $(if ($surface -eq 'gen') { 'generated' } else { 'calibrated' })
            deterministic = (-not $AllowConcurrent)
            items_per_family = $Items
            seed_source = 'OS entropy (--random-seed on the first arm of each category)'; seeds = $seeds
            generator = $(if ($surface -eq 'gen') { $distinctGenerators | Select-Object -First 1 } else { '' })
            resumed_categories = $surfaceResumed
            before_ms = $beforeMs; after_ms = $afterMs; speed_ratio = $ratio; sweep = $sweep
            floor_limited = $floorLimited
            transport = $(if ($AllowConcurrent) { 'rust-http concurrent slots=4 ctx=1024/slot t=8 temp=0 max_tokens=160' } else { 'rust-http deterministic slots=4 ctx=1024/slot t=8 temp=0 max_tokens=160' })
            host = 'windows'; cpu = 'Intel i5-14400F'; ts = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
        }
        Write-Measurement $line
        $summary += "$surface : $(($text | Select-Object -Last 1))"
    }
} finally {
    Stop-Llama $cand
    Stop-Llama $inc
}
$summary
