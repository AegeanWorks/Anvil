# Exam design: statistical analysis and target numbers

Computed by `reports/reforge/exam_power_analysis.py` and
`exam_design_numbers.py` (exact binomial / McNemar, no approximations).

## 1. Diagnosis of the current exam

Baseline pass rates (incumbent `runs/adopt-plus-r144.gguf`, seed 913560):

| family | pass | verdict |
|---|---:|---|
| reasoning | 0/30 | FLOOR |
| recall | 0/30 | FLOOR |
| context | 0/30 | FLOOR |
| bugfix | 0/30 | FLOOR |
| bugfix-repo | 2/30 | FLOOR |
| code-repo | 2/30 | FLOOR |
| comprehension | 30/30 | CEILING |
| coding | 60/60 | CEILING |
| code-long | 30/30 | CEILING |
| bugfix-long | 30/30 | CEILING |
| public-code | 30/30 | CEILING |

**0 of 11 families are informative.** A model at floor or ceiling cannot move on
an edit, so a paired test has almost no discordant pairs and no power. This is
why waves kept returning `Tradeoff` with pooled p≈1 on most families.

## 2. Why 30 items was never enough

Wilson 95% CI half-width at p=0.5:

| n | ± half-width |
|---:|---:|
| 30 | ±16.8% |
| 100 | ±9.6% |
| 200 | ±6.9% |
| 400 | ±4.9% |

Items for a target half-width: ±10% → 93, ±7.5% → 167, ±5% → 381.

A 30-item family has a CI wider than most effects we hope to detect (5–10pp).

## 3. The currency is discordant pairs, not raw items

McNemar draws power only from items where the two arms **disagree**. Exact
two-sided power (α=0.05), discordant pairs needed:

| θ (P discordant favors candidate) | n_d for 80% | n_d for 90% |
|---:|---:|---:|
| 0.60 | 199 | 263 |
| 0.65 | 90 | 114 |
| 0.70 | 49 | 65 |
| 0.75 | 30 | 42 |
| 0.80 | 20 | 28 |

A 15pp marginal gain among disagreeing items (θ≈0.65) needs ~90 discordant
pairs for 80% power.

## 4. Minimum detectable effect for a pooled exam

Holm correction across 11 families is severe at the worst rank (α=0.0045).
The pooled `stats sweep` verdict is the primary gate (one test), so per-family
Holm does not apply to it. For the pooled test:

| total items | discordance π | MDE at 80% power |
|---:|---:|---:|
| 330 | 0.20 | 8pp |
| 330 | 0.30 | 9pp |
| 400 | 0.30 | 8pp |
| 600 | 0.30 | 7pp |

Expected discordance peaks when items sit at the model's decision boundary
(≈2p(1−p)): at 50% pass rate π≈0.50; at 10% or 90% π≈0.18.

## 5. Design decision

- **Size:** 11 families × 33 items = **363 curated items**.
- **Difficulty target:** baseline pass rate **40–60% per family**, so each family
  has headroom in both directions and π≈0.4.
- **Power:** with N=363 and π≈0.4, the pooled sweep detects a **10pp** gain at
  **85% power** (computed). At π≈0.3 the MDE is 9pp.
- **Per-family reporting:** 33 items gives ±16.8% CI, so per-family deltas are
  reported **descriptively with Wilson CIs**, never as standalone significance
  claims. Only the pooled verdict gates adoption.
- **Multiple independent surfaces:** curated exam + generated families +
  calibrated items + frozen ModelDuck exam, so gains must replicate outside the
  author's own templates.
- **Seed:** `--random-seed` (OS entropy) for confirmation; curated items are a
  fixed tuning surface and are never quoted as unbiased evidence.

## 6. Calibration status (2026-11-24)

`exam/candidate-pool.json` (590 graded items) was measured in two passes against
the incumbent; tiers near 50% were selected into `exam/curated-v2.json` (200
items). Verified pass rates:

| family | rate | family | rate |
|---|---:|---|---:|
| bugfix | 53% | recall | 55% |
| comprehension | 50% | public-code | 63% |
| context | 50% | reasoning | 38% |
| bugfix-long | 67% | coding | 25% |
| bugfix-repo | 73% | code-long | 13% |
| code-repo | 96% | | |

Six families are now in/near the informative band (previously 0 or 100%).
Families still needing tier work: code-long, coding, code-repo. Sizes are below
the 33/family target, so pooled power is below the 85% design goal — more tiers
are required to reach full size.

## 7. Success criteria for the new exam

1. Every family's baseline pass rate lands in 40–60% (calibrated by pilot).
2. Pooled sweep on the fixed exam has ≥80% power for a 10pp gain.
3. Any adopted edit must gain on the curated exam **and** on the independent
   generated families and calibrated items, with no significant decline.
4. Report per-family pass rates ± Wilson CI and the pooled p-value.
