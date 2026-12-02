# Current state (2026-12-01)

Read this first when resuming. It is a snapshot; the append-only logs and ADRs remain authoritative.

## Models

| role | file | notes |
|---|---|---|
| Live incumbent | `adopt-current.gguf` | SmolLM2-135M-Instruct Q8_0 with three edits; untouched by this chain (last write 2026-11-28). |
| Declared edge | `base-smollm2-135m-instruct-q8_0.gguf` | Baseline (SCI-021). Reverted 2026-12-01: neither chain edge replicates on fresh items (ADR-185). |
| Unvalidated | `wave57-l0-n474-485-x0p5.gguf` (SCI-058) | +33 on v4-split (p=0.00061) but -9 on v5-fresh (p=0.32) and **-58 on v5-cal (p=0.000000)**. Kept in the store, not an edge. |
| Unvalidated | `wave48-l0-r80-95-zero.gguf` (SCI-057) | +31 on v4-split (p=0.0022) but +5/+6 on the fresh surfaces (p=0.64/0.33). Neutral, not an edge. |
| Chain root | `base-smollm2-135m-instruct-q8_0.gguf` | Downloaded Q8_0 baseline, SCI-021. |

The edge and the live incumbent are deliberately different: the chain is rooted at the downloaded
baseline, while `adopt-current.gguf` remains the published model. `edge_chain child` never changes the
edge; only a passed full gate followed by `edge_chain set` does.

## Targeting (ADR-178)

Edit `row`/`col` indices are flat-chunk coordinates. For `blk.0.ffn_down.weight`
(dims 1536x576) eight row edits are three neurons, so the edge's "rows 80-95" is
neurons 30-35. `shotgun neurons` converts neuron ranges to exact row specs and
rejects non-aligned ones; legacy specs keep their original meaning by design.
"Column" edits are a stride-576 scatter, not input features — earlier column
conclusions are withdrawn as evidence about input features.

## Chain history (all from the baseline unless stated)

| candidate | result |
|---|---|
| `l0 r48-63 zero` | Reject, p=0.000000; bugfix-long −29.5pp, recall −10.8, public-code −9.5 |
| `l0 r80-95 zero` | **Adopt** as QUALITY_EDGE_POOLED: 656→687 (+31), pooled p=0.002152, no significant family regression |
| `l0 r72-87 zero` | stopped at bugfix-long −5.714pp |
| `l1 r72-87 scale 0.5` | stopped at recall −6.154pp |
| `l0 r80-95 scale 0.25` | stopped at bugfix-long −6.667pp |
| `l0 r80-95 scale 0.5` | Adopt: 656→684 (+28), pooled p=0.006093; only context significant (+16.19pp). Kept as an alternative branch, not the edge |
| `l0 r80-95 scale 0.75` | stopped at recall −8.462pp after all 1,244 items |
| `l0 neurons 474-485 ×0.5` (on SCI-057) | **Adopt** as QUALITY_EDGE_POOLED, SCI-058: 688→721 (+33), pooled p=0.000610; context +8.571, public-code +7.619, comprehension +5.926; max loss code-long −2.857 (ns). v4-b half: 331→350 (+19), p=0.004324 |

The per-family rule was too strict for a distributed gain; ADR-171 now accepts a significant pooled
gain with a regression guard, and ADR-172 adopts rows 80-95. The fresh calibrated context confirmation
was 8/30→10/30 (p=0.625), so the context gain is not individually replicated; the edge rests on the
whole-surface pooled result.

## Narrowing the edge (previous evidence invalidated)

The inverse-undo children (restore 80-87 / 88-95, then 4-row quarters) scored *identically* to the
edge on every screen. That was not the block acting as a unit — it was arithmetic: the edge has those
rows at zero, so scale 2.0 leaves 0 × 2 = 0. Both children came out byte-identical to the parent
(SHA256 of `wave48-l0-r80-95-zero`, `sem-undo80` and `sem-half80` all 1443FF2246F6F0F1).

So the narrowing question is open. Answering it needs a baseline parent (rows at their real values),
because only the declared edge may be edited (G-009) and scaling a zero cannot restore it.
`scripts/gate-sweep.ps1` now refuses a build that is byte-identical to its parent.

## Around the edge (all rejected)

| candidate | stop |
|---|---|
| rows 96-111 zero | bugfix-long −22.857pp |
| rows 64-79 zero | bugfix-long −15.238pp |
| blk.1 rows 80-95 zero | bugfix-long −6.667pp |
| columns 0-15 zero | bugfix-long −33.333pp |
| rows 96-111 scale 0.5 | bugfix-long −16.190pp |
| rows 64-79 scale 0.5 | bugfix-long −12.381pp |

Both adjacent bands, the same rows on the next layer, and the column axis all fail. The rows-80-95
block is a narrow, layer-0-row-specific island. Hand-picked neighbours are exhausted.

## Targeted waves (2026-12-01, from the edge)

| wave | candidates | result |
|---|---|---|
| 0.5 dose, every 16-row band of ffn_down | 95 | running; 24 done, all rejected (bugfix-long binds 12/18 early bands) |
| low-energy 3-neuron groups, zero (K=5) | 120-122, 261-263, 435-437, 501-503, 573-575 | 0 survivors; four at bugfix-long, 573-575 ran 1244 and failed recall -7.69 (comprehension +8.15, context +6.67) |
| attn_output 6 low-energy neurons, zero and 1.5x (K=2) | rows 296,59,474,25,571,346 | both stopped at bugfix-long |
| ffn_down 435-437 at 1.5x | one | Tradeoff: 688->688, pooled p=1.0, comprehension +5.19 vs context -4.76 |
| amplification 1.5x/2.0x on 3 low-energy groups | running | - |
| amplification 1.25x on the same 3 groups | 3 | 435-437 +9 (p=0.33); 501-503 and 573-575 rejected |
| exact doses 4.0x / 0.5x | 3 | all rejected (bugfix-long or recall) |
| high-energy amplification 1.25x | 4 | all rejected at bugfix-long |
| attn_output 0.5x low/mid/high 6 neurons | 3 | all rejected |
| **0.5 band sweep, 40 of 95 bands** | 40 | **2 positive adjacent bands: rows 1264-1279 (+12), 1280-1295 (+17)** |
| combination of those two bands (neurons 474-485 at 0.5) | 1 | **Adopt: 688->721 (+33), p=0.000610; v4-b 331->350 p=0.004324** |

Removal edits (zero) break bugfix-long almost everywhere; amplification does not trip
that floor but has so far only redistributed family results. The edge remains the
only adopted edit.

## Generalisation test (2026-12-01, fresh surfaces)

`gen-exam` (ADR-184) produced two independent surfaces: `exam/v5-fresh` (seed
20261201) and `exam/v5-cal` (calibrated, seed 20261202), 660 items each.

| surface | SCI-057 vs baseline | SCI-058 vs baseline |
|---|---|---|
| v4-split | +31, p=0.002152 | +33, p=0.000610 |
| v5-fresh | +5, p=0.639973 | -9, p=0.321084 |
| v5-cal | +6, p=0.326940 | **-58, p=0.000000** |

Neither edge replicates; the second is harmful on the calibrated surface. The
chain is reverted to the baseline (ADR-185). `v5-cal` saturates several families
for the baseline (code-long 59/60, coding 60/60, public-code 60/60), so it detects
harm more strongly than gain.

## Fresh-surface verdicts (2026-12-01, baseline parent)

Every class the editor supports has now been tested on `exam/v5-fresh`:

| class | candidate | v5-fresh |
|---|---|---|
| `ffn_down` 0.5 band | 6 sampled 16-row bands | 6/6 early reject |
| `ffn_down` 0.5 3-neuron | 84-86 | -22, p=0.000941 |
| `ffn_down` 0.5 3-neuron | 150-155, 222-224 | -5 / -6 |
| `ffn_gate` 0.5 | units 0-15 | -15, p=0.0275 |
| `ffn_up` 0.5 | units 0-15 | -6 (v4) |
| `attn_output` | all doses and sizes | destructive |
| `attn_q` 0.5 | rows 0-15 | -14, p=0.0488 |
| `attn_k` 0.5 | rows 0-15 | -12, p=0.1433 |
| `attn_v` 0.5 | rows 0-15 | -28, p=0.000175 |
| mean-collapse | ffn_down rows 0-15 | +7 but bugfix-long -16.7 (Holm p=0.021) -> Reject |
| 3-neuron scan (8 groups) | rows 64-71, 288-295, 512-519, 704-711, 896-903, 1088-1095, 1280-1287, 1472-1479 | 8/8 early reject |
| amplification 2.0 | ffn_down neurons 30-35 | **-60, p=0.000000**, public-code -46.7 |
| third surface v5-c (6 candidates) | 4 x 3-neuron 0.5 + 2 mean | 6/6 reject; mean rows 224-231 22->0 |
| zero neurons 30-35 (SCI-057) | across three fresh surfaces | +5, +6, +1 - consistent sign, never significant |

Instrument resolution: the v5-c self-run is 364->363, so one to two items are
irreducible even in deterministic mode; deltas of three to seven items are at the
noise floor, and the per-family floor of -5pp equals three items on 60.

Higher resolution (`exam/v6-big`, seed 20261204, 150 per family, 1650 items) makes
the effects decisive: six mixed candidates rejected with -9 to -50 items, and
SCI-057 (the only consistent positive on 660-item surfaces) is Reject -29,
p=0.039, code-long -36pp. Its apparent neutrality was insufficient power.

Two further forms at the same resolution: a 16-index multi-row attenuation is
**-155** (p=0.000000, code-long -68.7) and a true input-coordinate (column) edit of
`attn_v` columns 0-15 is **-199** (p=0.000000, code-long -70.7, public-code -24.7).
Column edits are the most destructive form measured, which matches the mechanism:
one input coordinate feeds every output row. The remaining variants at the same
resolution: a 3-neuron group amplified 2.0x is **-194** (p=0.000000, code-long
-82.7); true columns on square attention matrices are **-33** (attn_q cols 0-15)
and **-25** (attn_k cols 0-15, the only column test with a gaining family,
public-code +5.3). ADR-188 added `col-gguf` (a true `dims[0]`-stride input
coordinate, exact on every matrix); the first FFN column edit (input coords 0-15
of `ffn_down` at 0.5) is **-105**, p=0.000000, public-code -34.7. FFN column bands
are negative across the tensor: 512-527 -10, 1024-1039 -71, 1408-1423 -8, and the
amplified column 0-15 at 2.0 is -45. Every axis and form the editor can express is measured and negative at 1,650
items, including `attn_output` columns (-11 at 0.5 and -11 at 2.0) which completes
all seven matrices for the input axis. Further bands from the same families:
rows 160-175 -15, 672-687 -10, 1216-1231 -11; columns 128-143 -10, 1152-1167 -11,
and 768-783 -2 (the closest to neutral measured, p=0.92); a 0.25 dose on rows
160-175 (two chained exact 0.5 edits) is -85, p=0.000000. Completed: column bands 256-271 (-8 items), 384-399 (-18), 640-655 (-8) - all
rejected. Completed: columns 16-31 (-64pp code-long), 64-79 (-32.7pp), 96-111 (-6.7pp).
Completed: columns 32-47 (-6.7pp), 48-63 (-8pp), 112-127 (-62.7pp).
Completed: columns 144-159 (-8.7pp), 176-191 (-15.3pp), 208-223 (-9.3pp).
Completed: columns 240-255 (-5.3pp), 272-287 (-8pp), 304-319 (-9.3pp).
Running: columns 336-351, 368-383, 400-415 (`runs/wave107-col`).

Q/K/V are now editable (previously unsupported). No edit improves the fresh
surface; the baseline is the best known model. Instrument note: the baseline
self-run on v5-fresh is 346->348 (same model twice), so about two items of that
surface are run-to-run noise; v5-cal is exact. Deltas below about five items on
v5-fresh are not interpretable until gates run in deterministic mode.

## Activation and residual-write targeting (ADR-190)

Measured on the prompts themselves, not on weight norms:

| ranking | SmolLM2-135M |
|---|---|
| gate activation | unit **196** dominates: 924 vs 163 for the next |
| ffn_down residual write | neuron **247** writes 2641, then 507 (1256), 446 (887) |
| dead tail | neurons 343, 103, 129, 85, 183 (2-5) |
| old chain edge | neurons 30-35 rank 374/513/250/252/120/268 (mid-low) |

Targeted gates at these extremes are all negative: top triple zero -10pp
(comprehension), top triple 0.5 -6.7pp, second triple -23.3pp, dead triple -6.7pp.
The activation ranking still improves targeting: it separated catastrophic regions
from merely negative ones on Qwen (blind group 0/60 vs ranked groups -5pp).

**wave123 (dose-0 control): pipeline floor is exactly zero.** The same adapter
merged at scale 0.0 (weights equal the fp32 hub base) and requantized q8_0
scores 0.0 delta on every family of v5-fresh (pooled p=1.0), so the merge +
`convert_hf_to_gguf` + q8_0 path is outcome-identical to the downloaded
baseline. The wave120-122 verdicts are therefore attributable to the adapter,
not to conversion noise. Labeled a control per G-014, not edit evidence.

## Looped transformers (wave124, probes only)

The looped-transformer idea (weight-tied blocks re-applied for extra effective
depth per token) was probed offline in torch and is negative for this model:

- **Weight space**: adjacent-block and block-k-vs-block-0 cosine similarity is
  ~0.000 across all seven tensors of all 30 blocks - the pretrained model sits
  nowhere near a tied/looped solution.
- **Function**: applying the last decoder layer twice per pass on the first 30
  `bugfix-long` items of v5-fresh (torch-vs-torch, same template, greedy, same
  grader) is **0/30 vs 12/30 base**; output degenerates to fragments. Wall-time
  ratio ~2.5x confirms the pass ran.

## LoRA trained UNDER the loop (wave125, gates) — direction closed

Training under the loop was tried and rejected at both doses:

- **wave125, dose 1.0**: LoRA r16 α32 (all 7 matrices) trained with the last
  decoder layer applied twice per pass (use_cache=False — with the cache on,
  pass 2 reads pass 1's KV and crashes at 2x sequence length), on the full
  856-pair replay set (wave121 recipe, LR 5e-5, 2 epochs, final loss 0.149).
  Materialized exactly as a 31-block GGUF (block 30 = copy of trained block
  29), so llama-server performs the trained recurrence; converted q8_0.
  Gate on v5-fresh: bugfix-long 15→60, comprehension 7→60, context 29→60,
  recall 38→59 — but coding 60→0, code-long 59→0, public-code 56→0,
  code-repo 0, bugfix-repo 0. Pooled p=0.228, **Reject**: the wave119
  memorize-and-hijack pathology with the loop's extra capacity. Also
  required ADR-191: the JSON parser now decodes `\uXXXX` escapes (six probes
  failed on non-ASCII output before the fix).
- **wave125b, dose 0.5**: the same loop-trained adapter merged at 0.5 and
  materialized the same way collapses entirely — nine of eleven families at
  0/60, pooled p=0.0, far worse than dose 1.0. Mechanism: training calibrates
  the head to the adapter's full delta in *both* passes of the doubled block;
  halving the merge leaves the last block's output out of distribution.
  **Unlike the plain LoRA, training under the loop removes the dose knob** —
  there is no usable point between 0 and 1.

The looped-transformer direction is closed for this model at every tested
configuration (no-training loop: collapse; trained-under-loop 1.0: hijack;
0.5: collapse). A different training recipe (lower LR under the loop, fewer
epochs, loop-aware regularization) is the only untried variant and would be a
deliberate new decision.

## LoRA trained UNDER the loop (wave125, gates) — direction closed

The training-under-the-loop path was tried and rejected at both doses:

- **wave125, dose 1.0**: LoRA r16 α32 (all 7 matrices) trained with the last
  decoder layer applied twice per pass, on the full 856-pair replay set
  (wave121 recipe, LR 5e-5, 2 epochs, final loss 0.149). Materialized exactly
  as a 31-block GGUF (block 30 = copy of trained block 29), so llama-server
  performs the trained recurrence. Gate on v5-fresh: bugfix-long 15→60,
  comprehension 7→60, context 29→60, recall 38→59 — but coding 60→0,
  code-long 59→0, public-code 56→0, code-repo 0, bugfix-repo 0. Pooled
  p=0.228, **Reject**: the wave119 memorize-and-hijack pathology with the
  loop's extra capacity.
- **wave125b, dose 0.5**: the same adapter merged at 0.5 and materialized the
  same way collapses completely — nine of eleven families at 0/60, pooled
  p=0.0. Mechanism: training calibrates the head to the adapter's full delta
  in *both* passes, so halving the merge leaves the last block out of
  distribution. **Training under the loop removes the dose knob** that made
  the plain LoRA's 0.5 the best point.

Also required ADR-191: the JSON parser now decodes `\uXXXX` escapes (the
loop-trained model emits non-ASCII; six probes failed on the old parser).

The looped-transformer direction is closed for this model unless a new
training recipe is deliberately chosen (lower LR under the loop, fewer
epochs, or loop-aware regularization).

## Coding LoRA dose curve (waves 119-121) and the coding-gap map (wave118)

**wave119 (LoRA r16, 174 coding pairs, alpha/r=2.0, dose 1.0): Reject.** bugfix
42->60, bugfix-long 15->60 on disjoint prompts, but coding 149->0, code-long
59->0, public-code 56->0 - the dose memorizes and hijacks.

**wave120 (same LoRA at adapter scale 0.5): Reject.** On v5-fresh: bugfix-repo
and code-repo +45.0 each (p=1.5e-5), bugfix +28.3, bugfix-long +18.3, but recall
38->22 (-26.7pp, p=0.0124) - a significant category regression disqualifies
(G-010). The coding-only set still leaks at half strength.

**wave121 (retrained on the full 856-pair replay set, dose 0.5): Adopt on
v5-fresh, NOT confirmed on v5-cal.** `lora-replay-h0p5-q8_0.gguf`: pooled
p=0.000000 on v5-fresh with bugfix-repo +40.0 (p=8e-6), code-repo +41.7
(p=1e-6), bugfix +15.0, and no significant family regression (recall -21.7,
p=0.117). The G-020 confirmation on `exam/v5-cal` returned **Tradeoff**: the
four bugfix/code families gain +21.667pp each (p=0.010742, same direction), but
diffuse non-significant losses (context -20.0, coding -13.3, public-code -13.3)
cancel the pooled effect (p=0.658701). Unlike SCI-058 it does no measurable harm
on the second surface, but a confirmed gain is required, so **no `edge_chain
set`; the chain stays at the baseline** (measurement log entry `wave 121,
v5cal-confirmation`).

**wave126 (replay-0.5 on v6-big, 1650 items): Reject, but the structure is
resolved.** At 150 items/family with the cached wave93 baseline: net +147 items
(+9.0pp) but recall 78->52 (-26 items, p=0.0013) is the *single* significant
regression - the v5-cal diffuse losses were noise (code-long -1.3, coding 0.0,
context +1.3, public-code +4.7, all ns), while the four bugfix/code gains are
decisive: bugfix-repo 31->92 and code-repo 31->92 (+40.7pp each, p=1e-8),
bugfix 115->138 (+15.3, p=1.4e-5), bugfix-long 45->67 (+14.7, p=0.032). The
whole edge question reduces to one family. Manual recall probes show genuine
position-binding failures (the model answers the FIRST remembered word), and
the replay set already carries 145 correct recall pairs, so the damage is
capacity interference through the attention projections. **wave127 (running):
an mlp-only LoRA** (gate/up/down only, attention untouched) on the same
856-pair set at the same 0.5 dose - if the four-family gain survives with
recall intact, that is the edge candidate.

**wave122 (replay adapter at dose 0.25): Reject.** On v5-fresh with the cached
baseline: bugfix-repo and code-repo +28.3 each (p=0.000168), bugfix +8.3, but
public-code 56->42 (-23.333pp, p=0.0118) is a significant regression and the
pooled effect is exactly null (p=1.0). The dose curve is now 1.0 catastrophic,
0.5 unconfirmed, 0.25 reject - non-monotone: the four bugfix/code families gain
at every dose while different bystander families pay. The LoRA direction is
real but no tested dose yields a confirmable net gain; the baseline remains the
declared edge. Off-grid doses (e.g. 0.375) risk dose-fishing against a
non-monotone curve; closing the LoRA direction and writing it up is the
defensible next step.

## Coding-gap map (wave118, 150 items/family on v6-code)

| family | SmolLM2-135M | Qwen2.5-0.5B | gap |
|---|---|---|---|
| coding | 149/150 | 147/150 | tie (saturated) |
| code-long | 139/150 | 150/150 | -11 |
| code-repo | **31/150** | 10/150 | **+21 recipient** |
| bugfix | 115/150 | 150/150 | -35 |
| bugfix-long | 45/150 | **128/150** | **-83** |
| bugfix-repo | **31/150** | 11/150 | **+20 recipient** |
| **total** | 510/900 (56.7%) | 596/900 (66.2%) | -86 |

The donor's coding edge is concentrated in plain and long bugfixing; the
recipient wins both repo-grounded families. Distillation target: bugfix/
bugfix-long (174 clean pairs exist).

## What the targeting work established

- **Coordinates** (ADR-178): row/col indices are flat-chunk coordinates. The edge is
  `ffn_down` output neurons 30-35 (6 of 576), and `shotgun neurons` converts neuron
  ranges to row specs. `docs/TARGETING.md` holds the mapping.
- **Granularity**: a spec may change at most 16 indices total (`MAX_EDITS`), so the
  edge already uses the largest expressible lesion (6 neurons for `ffn_down`).
- **Energy** (ADR-179): per-neuron norm spans 8.1x and the edge sits in the 3rd-lowest
  3-neuron group of 192, but low energy alone did not make a group removable (0 of 5).
- **Direction**: removal of any group except the edge breaks bugfix-long; amplifying
  high-energy directions or attention output is destructive; only low-energy directions
  tolerate re-weighting.
- **Exactness**: on Q8_0 only power-of-two scales are exact (2.0 and 4.0 give
  max_abs_error 0.000000, while 1.25/1.75/2.5 add ~2-4e-4 noise). Dose grids now use
  {0, 0.5, 2.0, 4.0}.
- **Best unadopted candidate**: `ffn_down` neurons 501-503 at 2.0x — 688->707 (+19),
  pooled p=0.0586, context +12.38pp at Holm p=0.026, reproduced bit-identically, but
  below the wave threshold and with no second exam surface to replicate on.

## Next

**The chain is the baseline (SCI-021) and the selection surface has changed.**
ADR-185 showed that neither chain edge replicates on fresh items; ADR-186 showed
that every v4-positive candidate fails there too (150-155: -5/-3; 30-35: -7/+7;
84-86: -22, p=0.000941; 222-224: -6). Selection is therefore on `exam/v5-fresh`
with confirmation on `exam/v5-cal`; v4-split is a smoke check only (G-020).

Completed: the first fresh-first wave (`runs/wave83-freshscan`, six 0.5 bands) was
rejected 6/6, and `ffn_gate` units 0-15 from the baseline is Reject on v5-fresh
(346->331, -15, p=0.0275). No edit tested on the fresh surface has been positive.
That is now the strongest single fact about this model: on `v5-fresh`, none of the
lesion classes that looked good on v4 (16-row 0.5 bands, 3-neuron 0.5 groups,
`ffn_gate` attenuation, neuron removal) improves it, and most harm it. The next
search should either use a different edit class (e.g. attn_q/k/v, or sub-0.5
scales via chained exact edits) or accept the baseline as the endpoint of this
chain and write the negative result up.

A survivor must be positive on v5-fresh and then confirmed on v5-cal before
`edge_chain set`. If every band is negative, the next step is a finer scan on
v5-fresh alone (3-neuron groups) rather than any v4-derived prior.

The first candidate to survive v5-fresh since ADR-185 is the wave121 replay
LoRA at dose 0.5; its v5-cal confirmation is a Tradeoff and the 0.25 dose is
Rejected (see the dose-curve section), so the LoRA direction currently has no
confirmable net gain at any tested dose.

## Composite kill-screen (wave128, 2026-12-02)

The three stacked-lesion composites from the ADR-190 targeting were screened on
v6-big with the cached wave93 baseline, jobs=1, stop-on-floor -5. All three
rejected by the screen (~4-7 min each, not ~20 min):

- c1 (ffn_down L0 rows 474-485 zero): stopped at `context` 58->41 (-11.33pp,
  1200 items) despite bugfix-repo and code-repo +12pp each.
- c2 (474-485 + 1264-1279 zero): stopped at `code-long` 145->110 (-23.33pp,
  600 items). Stacking made it worse than c1 alone: non-additive harm.
- c3 (474-485 + 501-506 zero + 1264-1279@0.5): stopped at `code-long`
  145->134 (-7.33pp, 600 items), bugfix-repo +10pp.

Result (ADR-194): composite lesion stacking is closed. The structural
tradeoff - repo-families gain, code-long/context pay - held across LoRA doses
(waves 119-122), replay waves, and lesion stacks, so the next edge must come
from a different mechanism, not larger doses of this one. The screen protocol
(cached baseline + stop-on-floor -5 + per-family regression check) is the
standard first gate; full 1650-item gates run only for screen survivors.

## Attention class screens (wave129, 2026-12-02)

`probes/attention_rank.py` ranks heads by the ADR-190 layer-0 protocol
(validated: FFN unit 196 still rank 1 on the same prompts). Head 3 leads.
Three single 16-index bands from head 3 on v6-big (cached baseline,
jobs=1, stop-on-floor -5), all rejected:

- q rows 192-207 @0.5: killed at bugfix-long 45->34 (-7.3pp, 150 items)
- v cols 64-79 @0.5: killed at bugfix 115->106 (-6pp, 450 items)
- o cols 192-207 @0.5: killed at bugfix-repo 31->15 (-10.7pp, 300 items)
  but bugfix-long flipped POSITIVE 45->58 (+8.7pp) - the first edit to do so

The o-path dose response is non-monotonic (0.25: bugfix-long -16pp;
0.5: +8.7pp; 0.7: all-negative). A resonance this narrow is not adoptable
(ADR-196): the 0.5 point still rejects pooled. If a future mechanism needs
to buy bugfix-long, an o-path resonance at ~0.5 is the lever, paired with
something that pays the repo cost elsewhere. The screen protocol is the
standard first gate for any new edit class.

## Per-neuron dose scan (waves 132-133, 2026-12-02)

The per-neuron protocol (one neuron, one edit, fine dose grid, tiny 40-item
bugfix-long gate, ~30-50s/point) scanned 57 points: the global core
(196/1007/585/1194/173) and the bugfix-long-specific circuit
(59/742/497/1073/756, from `probes/category_rank.py`). Every point <= 0pp;
dose 1.0 always exactly 0.0. The model is single-neuron robust at layer 0:
removing one unit is absorbed (ADR-197). The category profile cleanly
separates the always-on core from category-specific circuits, and repo/
context/recall families have no dedicated layer-0 neurons - they ride the
core, which is why every edit so far traded repo families against
code-long/context. Untested remaining space: layers > 0, directional
amplification (scale > 1), attention bands outside head 3.

## Exact per-layer profiles and the deep scan (wave134, 2026-12-02)

`probes/forward_rank.py` is a full numpy forward pass, argmax-parity 5/5
with the vulkan server (tie allowance <0.05 logits). Instrument bugs fixed
on the way: rope.freq_base is 100000; the LM head is tied to token_embd;
the server chat template prepends the SmolLM system prompt. Exact profiles
for layers 0-5: bugfix-long-specific circuits exist at every layer
(L1 329/408/100/1384, L3 322/117/564, L4 1500/23/1343,
L5 18/217/603/1236; code-long L5 669@3.6x, L4 504/1491), repo/context/
recall stay core-only. 140-run per-neuron dose scan of those circuits:
max +5pp (2 items, noise). Single-neuron FFN attenuation is closed at
layers 0-5 (ADR-197 extended); the scan grid default is now the 5-point
0/0.25/0.5/0.75/1. Remaining untested: directional amplification (scale>1),
attention bands per layer, layers 6-29.

## Verified infrastructure

- Vulkan default (`ANVIL_BACKEND=auto`); CPU ports 8270/8271, Vulkan 8290/8291; full gate 663 vs 663
  on the published incumbent (ADR-167).
- Baseline caches carry an explicit backend field; CPU caches are refused on Vulkan even if ports are
  overridden.
- Probe/grading overlap kept, outcome-identical (ADR-168).
- Shotgun policy/tool/fixtures in `docs/SCREENING.md`, `src/bin/shotgun.rs`, `scripts/shotgun.ps1`
  (ADR-169). Canonical gate benchmark: `scripts/gate-benchmark.ps1`.
- Gate-first runner `scripts/gate-sweep.ps1` (ADR-174); `shotgun sweep`/`dose` write full-extent
  specs, and the script defaults to the whole tensor dimension (ADR-173).
- Suite: 96 unit + 207 integration + 2 ignored timing tests (as of the classifier change).
