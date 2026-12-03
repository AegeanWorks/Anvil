# Targeting: what an edit actually touches

An edit spec names `axis` (`row`/`col`) and `indices`. Those are **flat-chunk**
coordinates, not matrix coordinates. Until 2026-12-01 the chain treated them as
matrix rows, so candidate names in the log ("rows 80-95") describe byte ranges,
not neurons. This note fixes the arithmetic.

## Measured tensor shapes (Q8_0 baseline)

| tensor | dims | contiguous (dims[0]) | neurons (dims[1]) |
|---|---|---|---|
| `blk.0.ffn_down.weight` | 1536 x 576 | 1536 | 576 |
| `blk.0.ffn_up.weight` | 576 x 1536 | 576 | 1536 |
| `blk.0.ffn_gate.weight` | 576 x 1536 | 576 | 1536 |
| `blk.0.attn_output.weight` | 576 x 576 | 576 | 576 |

GGUF stores dims[0] as the fastest-varying axis, so one output neuron is
`dims[0]` contiguous values. Anvil's `Tensor` is row-major with
`index = row * dims[1] + col`, so **one row edit moves `dims[1]` values**.

Consequence for `blk.0.ffn_down.weight` (1536 x 576): one row edit touches
576/1536 = 3/8 of a neuron, and **8 row edits are exactly 3 neurons**.

## What the adopted edge really is

`wave48-l0-r80-95-zero.gguf` zeroes flat values `[80*576, 96*576) = [46080, 55296)`.
Dividing by the 1536-value neuron length gives neurons **30-35** — six complete
`ffn_down` output neurons, not sixteen.

```
shotgun neurons --gguf wave48-l0-r80-95-zero.gguf \
  --tensor blk.0.ffn_down.weight --count 6 --from 30 --to 35 --value zero
=> indices [80..95]
```

The tool reproduces the edge spec exactly from neuron coordinates, which is the
proof of the mapping.

## Why the column candidates failed

A `col` edit steps by `dims[1]` (576) through the flat buffer. A real
`ffn_down` input coordinate steps by `dims[0]` (1536). So "columns 0-15" was
not an input feature: it was a stride-576 scatter through the matrix. The
catastrophic results (bugfix-long -33pp) describe that scatter, not the cost of
killing an input coordinate. No conclusion about input features has been
measured yet.

## How to target now

- **Neurons, not rows.** `shotgun neurons --gguf <model> --tensor <name> --count N
  --from A --to B` converts a neuron range to the exact row spec, and refuses
  ranges that do not land on row boundaries (the unit is
  `dims[1] / gcd(dims[0], dims[1])` neurons).
- **Legal granularities.** `ffn_down`: 3 neurons per 8 rows (count must be a
  multiple of 3). `ffn_up`/`ffn_gate`: 8 neurons per 3 rows (multiples of 8).
- **Dose ladders.** `shotgun dose --block N` walks 16 -> 8 -> 4 -> 1 rows, which
  for `ffn_down` is 6 -> 3 -> 1.5 -> 0.375 neurons. Below 8 rows a candidate is
  a partial neuron; treat those as a different experiment, not a finer lesion.
- **Sweeps** should be quoted in neuron counts in the wave title, e.g.
  "6-neuron groups of ffn_down" instead of "rows 0-15".

## Input-coordinate columns: now expressible (ADR-188)

A true input-coordinate column (stride `dims[0]`) is expressible since
ADR-188: `Axis::GgufCol`, written as the spec axis `"col-gguf"` (alias
`"input"`), touches flat indices `i + k*dims[0]` for `k` in `0..dims[1]` and
validates `i < dims[0]`. A real intermediate-unit lesion (one column of
`ffn_down` plus one row of `ffn_up`/`ffn_gate`) is expressible with it too,
as one spec carrying two edits (one per matrix). Plain `col` still steps by
`dims[1]`; it remains the stride-576 scatter above, not an input coordinate.

Expressible is not adoptable: the first true FFN column edit (input
coordinates 0-15 of `ffn_down` at 0.5) rejected on `exam/v6-big` at -105
(p=0.000000, public-code -34.667), and the column family is negative on every
matrix measured (ADR-188). Lesions beyond output-neuron groups are therefore
available but carry the column-family verdicts recorded here and in
docs/STATE.md.

## Energy ordering as a search prior

Measured on layer 0 of the baseline (Q8_0, dequantized per 32-value block):

| tensor | per-neuron L2 norm | spread |
|---|---|---|
| `blk.0.ffn_down.weight` | min 2.08, max 16.72 over 576 neurons | 8.1x |
| `blk.0.ffn_up.weight` | min 2.35, max 6.32 over 1536 units | 2.7x |
| `blk.0.ffn_gate.weight` | min 2.21, max 7.74 over 1536 units | 3.5x |

Ranking `ffn_down` output neurons in aligned 3-neuron groups (192 groups) by mean
norm puts the adopted lesion's second half, neurons 33-35, at **rank 3 of 192**
(mean norm 5.27 against a minimum of 4.91); neurons 30-32 are mid-pack at rank
67. So at least half of the winning lesion sits in one of the lowest-energy
groups of the tensor: the gain is not "any 6 neurons", it is closer to "low-energy
neurons are removable".

That turns targeting from a uniform grid into an ordered search:

1. Rank aligned groups by ascending mean row norm.
2. Gate the bottom K groups first, as a pre-registered wave (`runs/wave50/lowenergy`:
   neurons 435-437, 573-575, 501-503, 261-263, 120-122).
3. Ladder inside any winner: the other neurons of the group, then the adjacent
   group, then the dose (`--block 8` -> 3 neurons, `--block 4` -> 1.5).

Caveat: energy is a prior, not a verdict. Many groups share the low-norm range
(435-437 at 4.91, 573-575 at 5.25, 33-35 at 5.27), so the gate still decides, and
a wave that gates K groups must respect the 0.05/K threshold (ADR-176).

Unit-level salience for `ffn_up` x `ffn_gate` (the SwiGLU contribution
`||up_j|| * ||gate_j||`) has a 4.9x spread per unit but only 1.23x between
editable 8-unit groups, so it does not discriminate at the granularity an edit
can express. Row energy in `ffn_down` does, which is why the search uses that.

## The low-energy subspace repeats across depth

Ranking every layer's `ffn_down` in aligned 3-neuron groups (30 layers, 192 groups
each) shows the same groups at the bottom again and again:

| group | layers where it is among the three lowest |
|---|---|
| 432-434 | 13, 15, 16, 17, 18, 19, 21, 22 |
| 99-101 | 13, 14, 15, 16, 18, 21 |
| 258-260 | 18, 19, 22 |
| 468-470 | 13, 16, 17 |

That is not noise from one layer: those output directions are systematically
low-energy at depth, while layer 0's own bottom group is 435-437. Two
consequences for targeting:

1. A group that is redundant in one layer is likely redundant in many, so a
   cross-layer wave (same group, several layers) is a coherent candidate rather
   than a grid.
2. Depth-positioned redundancy suggests a shared subspace; edits may interact,
   so cross-layer tests must be single deltas from the edge and gated one at a
   time.

The first energy-targeted wave (layer 0, the five lowest groups, zero) tests
whether low energy predicts a *beneficial* removal; the amplification wave
(scale 1.5 and 2.0 on the same groups) tests the opposite direction. Both are
pre-registered before their gates run.

## attn_output: the one-neuron-per-row tensor

`attn_output` is 576x576, so dims[0] = dims[1] = 576 and **one row edit is
exactly one neuron** — no grouping constraint. That makes it the cleanest target
in the model: an arbitrary set of neurons can be written in one spec, at the same
lesion size as the adopted edge (6 of 576).

Per-layer row norms span 2.9x to 13.1x. Across the 30 layers, six rows recur as
the lowest-energy targets:

| row | layers where it is among the five lowest |
|---|---|
| 258 | 20 |
| 162 | 17 |
| 397 | 13 |
| 433 | 10 |
| 100 | 8 |
| 490 | 8 |

Layer 0's own six lowest are 296, 59, 474, 25, 571, 346 (norms 0.96-1.17 against
6.65 for the highest row). Those six are the first wave
(`runs/wave50/attn6`): zero at the same 6/576 lesion size as the adopted edge,
plus a 1.5x amplification of the same set to test direction as well as location.

## Where edits break: the binding family

The 0.5 dose sweep of `ffn_down` (6-neuron groups) records which family stops each
candidate. After 18 bands:

| binding family | bands |
|---|---|
| bugfix-long | 12 |
| bugfix-repo | 3 |
| code-long, recall, public-code | 1 each |

Two thirds of `ffn_down` candidates die on a single family, and 0 of 18 survived.
That is a property of the tensor, not of the dose: bugfix-long is the most
sensitive surface to any `ffn_down` output change, which is exactly why the one
surviving lesion (neurons 30-35) is remarkable and why "another group of six"
rarely works.

Practical consequence: `ffn_down` candidates are cheap to reject (one file) but
have a low hit rate; tensors that do not touch the FFN output — `attn_output`
above all — are the better place to spend the next gates.

## A second intervention: sharpening

Because a spec may carry several edits for the same matrix, an edit can both
remove and amplify. `runs/wave50/attn-sharpen` zeroes the six lowest-energy
`attn_output` rows and scales the three highest (260, 507, 481) by 1.5: one
coherent change to the attention output's direction profile rather than a single
lesion. Prepared, not yet gated, so it cannot confound the plain 6-neuron wave.

## Direction matters: removal versus amplification

The same group gives very different results depending on the sign of the change.

| group (3 neurons) | zero | x1.25 | x1.5 | x2.0 |
|---|---|---|---|---|
| 435-437 | bugfix-long -? (rejected early) | **+9** (p=0.33) | 0 (p=1.0) | 0 (p=1.0) |
| 501-503 | bugfix-long (rejected) | code-long (rejected, 420 items) | bugfix-long (rejected) | **+19** (p=0.0586) |
| 573-575 | recall -7.69 after 1244 | bugfix-long (rejected) | code-long (rejected, 420 items) | bugfix-long (rejected) |

Two regularities:

1. **Removal breaks bugfix-long almost everywhere.** Zeroing any 3-neuron group of
   `ffn_down` (and a 6-neuron `attn_output` group) stops at bugfix-long within 105
   items. The adopted edge is the exception, not the rule.
2. **Amplification does not break that floor.** Every amplification candidate that
   was not rejected for a different family ran all 1,244 items and produced a
   Tradeoff profile: context/comprehension up, recall/bugfix-repo down. The best
   measured points are group- and dose-specific (435-437 at 1.25, 501-503 at 2.0).

The failure families differ by intervention: removal fails bugfix-long; mild
amplification fails code-long or is neutral. That is why the search now carries
both a removal lane and an amplification lane instead of only ablations.

## Hard constraint: 16 indices per spec

`EditSpec::validate` rejects any spec whose total index count exceeds
`MAX_EDITS = 16`. That is the whole spec, across all edits, not per edit:

```
Why: 1520 indices exceed the 16-index cap. Fix: trim the spec.
```

Consequences:

- Every candidate is surgical by construction; the adopted edge (rows 80-95)
  uses all 16 indices.
- A global rescale of a projection (1520 rows) or a multi-layer edit cannot be
  expressed. Doing it would need a deliberate change to `MAX_EDITS`, not a
  cleverer spec.
- Legal candidate sizes are therefore 1-16 row indices: 1 row = 1 neuron for
  square tensors such as `attn_output`; 8 rows = 3 neurons for `ffn_down`;
  3 rows = 8 units for `ffn_up`/`ffn_gate`.

## Amplification near-miss: a one-dose spike

`ffn_down` neurons 501-503 at 2.0x produced 688->707 (+19, pooled p=0.058574,
context +12.381pp at Holm p=0.026). It is stable (a re-gate reproduced the same
numbers bit for bit) but not a smooth dose response:

| dose | result |
|---|---|
| 1.25x | stopped at code-long, 420 items |
| 1.5x | stopped at bugfix-long, 105 items |
| 1.75x | stopped at code-long, 420 items |
| **2.0x** | 1244 items, +19, p=0.0586 |
| 2.5x | stopped at bugfix-long, 105 items |

The adjacent group 504-506 at 2.0x stops at bugfix-long (53->41), so the effect
is local. A single-dose spike with p>0.05, selected from a wave, is recorded as a
candidate rather than an edge (ADR-176, ADR-180).

## One gate lane at a time

Four Vulkan `llama-server` instances on the single GPU collapsed throughput: a
16-token probe took 2.6 s with four servers up and 115 ms with one. A band that
normally rejects in 20 s ran 1,244 items in 512 s. Parallel lanes are therefore
not free throughput on this host; the sweep runs one lane, and a second lane is
only worth starting for a short, high-value candidate.

## public-code is the most movable family

The first band of the untested region that ran to completion (rows 224-239,
neurons 84-89 at 0.5) moved `public-code` from 47 to 60 (+13 items, +12.38pp) —
the largest single-family gain measured on this model — while losing bugfix-repo
(-4.76), bugfix-long (-2.86), context (-2.86) and comprehension (-2.22), for a net
-3. So the lowest-scoring family is not stuck; a 6-neuron dose moves it strongly.

The follow-up is a 3-neuron split of that band (neurons 84-86 and 87-89 at 0.5,
`runs/wave62/pc-region`): if one half carries the public-code gain with fewer
side effects, it is a better candidate than the whole band.

## The 0.5 attenuation is the only dose that survives

Across every `ffn_down` region tested from the current edge, only the 0.5
attenuation reaches a complete run without breaking a family floor:

| region | 0.25 | 0.5 | 1.0 | 2.0 | 4.0 |
|---|---|---|---|---|---|
| neurons 474-485 | stop code-repo | **adopted (+33)** | parent | - | - |
| neurons 30-35 | - | +28 (earlier edge) | parent | - | - |
| neurons 150-155 | - | +19, p=0.064 | parent | stop bugfix-long -18 | - |
| neurons 501-503 | stop code-long | stop bugfix-long | parent | +19, p=0.059 (on SCI-057) | stop bugfix-long |
| neurons 435-437 | - | stop bugfix-long | parent | net 0 | - |

Removal (0) breaks bugfix-long or recall almost everywhere; doubling and
quadrupling break it as well; a quarter is usually too weak or lands on
code-repo. The productive band is narrow and, where it works, it is the 0.5
attenuation of a contiguous 3-6 neuron group.

That also explains why the sweep is the right search: it holds the one dose that
works constant and varies only the location.

## Activation targeting (ADR-190)

Grids and weight norms are proxies. The FFN unit activation on the actual exam
prompts is computable from the GGUF plus the running server:

1. Tokenize each prompt with `POST /tokenize`.
2. `x = RMSNorm(mean of the last 24 token embeddings)` (layer-0 input proxy).
3. For every unit `j`: `h_j = silu(gate_j . x) * (up_j . x)`.
4. Average `|h_j|` over prompts and rank aligned edit groups.

SmolLM2-135M, layer 0, five context prompts:

| rank | unit | activation |
|---|---|---|
| 1 | 196 | 924.4 |
| 2 | 585 | 163.1 |
| 3 | 1139 | 161.6 |
| 4 | 173 | 118.7 |
| 5 | 734 | 76.3 |

Group means (8 units = 3 rows): 192-199 **115.7**, 1136-1143 21.3, 584-591 20.7,
168-175 14.9, ... dead tail 1440-1447 **0.042**. One unit dominates the layer's
activation by 5.7x over the next.

Qwen2.5-0.5B: top units 4643, 3330, 1244; activation-ranked 38-unit groups cost
about 5pp on one family, while a blind group (units 0-37) wiped bugfix-long to
0/60 — the ranking separated catastrophic regions from merely negative ones.
