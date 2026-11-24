# Anvil test inventory

Run everything with:
```bash
cargo +stable-x86_64-pc-windows-gnu test
```
Current result: **102 tests, 0 failed** (24 integration binaries). Every test was written
before the production code it pins.

## Pure core tests

| file | tests | what it proves |
|---|---:|---|
| `tests/core.rs` | 4 | spec cap/validation, row-vs-column weight semantics, multiplicative `qualityPerSec`, quality-first verdict |
| `tests/architecture.rs` | 5 | exact scaffold hunk coverage, focused answers, no repeated notes, and **zero I/O imports in core modules** |
| `tests/json.rs`? | — | parser behaviour is pinned through the architecture and harness tests; no dedicated file |
| `tests/gguf.rs` | 3 | GGUF header parse, bad magic rejection, F32 row edit preserves other rows |
| `tests/f16.rs` | 2 | IEEE-half round-trip, F16 dtype-1 row edit |
| `tests/bf16.rs` | 2 | BF16 round-trip, dtype-32 row edit |
| `tests/quant.rs` | 4 | hand-built Q8/Q4 blocks, Q4/Q5/Q8 round-trips, Q8 row edit |
| `tests/precision.rs` | 2 | requantization max-abs error reported for Q8, zero for F32 |
| `tests/harness.rs` | 4 | frozen hash stability, exact-coverage regrade (subset/duplicate/pin drift fail), metrics, report effect |
| `tests/evidence.rs` | 4 | claim gate accepts real table, rejects missing digest / missing ADR / wrong line |
| `tests/wall.rs` | 2 | multi-family confirmation rule and explicit `WriteWall` effect |
| `tests/log_data.rs` | 2 | family tag injection into JSONL, tagged logs drive the wall |
| `tests/wall_feedback.rs` | 2 | unconfirmed wall demotes next signals, bad wall refused |
| `tests/feedback.rs` | 3 | log feedback reweighting, article claim table, Published effect |
| `tests/probe.rs` | 2 | probe stdout JSON parsing, timeout carried as an effect value |
| `tests/bench.rs` | 5 | frozen exam families/hash, UTF-8 prompts, robust median, before/after comparison, **30 fresh items per category** |
| `tests/itemgen.rs` | 3 | fresh items are seed-deterministic, all categories generate 30, unknown category is empty, and no valid seed triggers arithmetic overflow |
| `tests/bench_feedback.rs` | 2 | ArmDelta JSON round-trip and verdict-driven signal reweighting (Adopt ×1.1, Tradeoff ×0.9, Reject ×0.5) |
| `tests/real_probe.rs` | 4 | JSON check evaluation from actual text, probe stdout parsing, per-item aggregation, and shell timings that discard NAN/negative values and fail closed to zero |
| `tests/stats.rs` | 8 | Wilson intervals, exact McNemar symmetry, Holm monotonicity, fail-closed outcome parsing, exact-coverage and duplicate guards, 30-item power floor, paired gain and significant-decline gates |
| `tests/probe_resilience.rs` | 1 | CLI-level: a failing per-item probe scores zero but does not abort the exam; a report is still written with both items |
| `tests/json_roundtrip.rs` | 1 | pure JSON serializer round-trips through the parser, including escaped strings |
| `tests/itemgen_calibrated.rs` | 3 | calibrated generator covers the zero families, is seed-deterministic with unique ids, and refuses unknown categories |
| `tests/stats_sweep.rs` | 7 | pooled sweep adopts significant gains, rejects declines, returns Tradeoff on equal quality, skips underpowered categories, marks partial sweeps incomplete, enforces `--require-complete`, and applies quality-before-speed in one final verdict |
| `tests/gate.rs` | 4 | single-command gate refuses failed probes, coverage mismatch and unpaired ids, and emits a quality-first verdict for clean reports |
| `tests/answerkey_core.rs` | 4 | pure key validator accepts a well-formed exam and rejects wrong numeric keys, wrong code keys, and missing jsTests entries |
| `tests/random_seed.rs` | 2 | OS entropy draws vary across calls, and `probe-exam --random-seed` works and records the drawn seed |
| `tests/probe_adapter.rs` | 6 | adapter is localhost-only, docs exist, output shape is accepted, grader scores jsTests/regex, normalizes exact answers like ModelDuck, and accepts generated items' direct-key check schema |
| `tests/trend.rs` | 2 | repeated rejects retire a family, adopts rescue it, missing family tag refused |

## Fixed exam vs fresh confirmation items

- `exam/frozen-full-v1.json` (282 items, hash `6304c69e67aa2727`) is the **tuning exam**.
  It is pinned, but a fixed exam can be overfit, so it must not be quoted as unbiased evidence.
- `anvil bench run --generate --category <c> --seed <n> --count 30` generates **fresh items**
  from a human-chosen seed. Guideline **G-004** requires that this seed be unknown to the
  analyst; these items are the confirmation set.
- Every category generates **30 fresh items**, enough for Wilson intervals and exact McNemar
  rather than anecdotes. `anvil stats compare` refuses any category with fewer than 30 paired
  items, so a small smoke run can never be quoted as a significant result. Categories: `reasoning`, `recall`, `context`, `comprehension`,
  `coding`, `code-long`, `bugfix`, `bugfix-long`, `bugfix-repo`, `public-code`, `code-repo`.

## Architecture invariants under test

- Functional core: no `std::fs`, `std::env`, `std::process`, `std::time`, `std::net` in
  `lib.rs`, `json.rs`, `state.rs`, `gguf.rs`, `quant.rs`, `harness.rs`, `analyst.rs`, `bench.rs`,
  `itemgen.rs`, `stats.rs`.
- Imperative shell: all process spawning, mmap, file writes and clock reads live in `shell.rs`.
- State machine: `Draft → Parsed → Validated → … → Reported → Walled/Published`; illegal
  transitions are typed errors and are tested.
- Priority (G-003): quality regression rejects, quality gain adopts even if slower, and speed
  (`before_ms`, `after_ms`, `tok/s`, `speed_ratio`) is always logged.
