# Shotgun screening

A shotgun screen is a **filter**, not evidence. It builds many single-delta siblings from the
declared edge and ranks them on one small fixed exam; only the selected candidate goes on to the
serial full gate. Concurrent or tiny runs can flip individual items (ADR-159), and screen results
must never be quoted as an adoption verdict (G-004, G-009).

## Rules

- Every sibling is a single 16-row band from the declared edge (G-006, 16-index cap). Do not screen
  edits on top of an unselected sibling.
- All candidates use the same exam files, the same seed surface, the same model file identity and the
  same backend (Vulkan unless forced otherwise). A screen compares candidates, not backends.
- Build screening siblings in a scratch directory, not the model store. The declared edge is never
  modified.
- Rank by pass rate first, then token speed. A band that only wins on a 40-item exam is a lead, not
  an edge.
- The winner is rebuilt with `edge_chain child` from the declared edge, then takes the fresh-surface
  confirmation and the complete 11-family gate. Screens are never cited in an ADR as evidence.

## Fixtures

- `exam/shotgun/` - four 10-item families (comprehension, reasoning, context, code-long), 40 items.
- `examples/shotgun/` - generated 16-row band specs for `blk.0.ffn_down` rows 0-175.

## One command

```powershell
powershell -File scripts\shotgun.ps1 -Wave wave48 -Start 0 -End 176 -Step 16 -Top 3
```

It plans the bands, builds them from the declared edge, runs the tracked four-family exam on the
Vulkan backend, writes `runs/<wave>/ranked.json` and `shotgun.json`, and deletes losing candidate
GGUFs unless `-KeepLosers` is set.

## Manual workflow

```powershell
# 1. Generate band specs (one tensor at a time).
target\release\shotgun.exe plan --tensor blk.0.ffn_down.weight --layer 0 `
  --matrix down_proj --start 0 --end 176 --step 16 --out examples\shotgun

# 2. Build each sibling from the declared edge into scratch.
foreach ($spec in Get-ChildItem examples\shotgun\*.json) {
  $name = $spec.BaseName
  target\release\anvil.exe edit --spec $spec.FullName --gguf $edge `
    --tensor blk.0.ffn_down.weight --out "runs\wave48\shotgun\$name.gguf"
}

# 3. Start one Vulkan server per candidate (four at a time is plenty) or reuse one port serially.

# 4. Probe every candidate on the same four files.
foreach ($c in 'comprehension','reasoning','context','code-long') {
  target\release\anvil.exe probe-exam --exam "exam\shotgun\$c.json" `
    --probe-http http://127.0.0.1:8300/v1/chat/completions --jobs 1 `
    --out "runs\wave48\reports\$name\$c.json"
}

# 5. Rank.
target\release\shotgun.exe rank --root runs\wave48\reports
```

## How many items?

40 items (10 per family) is the default. Once a model is loaded the inference cost is about a second, so
the server restart dominates; more items do not make the ranking much slower. The limit is resolution:
one item is 2.5 pp and ten items per family cannot separate close bands. Use 40 to rank, then spend the
confirmation budget on the top two or three candidates with 120+ fresh items or the full 1,244-item
gate. Do not inflate the shotgun itself to hundreds of items per candidate.

## After the screen

Rebuild the winner with `edge_chain child --parent <edge> --spec ...` so the chain records its
parent, then run `probe-exam` on a fresh OS-seeded surface and `gate --exams exam/v4-split` with
`--require-complete`-quality evidence. Adopt only through the normal quality-first gate; a screen
never changes the edge by itself.

## Coarse to fine

1. **Region**: 16-wide windows, step 8 (overlapping), on the discovery set. Keep the top 3.
2. **Localize**: 8-wide windows, step 4, inside each top region. Keep the top 2.
3. **Refine**: 4-wide, then 2-wide, then single rows. Each stage uses the same discovery set.
4. **Validate**: probe the top 2-3 of every stage on the disjoint `exam/shotgun-validate` set.
   Promote a narrowing only if it beats its parent there. A single item is 2.5 pp; stop when the
   validation gain is below that or no family/whole gain remains, and keep the broader band.

Narrow **before** adoption. Once a band is the edge, re-zeroing its rows is forbidden (G-006); the
only legal narrowing is inverse-undo (scale 2.0 on one half, ADR-158). The final candidate is rebuilt
with `edge_chain child` from the current edge and must pass the full 1,244-item gate.

## Discovery versus validation

- `exam/shotgun/`: items 0-9 of each of the four families. Used for ranking.
- `exam/shotgun-validate/`: items 10-19 of the same families, disjoint from discovery. Used only to
  confirm a top candidate before the full gate.

Do not tune on the validation set; if a candidate fails there, return to the discovery ranking rather
than trying candidates until one passes.

## Adjacent expansion is the default next search

After an edge is adopted, the first candidates to test are the two same-width bands immediately next
to it: `[start-width, start-1]` and `[end+1, end+width]`. These are new rows, so they are legal single
deltas (G-006) and they follow the productive region instead of jumping around the tensor.

```powershell
target\release\shotgun.exe adjacent --rows 80-95 --layer 0 --matrix down_proj --width 16 --out runs\wave48\adjacent
powershell -File scripts\shotgun.ps1 -AdjacentTo 80-95 -Layer 0 -Tensor blk.0.ffn_down.weight -Wave wave48-adj -Top 2
```

The two neighbours are screened on discovery and validation like any other candidate; the winner takes
the full gate. If both neighbours fail, the region is exhausted and the next search moves to a new
tensor or layer with the coarse-to-fine protocol.

## Gate-first runner (default)

`scripts/gate-sweep.ps1` builds each spec from the declared edge, runs the full 11-family gate
with the cached baseline and `--stop-on-floor -5`, records verdict/items/wall, keeps survivors and
deletes rejected models. A rejected candidate costs one exam file (about 20-30 s on Vulkan); only a
candidate that survives every file pays the full gate.

```powershell
powershell -File scripts\gate-sweep.ps1 -Specs runs\wave48\specs ^
  -Tensor blk.0.ffn_down.weight -Cache runs\wave48\vk48c-baseline.json -Wave wave49
```

Subset screens (shotgun, balanced) remain diagnostics; they are not a decision filter (ADR-174).

## Baseline caches bind the probe URL

`--reuse-before` validates `probe_identity`, which includes the *before* URL used
when the cache was saved. A cache written with `--before-http ...:8300/...` is
rejected by a runner that defaults to `...:8290/...`:

```
Why: baseline cache context does not match model, probe, grader, timeout or jobs.
```

Fix: pass `-BeforeHttp` to match the cache (or regenerate it against the default
port). The before arm is not contacted when reusing, so no server needs to be
listening on that URL.
