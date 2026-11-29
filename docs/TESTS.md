# Anvil test inventory

Run everything with:
```bash
cargo +stable-x86_64-pc-windows-gnu test
```
Current result: **213 tests, 0 failed** in one integration binary (13 unit/doc plus 200 integration). The Rust suite and the adoption-rule fixtures in `scripts/tests/decide-rules.ps1` (10 cases over `scripts/decide.ps1`) run together through `scripts/tests/run.ps1`, which is the project gate command (ADR-148). Behavior changes are
covered by failing-first tests; the gate-delta tests first failed on the missing
`GateResult.categories` field and the missing CLI JSON array. The probe-timeout test first
failed because the adapter exposed no configurable timeout function. Batch-grading tests
pin one-call execution, per-arm gate behavior, malformed-response refusal and Node parity.
Rust HTTP tests pin loopback-only URLs, chunked parsing, timing extraction and deadlines.
Parallel HTTP tests hold four in-flight requests, release them in reverse order and prove
original-order output plus misuse refusal. Baseline-cache tests prove zero before-arm
invocations on reuse and fail closed on model, exam, integrity and option mismatches.
Quantization scratch-buffer tests prove bit-for-bit parity with the Vec codecs, including
NaN, infinity and signed-zero inputs. Fingerprint-sidecar tests prove reuse, model-change
invalidation and corrupt-sidecar fallback. Rust-grading tests prove Node parity, zero Node
invocations for supported checks, and one batched fallback for mixed exams. Auto-jobs tests
prove slot discovery, item-count capping, endpoint deduplication, smaller-arm selection and
fail-closed metadata/transport validation.

## Integration tests

| file | tests | what it proves |
|---|---:|---|
| `tests/analyst.rs` | 3 | bad signals/holdout-only input are refused, approval is explicit, proposals rank/dedupe/cap |
| `tests/answer_keys.rs` | 1 | every authored exam answer key matches its declared check |
| `tests/answerkey_core.rs` | 4 | key validator accepts a well-formed exam and rejects wrong numeric/code keys or missing `jsTests` |
| `tests/answerkey_strict.rs` | 3 | all declared check types are accepted; empty and unrecognized check shapes fail closed |
| `tests/architecture.rs` | 5 | JSON parser, state machine, and zero-I/O core-module invariants |
| `tests/bench.rs` | 5 | frozen exam families/hash, UTF-8 prompts, robust median, quality-first before/after comparison, 30 fresh items per category |
| `tests/bench_feedback.rs` | 2 | arm-delta JSON round-trip and verdict-driven signal reweighting |
| `tests/bf16.rs` | 2 | BF16 conversion round-trip and dtype-32 row edit |
| `tests/core.rs` | 4 | spec cap/validation, row-vs-column semantics, multiplicative `qualityPerSec`, quality-first verdict |
| `tests/curated_exam.rs` | 2 | curated v1/v2 exams are well formed and v2 is calibrated |
| `tests/evidence.rs` | 4 | claim gate accepts a real table and rejects missing digests, missing ADRs, or wrong cited lines |
| `tests/f16.rs` | 2 | IEEE-half round-trip and dtype-1 row edit |
| `tests/feedback.rs` | 3 | measurement logs reweight signals, article claims are citable, publication is an explicit effect |
| `tests/full_exam.rs` | 1 | the full exam has at least 100 items per category |
| `tests/baseline_cache.rs` | 6 | baseline reuse performs zero before probes; model/exam/integrity/option mismatches and failed baselines fail closed |
| `tests/batch_grading.rs` | 5 | one grader call per exam/arm, ordered Node parity, malformed-batch fail-closed accounting, and required-grader validation |
| `tests/gate.rs` | 6 | gate refuses failed probes, coverage mismatch and unpaired ids; emits a quality-first verdict; reports every category's raw counts/delta in core and CLI JSON |
| `tests/gate_early_exit.rs` | 4 | a floor violation stops the after arm before the tail file is probed and reports an explicit incomplete stop; a lower floor runs every file; a non-negative or malformed floor is refused; a mixed-category file trips on its failing family |
| `tests/gguf.rs` | 3 | GGUF header parse, bad magic rejection, F32 row edit preserves other rows |
| `tests/harness.rs` | 4 | frozen hash stability, exact-coverage regrade, metrics, and report effect |
| `tests/grading_parity.rs` | 2 | Rust grading matches Node on supported direct/typed checks and routes regex/JavaScript externally |
| `tests/rust_grading.rs` | 3 | supported checks skip Node entirely, mixed checks use one Node batch, and missing fallback is refused |
| `tests/auto_jobs.rs` | 10 | auto jobs read/cap llama.cpp slots, cap by items, deduplicate identical gate endpoints, use the smaller arm count, refuse invalid/empty/command inputs, bound metadata, and reuse baselines without contacting the incumbent |
| `tests/http_jobs.rs` | 3 | four simultaneous HTTP requests preserve original item order; command probes and zero jobs are refused |
| `tests/http_probe.rs` | 2 | Rust loopback HTTP client parses chunked responses and enforces absolute deadlines |
| `tests/itemgen.rs` | 3 | fresh items are seed-deterministic, all categories generate 30, unknown categories are empty, and every seed avoids overflow |
| `tests/itemgen_calibrated.rs` | 3 | calibrated generation covers zero families, is deterministic with unique ids, and refuses unknown categories |
| `tests/json_roundtrip.rs` | 1 | pure JSON serialization round-trips through the parser, including escaped strings |
| `tests/log_data.rs` | 2 | family tags survive JSONL logging and tagged logs drive the confirmation wall |
| `tests/precision.rs` | 2 | requantization max-abs error is reported for Q8 and zero for F32 |
| `tests/probe.rs` | 2 | probe stdout metrics parse and timeout travels as an effect value |
| `tests/probe_adapter.rs` | 8 | adapter is localhost-only, startup docs exist, output shape is accepted, HTTP timeout is configurable/fail-closed, and the grader scores JS/regex/generated direct-key checks |
| `tests/probe_resilience.rs` | 1 | a failing per-item probe scores zero but still writes a complete report |
| `tests/matrix_channel.rs` | 4 | tensor names map to their matrix channel, up/gate/o row edits change only the selected rows, and a mismatched matrix is refused with the tensor's matrix named |
| `tests/deterministic_mode.rs` | 3 | `--deterministic` records jobs=1 and the mode, keeps one request in flight, and refuses a concurrent job count |
| `tests/degenerate_exam.rs` | 4 | an exam of repeated prompts is refused before probing by probe-exam and by gate, a varied exam passes, and a small repeated exam is allowed |
| `tests/instrument.rs` | 9 | every calibrated, generated and fixed-v4 exam file has distinct prompts, generated bugfix arguments vary, generated code checks are functional, and the normalized contains check stays in Rust |
| `tests/grader_bugfix.rs` | 1 | the Rust grader scores the calibrated bugfix fix (`items[0]`) and refuses the copied bug |
| `tests/quant.rs` | 6 | Q8/Q4 block behavior, Q4/Q5/Q8 round-trips, scratch-buffer bit parity including special f32 values, row edit isolation, and real GGUF dtype numbers |
| `tests/random_seed.rs` | 2 | OS entropy draws vary and `probe-exam --random-seed` records the drawn seed |
| `tests/real_probe.rs` | 4 | checks are evaluated from actual text, JSON/plain probe output parses, aggregation is correct, and shell timings fail closed |
| `tests/stats.rs` | 8 | Wilson intervals, exact McNemar, Holm correction, fail-closed parsing, exact coverage, duplicates, 30-item floor, and significant-decline gate |
| `tests/stats_sweep.rs` | 7 | pooled Adopt/Reject/Tradeoff, underpowered skips, incomplete sweeps, `--require-complete`, and quality-before-speed |
| `tests/trend.rs` | 2 | repeated rejects retire a family, adopts rescue it, and missing tags fail |
| `tests/wall.rs` | 2 | multi-family confirmation rule and explicit `WriteWall` effect |
| `tests/wall_feedback.rs` | 2 | unconfirmed walls demote signals and bad walls are refused |

## Fixed exam vs fresh confirmation items

- `exam/frozen-full-v1.json` (282 items, hash `6304c69e67aa2727`) is the **tuning exam**.
  It is pinned, but a fixed exam can be overfit, so it must not be quoted as unbiased evidence.
- `anvil bench run --generate --category <c> --seed <n> --count 30` generates **fresh items**
  from a human-chosen seed. Guideline **G-004** requires that this seed be unknown to the
  analyst; these items are the confirmation set.
- Every category generates **30 fresh items**, enough for Wilson intervals and exact McNemar
  rather than anecdotes. `anvil stats compare` refuses any category with fewer than 30 paired
  items, so a small smoke run can never be quoted as a significant result. `anvil gate` still
  shows raw deltas for smaller categories, but marks them skipped and excludes them from the
  significance verdict. Categories: `reasoning`, `recall`, `context`, `comprehension`,
  `coding`, `code-long`, `bugfix`, `bugfix-long`, `bugfix-repo`, `public-code`, `code-repo`.

## Architecture invariants under test

- Functional core: no `std::fs`, `std::env`, `std::process`, `std::time`, `std::net` in
  `lib.rs`, `json.rs`, `state.rs`, `gguf.rs`, `quant.rs`, `harness.rs`, `analyst.rs`, `bench.rs`,
  `itemgen.rs`, `stats.rs`, `gate.rs`.
- Imperative shell: all process spawning, mmap, file writes, clock reads and network I/O live in
  `shell/`; the functional core stays I/O-free.
- State machine: `Draft → Parsed → Validated → … → Reported → Walled/Published`; illegal
  transitions are typed errors and are tested.
- Priority (G-003): quality regression rejects, quality gain adopts even if slower, and speed
  (`before_ms`, `after_ms`, `tok/s`, `speed_ratio`) is always logged.
