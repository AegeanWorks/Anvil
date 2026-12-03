# Apply anvil's adoption rules to a candidate after scripts/confirm.ps1:
#   1. both fresh surfaces complete, neither quality verdict Reject, at least
#      one Adopt
#   2. no family on any fresh surface falls 5pp or more
#   3. the screen advanced it (v4 floor and v4 gain held)
#   4. cross-surface agreement: a fresh generated family that rose 5pp or more
#      must not have a fixed-v4 family of the same name that stayed flat or fell
#   5. the confirmation must be deterministic (ADR-112/-118): concurrent arms
#      change batch composition and flip items, so they are a filter, not
#      evidence. -AllowConcurrent opts out for a debugging run.
# Logs one adoption_decision line and prints Adopt or Reject with reasons.
param(
    [Parameter(Mandatory = $true)][string]$Name,
    [string]$Wave = 'wave14',
    # The wave that screened the candidate. Re-confirming a candidate on a later
    # (for example fixed-generator) surface keeps its screen evidence where it
    # was recorded; naming that wave explicitly avoids both a silent search and
    # a spurious "no screen result" rejection.
    [string]$ScreenWave = '',
    [switch]$AllowConcurrent,
    # Point the rules at a different work tree, so scripts/tests/decide-rules.ps1
    # can exercise every branch on fixtures without touching the real record.
    [string]$RootOverride = ''
)
$ErrorActionPreference = 'Stop'
$Root = (Resolve-Path "$PSScriptRoot\..").Path
if ($RootOverride) { $Root = (Resolve-Path $RootOverride).Path }
$confirm = Join-Path $Root ("runs\{0}\confirm-{1}" -f $Wave, $Name)
$screenWave = if ($ScreenWave) { $ScreenWave } else { $Wave }
$resultsFile = Join-Path $Root ("runs\{0}\fast-results.jsonl" -f $screenWave)
$measurements = Join-Path $Root 'runs\measurements.jsonl'
$reasons = @()
$sweeps = @{}
# Latest high-n resolution per family, so a floor row in the decision states
# whether it was adjudicated and what it became. This is audit trail only: a
# resolution never turns a breach into an adoption (ADR-131/-141), it just
# stops the record from calling a resolved sampling artifact unexplained.
$resolutions = @{}
Get-Content $measurements -ErrorAction SilentlyContinue |
    Where-Object { $_ -match '"kind"\s*:\s*"family_resolution"' } |
    ForEach-Object {
        # A few legacy log lines pack more than one JSON object on one line, so
        # a line that does not parse is skipped rather than read as evidence.
        try { $line = $_ | ConvertFrom-Json } catch { return }
        if ($line.candidate -eq $Name -and $line.family) { $resolutions["$($line.family)"] = $line }
    }
foreach ($s in 'gen', 'cal') {
    $f = Join-Path $confirm "$s-sweep.json"
    if (-not (Test-Path $f)) { throw "missing $f; run scripts/confirm.ps1 -Name $Name -Wave $Wave first" }
    $sweeps[$s] = Get-Content $f -Raw | ConvertFrom-Json
    if (-not $sweeps[$s].complete) { $reasons += "$s sweep incomplete" }
    if ($sweeps[$s].quality_verdict -eq 'Reject') { $reasons += "$s quality Reject (p=$($sweeps[$s].pooled_p))" }
    foreach ($c in $sweeps[$s].categories) {
        if ($c.delta_pp -le -5.0) {
            $note = "$s $($c.category) $($c.delta_pp)pp"
            $resolution = $resolutions["$s/$($c.category)"]
            if ($resolution) {
                $significance = if ($null -eq $resolution.significant) { 'unknown' } elseif ($resolution.significant) { 'significant' } else { 'not significant' }
                $note += " (resolved at n=$($resolution.items): $($resolution.delta_pp)pp, mcnemar p=$($resolution.mcnemar_p), $significance)"
            }
            $reasons += $note
        }
    }
}
if (-not (@($sweeps.Values | Where-Object { $_.quality_verdict -eq 'Adopt' }).Count)) { $reasons += 'no fresh surface reached Adopt' }
# Resolution: below 60 items a -5pp family breach can be fewer than three items,
# so the same evidence is noise to confirm.ps1's stop rule and proof to rule 2.
# Evidence recorded at a smaller count cannot adopt; it can only reject, which
# is what decide.ps1 already does with it (ADR-131).
$armItems = @(Get-ChildItem $confirm -Filter '*.json' -File |
    Where-Object { $_.Name -match '^(gen|cal)-.+-before\.json$' } |
    ForEach-Object { $r = Get-Content $_.FullName -Raw | ConvertFrom-Json; [int]$r.checks_total } |
    Where-Object { $_ -gt 0 } | Select-Object -Unique)
if ($armItems.Count -and ($armItems | Measure-Object -Maximum).Maximum -lt 60) {
    $reasons += "confirmation measured $($armItems -join '/') items per family, below the 60 needed to resolve the -5pp floor (ADR-131); re-run confirm.ps1 at -Items 60 to make this evidence adoptable"
}
if (-not $AllowConcurrent) {
    # Arm reports are gen-<category>-before/after.json; the -merged.json files
    # are summaries and carry no probe mode of their own.
    $arms = @(Get-ChildItem $confirm -Filter '*.json' -File |
        Where-Object { $_.Name -match '^(gen|cal)-.+-before\.json$' -or $_.Name -match '^(gen|cal)-.+-after\.json$' })
    if (-not $arms.Count) { $reasons += 'no confirmation arm reports' }
    $concurrent = @($arms | Where-Object {
        $arm = Get-Content $_.FullName -Raw | ConvertFrom-Json
        -not $arm.deterministic
    } | ForEach-Object { $_.Name })
    if ($concurrent.Count) {
        $reasons += "confirmation is not deterministic: $($concurrent.Count) of $($arms.Count) arms (first: $($concurrent[0]))"
    }
    # A sweep is only evidence if every arm in it measured the same generated
    # items. confirm.ps1 refuses to write such a sweep (ADR-142), and decide
    # refuses to read one, so a hand-assembled or resumed directory cannot
    # pool two item generations into a verdict.
    $generators = @($arms | ForEach-Object {
        $arm = Get-Content $_.FullName -Raw | ConvertFrom-Json
        "$($arm.generator)"
    } | Where-Object { $_ } | Sort-Object -Unique)
    if ($generators.Count -gt 1) {
        $reasons += "confirmation arms mix item generators: $($generators -join ', ')"
    }
}
# Only a completed screen line is evidence about the model: fast_screen_error
# and fast_screen_infra_error lines describe the harness, and taking the last
# line of any kind would turn a harness failure into a rejection reason.
$screen = Get-Content $resultsFile -ErrorAction SilentlyContinue |
    ForEach-Object { $_ | ConvertFrom-Json } |
    Where-Object { $_.candidate -eq $Name -and $_.kind -eq 'fast_screen' } |
    Select-Object -Last 1
if (-not $screen) { $reasons += 'no screen result' }
elseif ($screen.decision -ne 'Advance') { $reasons += "screen: $($screen.reason)" }
else {
    foreach ($c in $sweeps.gen.categories) {
        if ($c.delta_pp -ge 5.0) {
            $fixed = $screen.v4_categories | Where-Object { $_.category -eq $c.category }
            if ($fixed -and $fixed.delta_pp -le 0) { $reasons += "cross-surface: generated $($c.category) +$($c.delta_pp)pp but v4 $($fixed.delta_pp)pp" }
        }
    }
}
$decision = if ($reasons.Count) { 'Reject' } else { 'Adopt' }
# Floor breaches inside a family without headroom are recorded for the audit
# trail; every floor breach still rejects through the loop above, because a
# fresh-surface loss that cannot be reproduced is not evidence of a gain either
# (ADR-126). A future rule change needs a second-seed replication, not a waiver.
$floorLimited = @()
foreach ($s in 'gen', 'cal') { $floorLimited += @($sweeps[$s].floor_limited | Where-Object { $_ }) }
$line = [ordered]@{ kind = 'adoption_decision'; candidate = $Name; decision = $decision; reasons = $reasons
    allow_concurrent = [bool]$AllowConcurrent; screen_wave = $screenWave
    generated = $sweeps.gen; calibrated = $sweeps.cal; floor_limited = $floorLimited
    host = 'windows'; ts = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds() }
Add-Content $measurements ($line | ConvertTo-Json -Depth 8 -Compress) -Encoding utf8
"$Name : $decision"
$reasons | ForEach-Object { "  - $_" }
