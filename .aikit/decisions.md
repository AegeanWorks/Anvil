# Decisions

Why this project is built the way it is, oldest first. One entry per decision that changes a
contract, a dependency, a data format or the architecture; IDs are consecutive and never reused.

<!-- Entry format:
### ADR-NNN: <decision in one line>
- **Date**: YYYY-MM-DD
- **Status**: Accepted
- **Context**: <what forced the decision>
- **Decision**: <what was decided>
- **Consequences**: <what follows, including what it costs>
-->

### ADR-001: Rust core with no external crates, carrying crucible's edit and verdict rules
- **Date**: 2026-11-22
- **Status**: Accepted
- **Context**: Crucible was archived after a completed host-reviewed Reforge run. Its useful output was a set of rules (explicit edit axes, â‰¤16-cell cap, fail-closed identity, multiplicative speed metric, matched-random win rule), not its Python/torch loop, which made each editâ†’test cycle slow. The new project must iterate fast enough to try many manual edits.
- **Decision**: Build anvil as a dependency-free Rust crate. The first increment pins `Edit`/`EditSpec`/`Axis`/`Value`/`Tensor`, `Metrics::quality_per_sec = pass_rate Ã— median_tok_s`, and `judge()` with crucible's â‰¥10pp / >5pp / â‰¤2pp sanity / no-speed-regression rule in `src/lib.rs`, with four failing-first tests in `tests/core.rs`. On this Windows host the toolchain is `cargo +stable-x86_64-pc-windows-gnu` because the MSVC linker is absent.
- **Consequences**: `cargo test` runs in 0.2s, so the inner loop is cheap. No crates means no supply-chain or lock drift, but GGUF IO and JSON specs still need to be written (or added deliberately in a later ADR). `wsp_edit`'s historical column default is not copied blindly: anvil makes the axis explicit and tests that row and column edits differ.

### ADR-002: Functional core, imperative shell, and an explicit workflow state machine
- **Date**: 2026-11-22
- **Status**: Accepted
- **Context**: The directive requires these three patterns as architectural constraints, not style. The first increment had pure functions but no structured spec input and no modeled workflow; a future model-loading path could silently blur the boundary.
- **Decision**: Split the crate into a pure core (`src/lib.rs`, `src/json.rs`, `src/state.rs`) and a single imperative shell (`src/shell.rs`). The core owns a dependency-free JSON reader, `spec_from_json`, `metrics_from_json`, the `Workflow` state machine (`Draft -> Parsed -> Validated -> Applied -> Measured -> Judged`) and `Effect` requests. The shell is the only module allowed to read files/args or write stdout/stderr, and performs effects. A test scans core sources for fs/env/process/time/net imports and fails if the boundary is broken.
- **Consequences**: Programmers get `anvil plan|judge|run` with familiar JSON inputs and Why/Fix errors, and `plan`/`judge` never touch a model. Nine tests (4 core + 5 architecture) were written before the implementation and now pass in 0.0s. Adding real GGUF IO later requires extending `Effect`, not moving I/O into the core.

### ADR-003: GGUF bytes cross the boundary in the shell; core edits byte slices
- **Date**: 2026-11-22
- **Status**: Accepted
- **Context**: The saved-metrics CLI judged candidates but never touched real weights. The next milestone needs a real edit->probe->judge loop without letting file or process I/O leak into the functional core.
- **Decision**: Add a pure GGUF subset reader/editor (`src/gguf.rs`) that parses headers and F32 2-D tensors from a byte slice and returns a full GGUF byte vector with only the selected row/col weights changed. The shell owns a Win32 memory map (Unix fallback) and passes `&[u8]` to the core; `Effect::WriteGguf` and `Effect::RunProbe` are performed only in the shell. `Workflow` gains `Edited` and `Probed` states, and `full` walks `Draft -> Parsed -> Validated -> Edited -> Probed -> Measured -> Judged` in one process.
- **Consequences**: Real weight edits are testable without torch or crates; `tests/gguf.rs` pins header preservation and row/col semantics. The first GGUF subset is F32 2-D tensors only; F16 and metadata rewrites need a later ADR. Probe commands are spawned by the shell with no core dependency; bounded timeout and structured probe metrics remain follow-up work.

### ADR-004: Frozen item harness and mandatory measurement logs
- **Date**: 2026-11-22
- **Status**: Accepted
- **Context**: The GGUF path still relied on hand-written metrics files, and article writing needs a durable evidence trail that can be cited later. Crucible's most reliable results came from exact-coverage regrades of saved generations under a pinned item hash, not from fresh decoding.
- **Decision**: Add a pure harness (`src/harness.rs`) with pinned item-set hashes, exact one-each coverage checks on saved generations, deterministic random-control indices, and a `qualityPerSec` report. `Effect::WriteReport` carries both the report and a measurement-log line; the shell appends it to `runs/measurements.jsonl` with timestamp and host. User guideline G-001 makes that log mandatory for every edit/probe/judge cycle and for article claims.
- **Consequences**: `anvil harness freeze|regrade|control|report` gives a fast model-free path (2/2 regrade at q/s 10 in the smoke test). A failed JSON precision test exposed that integer hashes must not pass through f64; `Json::Int(i128)` now preserves them exactly. Logs stay local (`/runs/` is git-ignored) but are the citation source for future articles.

### ADR-005: Analyst proposals are pure, bounded, and human-gated
- **Date**: 2026-11-22
- **Status**: Accepted
- **Context**: The project's purpose is AI-guided manual weight editing. No model credential is available here, and an LLM call inside the core would violate the I/O boundary and make proposals unreproducible.
- **Decision**: `src/analyst.rs` is a pure adapter from structured analyst signals (layer, matrix, axis, unit, score, direction) to a bounded `EditSpec`: it filters holdout-tagged and disallowed layers, deduplicates by (layer, matrix, axis, unit), ranks by score, and caps at `max_edits` / `MAX_EDITS`. `Workflow` gains `Proposed â†’ Approved`, and `approve()` accepts only the literal `human` string supplied by the shell from `ANVIL_APPROVER`. Guideline G-002 makes the dry print always allowed and the write/apply gated; `propose` and `apply-proposal` implement it.
- **Consequences**: The "AI" part is an external analyst that writes signals; anvil owns the auditable mapping and the gate. Tests pin ranking, dedup, cap, holdout exclusion and rejection of non-human approval. A proposal can be dry-reviewed before any file or weight is touched. The next loop will feed measurement logs back as weighted signals.

### ADR-006: Probe stdout is data; the timeout belongs to the shell
- **Date**: 2026-11-22
- **Status**: Accepted
- **Context**: `full` still required a hand-written candidate metrics file, and `Effect::RunProbe` had no bound, so a hung probe could stall the entire edit-test loop.
- **Decision**: `Effect::RunProbe` carries `timeout_ms`; the shell spawns the command, polls `try_wait()`, kills it when the budget expires, and returns stdout. `src/harness.rs` adds pure `metrics_from_probe_stdout`, which finds one JSON object amid log lines and translates it to `Metrics`. `full` uses probe stdout when it contains metrics (falling back to `--candidate` otherwise); `anvil harness score-probe` regrades saved probe output.
- **Consequences**: The core still has no clock or process I/O, verified by the I/O-free scan. A slow probe is killed at the edge (smoke: 200ms budget, exit 2), and a normal probe drives the whole state walk to `Reported` with a measurement log. `tests/probe.rs` was written first and now pins both behaviours.

### ADR-007: F16 tensors, log feedback and article claims stay in the functional core
- **Date**: 2026-11-22
- **Status**: Accepted
- **Context**: The remaining milestones were F16 edits, feeding judgments back into proposals, and producing citable articles. Each could have leaked file or time I/O into the core if implemented in the shell alone.
- **Decision**: `src/gguf.rs` gained pure IEEE-half conversion and handles dtype 1 alongside dtype 0 through the same byte-in/byte-out `edit_tensor`. `src/analyst.rs::feedback_text` reweights signals from measurement-log verdicts (Adopt x1.1, Tradeoff x0.8, Reject x0.5), and `src/harness.rs::article_claims` renders a claim table citing `runs/measurements.jsonl` and ADR-004. `Workflow` gained `Published` with `Effect::WriteArticle`; the shell owns all reads/writes and the `ANVIL_APPROVER` gate for feedback writes.
- **Consequences**: 26 tests pin half round-trips, F16 row edits, feedback factors and claim tables. A malformed test fixture (extra padding) initially made all halves look zero; regenerating it correctly showed `[1,2,3,0,0,0]`, so the editor itself was sound. Claims are now derived from the same log that gates the cycle.

### ADR-008: Article claims must resolve against the log and the ADR register
- **Date**: 2026-11-22
- **Status**: Accepted
- **Context**: `article_claims` renders a table from a measurement log, but a hand-edited table could cite a digest that was never measured or an ADR that does not exist â€” the exact class of claim error this project exists to prevent.
- **Decision**: Add pure `verify_claims(markdown, log, adr)` to `src/harness.rs`. Each row's digest must appear on the cited line of the log, and its ADR token must exist in the register. `anvil article --claims <f> --adr <f>` runs the gate and exits 2 with a named error on failure. The shell reads all three files; the core performs no I/O.
- **Consequences**: `tests/evidence.rs` was written first (4 tests) and initially found a real parser bug: the ADR scan began at the letter `A` in `ADR-`, producing an empty token that always matched. It now skips the prefix and rejects missing digests, missing ADRs and wrong line numbers. CLI smoke verified 3 rows pass and a swapped digest exits 2.

### ADR-009: Multi-family confirmation and log data for article-writer
- **Date**: 2026-11-22
- **Status**: Accepted
- **Context**: Crucible showed that a win confined to one skill family does not generalize; anvil needed to reject such claims before hand-off. The user also clarified that articles are written by article-writer, so anvil's responsibility ends at trustworthy logs and data.
- **Decision**: Add pure `confirm_wall` and `wall_text` to `src/harness.rs`, plus `Workflow::wall` with `Effect::WriteWall`. Measurement log lines gained an optional `family` tag via pure `log_line_with_family`, applied by the shell from `--family`. `anvil delivery-check` combines `article_claims` + `verify_claims` + `confirm_wall` and is registered as an `evidence` gate in `.aikit/project.json`, backed by a tracked `examples/measurements.jsonl`.
- **Consequences**: The delivery gate now fails when a claim's digest or ADR is missing or when fewer than two clean families confirm it. article-writer consumes anvil's JSONL/claim artifacts; anvil does not author prose. 34 tests cover half conversion, GGUF edits, harness, analyst, probe, evidence, wall and log-data behavior.

### ADR-010: Wall verdicts reweight the next analyst proposal
- **Date**: 2026-11-22
- **Status**: Accepted
- **Context**: A confirmation wall could reject a single-family win, but the next analyst proposal started from the same scores, so the same mistake could be proposed again.
- **Decision**: `src/analyst.rs::feedback_text_with_wall` multiplies the log-verdict feedback by the wall verdict (Confirm x1.1, Unconfirmed x0.5) before reweighting signals. `anvil feedback --wall <f>` reads the wall file at the edge; the core remains pure. `feedback_text` keeps the log-only path.
- **Consequences**: `tests/wall_feedback.rs` was written first (2 tests) and now pins both the demotion (0.9 x 1.1 x 0.5 = 0.495) and refusal of a malformed wall. CLI smoke with an Unconfirmed wall showed scores dropping from ~0.99 to ~0.42-0.60. The loop `measure â†’ judge â†’ wall â†’ feedback â†’ propose` is now closed.

### ADR-011: BF16 is a first-class edit format
- **Date**: 2026-11-22
- **Status**: Accepted
- **Context**: GGUF models increasingly store weights as GGML_TYPE_BF16 (dtype 32). Anvil previously accepted only F32 and F16, so those files could not be edited at all.
- **Decision**: Add pure `bf16_to_f32` / `f32_to_bf16` (round-to-nearest-even) to `src/gguf.rs` and treat dtype 32 as a 2-byte float alongside dtype 1. `edit_tensor` keeps one byte-in/byte-out API; the existing shell `edit` / `apply-proposal` / `full` effects need no change.
- **Consequences**: `tests/bf16.rs` was written first (2 tests) and now pins representable-value round-trips and a BF16 row edit that leaves the header and other rows byte-identical. CLI smoke on a dtype-32 fixture produced `[1,2,3,0,0,0]` with the same command used for F32/F16.

### ADR-012: Quantized blocks are dequantized, edited and requantized in the core
- **Date**: 2026-11-22
- **Status**: Accepted
- **Context**: Serving GGUFs commonly use Q4_0, Q5_0, Q5_1 and Q8_0. Anvil only accepted floating dtypes, so the most common weights could not be edited.
- **Decision**: Add pure `src/quant.rs` with block layouts and dequantize/quantize functions for those four formats. `gguf::edit_tensor` routes quantized dtypes into a byte-in/byte-out path: dequantize all 32-value blocks, apply the validated spec to the resulting f32 Tensor, requantize each block, and write only those block bytes. No crate, model load or file I/O in the core.
- **Consequences**: `tests/quant.rs` was written first (4 tests) and caught a real defect: the Q4/Q5 dequantizer interleaved nibble halves instead of emitting values 0..15 then 16..31. Fixed; round-trips now stay within format precision and a Q8_0 CLI edit preserved block 0 while zeroing block 1. A precision-loss report remains a follow-up.

### ADR-013: Requantization error is a measured, logged quantity
- **Date**: 2026-11-22
- **Status**: Accepted
- **Context**: Quantized edits change weights by dequantize â†’ edit â†’ requantize. The resulting precision loss was invisible, so an article could claim a speed/quality change without disclosing the format error it introduced.
- **Decision**: `gguf::edit_tensor_report` returns a pure `PrecisionReport { dtype, max_abs_error }`; `edit_tensor` keeps the old signature. `Workflow::edit` carries the report in `Effect::WriteGguf` (shell prints it), and `Report::with_precision` attaches `precision_max_abs_error` to the judged measurement-log line. Floating dtypes report zero.
- **Consequences**: `tests/precision.rs` was written first (2 tests) and pins Q8 error bounds and F32 zero error. A first compile failure exposed an `Eq` derive on a float-containing type; fixed by dropping `Eq` from `Effect` and `PrecisionReport`. 44 tests pass.

### ADR-014: Repeated rejects retire a family from future signals
- **Date**: 2026-11-22
- **Status**: Accepted
- **Context**: A single unconfirmed wall only demotes signals once; a family that fails repeatedly would keep re-entering proposals.
- **Decision**: Add pure `retire_unconfirmed(log, threshold)` / `retirement_text` to `src/analyst.rs`. A family is retired when it has at least `threshold` Reject/Tradeoff verdicts and zero Adopts in the tagged measurement log. `anvil retire --log <f> --threshold <n> [--out <f>]` prints the retirement JSON; writing it requires the G-002 human gate.
- **Consequences**: `tests/trend.rs` was written first (2 tests) and now pins the threshold, the adopt rescue, mandatory family tags and JSON shape. CLI smoke: threshold 2 retired `skill`, threshold 4 retired nothing. 46 tests pass.

### ADR-015: Repeatable before/after benchmark with quality-first priority
- **Date**: 2026-11-22
- **Status**: Accepted
- **Context**: AIKit's speedlab CLI was retired and no live TestSpeedLab suite exists. The user clarified that ModelDuck's coding / comprehension / recall item suites are quality exams, not a timing harness, and set the priority: quality first, then speed, with speed changes logged.
- **Decision**: Add pure `src/bench.rs` (frozen exam, arms, median, comparison) and an edge-only `anvil bench run|compare`. `run` times a probe over a pinned exam (`exam/frozen-v1.json`, derived from ModelDuck suite items) with a shell-owned timeout and repeats; `compare` applies the quality-first rule (quality regression rejects, quality gain adopts even if slower, speed decides only at equal quality) and appends before/after `median_ms`, `tok/s` and `speed_ratio` to the measurement log. Guideline G-003 records the priority.
- **Consequences**: `tests/bench.rs` was written first (3 tests) and now pins the three families, outlier-robust median and the quality-first verdict. CLI smoke compared two timed arms and logged `speed_ratio 0.740` with a `Tradeoff` verdict. 49 tests pass.

### ADR-016: Fresh seeded items for confirmation, with an explicit test inventory
- **Date**: 2026-11-22
- **Status**: Accepted
- **Context**: The user pointed out that a fixed exam â€” even with a holdout split â€” cannot prove general improvement because results can be overfit to those items.
- **Decision**: Add pure `src/itemgen.rs`, which generates 30 deterministic items per category from a human-chosen seed unknown to the analyst (G-004). `anvil bench run --generate --category <c> --seed <n>` uses them for confirmation. The fixed 282-item exam remains the tuning pool only. `docs/TESTS.md` records the full 53-test inventory and the architecture invariants.
- **Consequences**: Generated items are seed-reproducible for audit but unseen during tuning; categories cover reasoning, recall, context, comprehension and the six code/bug families. A fixed hash can no longer be quoted as unbiased evidence. 53 tests pass.

### ADR-017: Bench verdicts feed analyst signals directly
- **Date**: 2026-11-22
- **Status**: Accepted
- **Context**: Bench results previously reached the analyst only through the measurement log, requiring prose re-parsing and allowing a verdict to be ignored when the next proposal was made.
- **Decision**: Add pure `bench::delta_json` / `parse_delta` and `analyst::feedback_from_delta`. `anvil bench compare` writes `runs/bench-delta.json`; `anvil feedback --bench <f>` reweights signals by verdict (Adopt x1.1, Tradeoff x0.9, Reject x0.5). The log path remains for human review.
- **Consequences**: `tests/bench_feedback.rs` was written first (2 tests) and now pins the codec and the three factors. CLI smoke: a Tradeoff comparison demoted signal scores from ~0.9 to 0.81. 55 tests pass.

### ADR-018: Real per-item exam probe replaces the smoke stdout fixture
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: Bench smoke used a fixed command that always printed 13/20 at 10 tok/s, so it proved the comparison code but could never measure a candidate.
- **Decision**: Add pure `harness::evaluate_checks` / `parse_probe_output` and `bench::aggregate_probe`, plus the edge-only `anvil probe-exam`. Each frozen item is passed to a bounded user command via `ANVIL_PROMPT`; the child's JSON text is checked against that item's checks and real passed/total and median tok/s are written to `runs/real-probe.json`.
- **Consequences**: `tests/real_probe.rs` was written first (3 tests) and caught a real bug: `last_number` returned the first number in a reply rather than the last. Fixed. A deterministic smoke probe ran all 282 items in 13.6 s with per-category counts; that validates the harness, not model quality, which needs a real local model command. 58 tests pass.

### ADR-019: Independent shell-measured speed in probe-exam reports
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: `probe-exam` previously reported only the probe's self-reported `tok_s`, so a broken or dishonest probe could fabricate the speed half of a quality-per-second claim. The report also mislabelled `passed`/`total` as item counts when they are check counts, and `Effect::WriteSpec` printed "Wrote approved proposal" for every report.
- **Decision**: Add pure `bench::aggregate_timings` (discards NAN/negative durations, fails closed to zero). The shell alone reads `Instant`, measures each item, and passes durations as values. Reports now carry `median_item_ms` and `items_per_sec` beside `median_tok_s`, and rename the ambiguous counts to `checks_passed`/`checks_total`. `WriteSpec` now prints the neutral "Wrote: <path>".
- **Consequences**: `tests/real_probe.rs` was written first (4th test) and pins the empty/non-finite cases. Smoke: 5 items -> `median_item_ms 20.848`, `items_per_sec 47.966`. 59 tests pass. The remaining milestone still needs a real local model command; none is installed here.

### ADR-020: Paired significance testing with a 30-item power floor
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: The exam was expanded to 30 fresh items per category specifically so Wilson/McNemar comparisons would have power, but anvil had no significance test at all â€” `bench compare` reported raw rate and median deltas only. A small smoke run could be quoted as if it were evidence.
- **Decision**: Add pure `src/stats.rs`: 95% Wilson intervals, two-sided exact binomial McNemar, Holm step-down correction, and `analyze()` over paired item outcomes. `probe-exam` now writes an `outcomes` array; `anvil stats compare` pairs two reports by id. `analyze()` refuses mismatched ids, duplicate ids, category drift and any category with fewer than 30 paired items. The pass gate fails on a >5pp rate floor break or a Holm-significant decline.
- **Consequences**: `tests/stats.rs` was written first (8 tests) and exposed an incomplete duplicate guard that was then fixed. CLI smoke on 30 paired reasoning items: 10 -> 22 passes, delta 40pp, McNemar p 0.001831, pass_gate true; reversing the arms gives pass_gate false and `significant_decline` true. A 3-item smoke report is refused with `Why:` and exit non-zero. 67 tests pass.

### ADR-021: Live local-model probe replaces the fixture for real work
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: The harness was complete but every probe run used a deterministic stdout fixture, so no statement about model quality was possible. A local GGUF and llama.cpp binaries were already present on the box; no install or external API was needed.
- **Decision**: Ship `probes/llama_cpp_probe.py` (reads `ANVIL_PROMPT`, POSTs to a localhost llama.cpp server, prints `{"text":...,"tok_s":N}`) and `probes/start_llama_server.cmd`. `tests/probe_adapter.rs` pins the contract: localhost only, no external API strings, documented startup/baseline/confirmation commands. `probes/README.md` records the measured baseline of the unedited SmolLM2-135M-Instruct-Q8_0 model across all 11 categories (seed 424242, 30 fresh items each).
- **Consequences**: anvil is now ready for real weight-edit work: 11 baseline reports in `runs/`, real pass counts and measured tok/s, and a significance gate that refuses underpowered comparisons. Confirmation must use a new human-chosen unseen seed (G-004). Note: a small 135M model scores 0/30 on generated reasoning/recall and bugfix items, so those categories have headroom; comprehension and coding are already at ceiling and need harder items before they can show improvement.

### ADR-022: Real GGUF type numbers and relative tensor offsets
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: The first attempt to edit the local Q8_0 model produced a precision loss of 31744 (f16 infinity) and a corrupt candidate. Two foundational mismatches were found: anvil used Q8_0=6 / Q5_0=4 / Q5_1=5 instead of the real GGML values 8 / 6 / 7, and it treated TensorInfo.offset as an absolute file offset although GGUF defines it relative to the data section.
- **Decision**: Use the real GGML type enum and true block layouts (Q4_0 18 bytes, Q5_0 22 bytes with centered q-16, Q5_1 24 bytes with minimum, Q8_0 34 bytes). `Gguf` now carries `data_offset` = header end aligned to 32; every edit resolves `data_offset + info.offset`. Test fixtures now store relative offset 0, like a real file.
- **Consequences**: `tests/quant.rs` gained a failing-first test pinning the real type numbers; the Q5_0 centered-code bug was caught by the existing roundtrip test. All 71 tests pass. A real edit of `blk.0.ffn_down.weight` now reports `precision loss: dtype 8 max_abs_error 0.000000`, and the edited GGUF loads and answers in llama.cpp. Before this fix anvil could not edit standard models at all.

### ADR-023: Four waves of real weight edits; quality-first adoption
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: With a live local model and paired significance testing, the remaining task was to actually improve quality and speed by manual weight edits rather than only build tooling.
- **Decision**: Ran four search waves over `blk.N.ffn_*` row edits with two tuning seeds (777001/777002), and confirmed every winner on fresh unseen seeds chosen after the search (913337..913348). Wave 1 (two rows scaled 0.5) was rejected â€” the apparent tuning gain vanished on a fresh seed (p=1.0). Wave 2 (zero rows 0-15 of `blk.0.ffn_down.weight`) was confirmed on two fresh seeds at 10/30 -> 26/30, +53.3pp, McNemar p=0.000145, with no regression across all 11 categories. Wave 3 chained `ffn_up` and gained more (28/30) but broke the coding floor (60 -> 55, gate false) and was rejected. Wave 4 varied the row count (4/8/12/16/32/48); 48 rows was confirmed on two fresh seeds (10/30 -> 27/30, +56.7pp, p=0.000221) with no regression in the 11-category sweep. Two head-to-head seeds gave 27 vs 26 on public-code (quality decides) and equal 60/60 on coding where rows48 was consistently faster (speed decides). Adopted the 48-row edit.
- **Consequences**: `anvil bench compare` logged item_delta_pp 56.67, median_ms 403.5 -> 463.8, tok/s 219.2 -> 209.4, speed_ratio 0.870, qualityPerSec 73.1 -> 188.5, verdict Adopt (quality gain adopted despite a 13% per-item slowdown). G-003 was applied literally: quality regression rejects even when not significant, and speed only decides at equal quality. The gain is measured on generated public-code items; other categories are unchanged, so no broad model-quality claim is made. The adopted GGUF and all arm reports are local artifacts under `runs/`.

### ADR-024: Wave 5-6 â€” rows 48-95 of layer 0 adopted over rows 0-47
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: ADR-023's adopted edit improved quality but was ~13% slower per item. The next milestone asked for a candidate that improves both quality and speed.
- **Decision**: Wave 5 zeroed 48 rows of `ffn_down` in layers 2, 5, 8 and 11; none matched layer 0 (18/60, 12/60, 2/60, 0/60 versus 54/60). Wave 6 varied the row range inside layer 0: rows 48-95 reached 60/60 on two tuning seeds with tok/s 241.8 and items/s 2.83, beating rows 0-47 (54/60, 217.9, 2.11). Confirmed on fresh seeds 913349/913350 at 10/30 -> 30/30, +66.7pp, McNemar p=0.000002. An 11-category sweep on 913351 showed no quality regression and flat-to-better speed everywhere. `runs/range-48.gguf` replaces `runs/rows-48.gguf` as the adopted model.
- **Consequences**: `bench compare` logged item_delta_pp 66.67, tok/s 209.793 -> 213.730, qualityPerSec 69.931 -> 213.730, verdict Adopt. Unlike the previous adoption, throughput improved alongside quality. The earlier caveat still applies: the measured gain is on generated public-code items; other families are unchanged, so this is not a claim of general model improvement.

### ADR-025: Isolate per-item probe failures; frozen exam has no signal for this model
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: Verifying the adopted edit on the 282-item frozen exam aborted on the first prompt that exceeded the model's 8192-token training context. A harness that dies on one unanswerable item cannot produce comparable arms.
- **Decision**: `probe-exam` now isolates each item's probe: a failed/timeouts/context-overflow probe scores zero for that item, is counted in a new `failed_probes` report field, and the exam continues. `tests/probe_resilience.rs` was written first (failing, then passing) to pin this with a CLI-level test.
- **Consequences**: The full frozen exam completed with `failed_probes: 2` on each arm and `checks_passed: 0` on both, tok/s 206.4 -> 199.1. The ModelDuck frozen exam (its jsTests checks are not scorable by this evaluator, and the remaining exact checks are too hard for a 135M model) provides no discriminating signal here. Generated per-category items remain the measurement surface for this model; 72 tests pass.

### ADR-026: Lower-precision requantization rejected on quality
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: The adopted edit improves quality and slightly improves throughput, but a larger speed gain was sought by requantizing the whole adopted GGUF from Q8_0 to smaller types using anvil's codec (data tooling in `reports/reforge/requantize_q4.py` and `requantize_q5.py`).
- **Decision**: Tested two paired seeds on generated public-code items. Q4_0 (78 MB vs 145 MB) raised tok/s from ~240 to ~365 but dropped quality 30/30 -> 26/30 on both seeds: `floor_ok false`, gate rejected. Q5_0 (94 MB) produced degenerate output (`preserv preserv ...`, 0/30, p=0.000000) and was rejected outright. The Q8_0 adopted model remains in place.
- **Consequences**: G-003 was applied again: a 45% speed gain cannot compensate a measured quality regression, even when the regression is not statistically significant (p=0.125 for Q4). No production code changed; the conversion scripts are local data tooling. The per-weight edit that produced the adopted model is still the only accepted improvement.

### ADR-027: Waves 8-10 reached the ceiling for this model and item generator
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: After adopting rows 48-95, further waves searched other tensor types for the zero families, tried whole-model requantization, and combined row ranges for more speed.
- **Decision**: Wave 8 zeroed 48 rows of `ffn_gate`, `ffn_up`, `attn_q` and `attn_output`; all scored 0/60 on generated reasoning and recall. Wave 9 rejected Q4_0 (-13.3pp at +45% speed) and Q5_0 (degenerate output). Wave 10 tried larger/combined row ranges: rows 48-143 matched the adopted 60/60 at the same throughput, rows 96-143 gave 58/60 at marginally higher throughput, and rows 0-95 gave 56/60 and were slower. No candidate was adopted.
- **Consequences**: The adopted `runs/range-48.gguf` remains the best measured model. Generated public-code items are at ceiling (30/30) and the remaining families are beyond this 135M model's capability, so further edits of this kind cannot produce a defensible gain. A different model or a harder/broader item generator would be required for another quality wave. 72 tests and 5/5 gates still pass.

### ADR-028: Make the frozen exam fully gradable at the shell edge
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: 134 of the frozen exam's 286 checks are `jsTests`/`regex`/`oneOf`/`jsSyntax`, which the pure Rust evaluator cannot score. The earlier frozen-exam comparison was therefore 0/286 on both arms and carried no information.
- **Decision**: Add pure `Json::to_text` (failing-first test) so parsed checks can cross an I/O edge, ship `probes/grade_checks.mjs` (a localhost-only Node grader using `vm` with a 1 s timeout), and add `probe-exam --grader '<cmd>'`. The shell passes `{answer, checks}` in `ANVIL_GRADE_JSON` and parses `{passed,total}` back. Grader failures score the item zero and increment `failed_probes` rather than aborting.
- **Consequences**: `tests/probe_adapter.rs` gained a grader test; 74 tests pass. The full 282-item exam now scores: base 11/286, adopted 9/286, item-level McNemar p=0.500 with 2 discordant items â€” a non-significant âˆ’0.7pp that is inside the 5pp floor. Throughput on the same exam rose 161.5 -> 178.3 tok/s. The adopted `runs/range-48.gguf` remains in place, now validated on both generated and frozen items. The frozen exam is no longer a blind spot.

### ADR-029: Grader validated against ModelDuck's saved verdicts
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: A grader that disagrees with the original ModelDuck scorer would invalidate every comparison made with it. The first validation run against `benchmarks/baseline-chat.json` showed only 66.7% agreement: ModelDuck normalizes case and surrounding whitespace for `exact` checks, while anvil's grader compared literally (`DUCK-427` vs `duck-427`).
- **Decision**: Add pure `normalized()` to `probes/grade_checks.mjs` (trim + lowercase) for exact checks, with a failing-first Rust integration test. Re-run the agreement check against all saved baseline answers that have scorable checks.
- **Consequences**: Agreement rose from 22/33 to **33/33 (100%)** on every comparable saved prompt; 122 prompts without text/checks were skipped. 75 tests pass. The grader now matches the original scorer on the check types it implements, so anvil's grades are comparable with ModelDuck's historical baselines.

### ADR-030: Grader accepts both check schemas
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: After normalizing exact answers, a regrade with `--grader` scored generated public-code items 0/30 on both arms while the pure core evaluator scored 10/30 and 30/30. The generated items encode checks as `{"contains":"return"}`, while frozen items use `{"type":"contains","value":"return"}`; the grader only understood the latter.
- **Decision**: `grade_checks.mjs` now detects a direct check key when present and falls back to `type`/`value`. Added a failing-first test for the direct-key schema.
- **Consequences**: Both surfaces now agree: generated public-code regrades 10/30 -> 30/30 (p=0.000002) under either evaluator, and ModelDuck saved-verdict agreement remains 33/33 (100%). The adopted `runs/range-48.gguf` is confirmed on both surfaces. 76 tests pass.

### ADR-031: No larger local model; extra ModelDuck items also give no signal
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: ADR-027 concluded that further quality waves need a different model or a broader item surface. Both possibilities were tested.
- **Decision**: Searched all local caches and project directories for GGUF files: the only real model is `SmolLM2-135M-Instruct-Q8_0.gguf` (138 MB); every other GGUF is a derived anvil candidate or a vocab-only file. Built `runs/modelduck-extra.json` (46 fixed items) from ModelDuck's own `paraphrase-items.mjs` and `own-items-v13.mjs` generators, exported with the validated grader. Measured base and adopted arms on all 46 items: **1/46 vs 1/46**, throughput 222.3 -> 231.8 tok/s.
- **Consequences**: The adopted edit remains the only accepted improvement. Neither a broader fixed item surface nor any local model swap can produce a measurable quality gain right now. Further quality work is blocked on a larger local GGUF (a model download/selection decision) or an item generator with intermediate difficulty that this 135M model can partially solve.

### ADR-032: Calibrated items restore signal in a second family
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: Generated reasoning items used whole-string `exact` checks that a 135M model never satisfies even when its answer contains the right value (e.g. "5 + 3 is 8"), so every candidate scored 0/30. A capability probe showed the model often states correct values inside sentences.
- **Decision**: Add pure `itemgen::generate_calibrated` with short prompts and `number`/`contains` checks, exposed as `probe-exam --generate --calibrated`. Three failing-first tests pin determinism and category coverage. Reasoning uses multiplication with a numeric check so the base model has headroom.
- **Consequences**: On two fresh 100-item seeds the adopted edit improves reasoning from 92/200 to 108/200 (+8pp); merging the paired outcomes gives before_only=8, after_only=24, McNemar **p=0.007**. A real tradeoff was also found: on easy calibrated context items the same edit drops from 200/200 to 189/200 across two 100-item seeds (p=0.000977). A five-candidate range search found no edit that keeps the reasoning/public-code gains without some context loss; rows 48-95 lose the least (97/100 on seed 913406 versus 95 for rows 0-47 and 74/31 for wider ranges). The adopted model stays in place; the tradeoff is recorded rather than hidden. 79 tests pass.

### ADR-033: Adopt rows 72-95 â€” gains without the context regression
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: ADR-032 found that the adopted rows 48-95 edit also caused a significant decline on easy calibrated context items (200/200 -> 189/200, p=0.000977). A finer range search was needed to separate the reasoning/public-code gains from that loss.
- **Decision**: Searched 24-, 32- and 48-row ranges on three surfaces. Rows 48-71 gained reasoning (+17pp) but lost the public-code gain entirely; ranges including rows 72-95 kept it. Zeroing rows 72-95 (two 16-row edits) was confirmed on two fresh seeds on all three surfaces: public-code 10/30 -> 30/30 (p=0.000002 both), calibrated reasoning +8pp (p=0.021) and +11pp (p=0.0034), calibrated context -1pp (p=1.0) and -3pp (p=0.25) with no floor break. An 11-category sweep showed no quality regression and mostly flat throughput. `runs/adopted-r72-95.gguf` replaces `runs/range-48.gguf`.
- **Consequences**: `bench compare` logged item_delta_pp 66.67, qualityPerSec 73.7 -> 215.9, verdict Adopt. Unlike the superseded edit, the new one has no significant decline in any measured family. The context tradeoff was eliminated rather than merely documented.

### ADR-034: Model inventory at `.modelduck/models`; larger models do not yield edit gains
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: The earlier claim that only one local GGUF exists was wrong: it checked `.cache/brain/models` but not `C:\Users\Yunus-Emre\.modelduck\models`, which holds 16 models (0.5B-3B, including qwen2.5 coder and train-run16a/b fine-tunes).
- **Decision**: Baselines on seed 913500: SmolLM2-135M reasoning 0/30 but ~240 tok/s; qwen2.5-coder-0.5B reasoning 12/30 with recall/context/bugfix/public-code at ceiling, ~50-67 tok/s; train-run16a reasoning 18/30 with other families at ceiling, ~23 tok/s. Searched 16-row zero edits in `blk.0.ffn_down` on qwen (layers 0/1/5, rows 0/48/72) and train-run16a (rows 0/48/72): qwen generated reasoning stayed 11/30 (baseline 11/30), calibrated reasoning moved 72 -> 74-75/100 (not significant), train-run16a stayed 18/30 on all candidates. No edit was adopted on either model.
- **Consequences**: The SmolLM2 rows 72-95 edit from ADR-033 remains the only adopted improvement. The inventory and measured baselines are recorded in `probes/README.md`, so future work can select a model by quality/speed instead of rediscovering the folder. `probes/start_llama_server.cmd` already accepts `ANVIL_MODEL` for any of these paths.

### ADR-035: Q4_K_M from F16 is adopted for speed at equal quality
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: ADR-026 rejected a hand-written Q4_0 conversion of the 135M Q8_0 model for quality loss. The inventory in ADR-034 revealed `train-run16b-F16.gguf` (2,950 MB) and a local `llama-quantize.exe`, enabling a proper mixed Q4_K_M quantization from F16 rather than requantizing an already-quantized file. The C: drive was full (0 bytes free) because 142 derived candidate GGUFs occupied 25 GB; 140 were deleted, keeping only the adopted and superseded SmolLM2 edits.
- **Decision**: Quantized `train-run16b-F16.gguf` to Q4_K_M (940 MB) with `llama-quantize.exe ... Q4_K_M 4`. Paired both arms on two fresh seeds: reasoning 18/30 vs 18/30 and bugfix 30/30 vs 30/30, McNemar p=1.000 on both seeds; `stats compare` gates pass with zero delta. Throughput rose from 15.965 to 41.198 tok/s; `bench compare` logged speed_ratio 1.625, qualityPerSec 9.579 -> 24.719, verdict Adopt.
- **Consequences**: G-003 decided on speed because quality was equal. This does NOT replace the adopted SmolLM2 weight edit (ADR-033): it is a separate, measured speed improvement on a different model, and the F16 model is much slower in absolute terms than SmolLM2 Q8_0. The distinction from ADR-026 is the source precision: quantizing from F16 with k-quant mixtures preserves quality, while hand-converting an already-quantized Q8_0 file to Q4_0 did not.

### ADR-036: Row edit before Q4_K_M quantization gives no gain
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: ADR-033 adopted a row edit on the 135M Q8_0 model and ADR-035 adopted Q4_K_M quantization of the F16 fine-tune. The obvious combination was to edit the F16 tensors (dtype 1, supported by anvil) and then quantize to Q4_K_M.
- **Decision**: Zeroed rows 72-95 of `blk.0.ffn_down.weight` in `train-run16b-F16.gguf` with two sequential 16-row edits (the 16-index cap forced chaining), with zero requantization error, then quantized to Q4_K_M. Paired both arms on two fresh seeds: reasoning +1 then -1 item (p=1.0 both), bugfix and public-code unchanged (p=1.0). Throughput moved 34.1 -> 37.0 then 40.3 -> 34.9 tok/s, i.e. no consistent speed effect.
- **Consequences**: No candidate adopted. The two accepted improvements remain separate: `runs/adopted-r72-95.gguf` for quality on the small model, and `runs/train16b-q4km.gguf` for speed at equal quality on the fine-tune. The edit that works on SmolLM2 does not transfer to the larger fine-tune, even when applied before quantization.

### ADR-037: Requantizing the adopted Q8_0 edit to Q4_K_M is rejected
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: ADR-035 adopted Q4_K_M quantization from F16 for speed. The cheapest way to combine it with the adopted SmolLM2 weight edit would be to requantize the edited Q8_0 file directly with `llama-quantize --allow-requantize`.
- **Decision**: Requantized `runs/adopted-r72-95.gguf` (138 MB) to Q4_K_M (101 MB) and paired it against the Q8_0 edit on two fresh seeds. Public-code stayed 30/30 (p=1.0) and calibrated reasoning stayed 49/100 then 45 -> 43/100 (p=0.774), but calibrated context collapsed from 100/100 to 29/100 and from 98/100 to 25/100 (delta -71 to -73pp, McNemar p=0.000000). Gate rejected; no adoption.
- **Consequences**: The rule is now consistent across ADR-026 and ADR-035: precision reduction must start from F16/F32 source, not from an already-quantized file. The two accepted improvements stay separate â€” the Q8_0 weight edit for quality and the F16-sourced Q4_K_M fine-tune for speed.

### ADR-038: F16-sourced Q4_K_M on SmolLM2 is rejected for reasoning loss
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: ADR-035 adopted Q4_K_M from F16 on the larger train-run16b fine-tune. ADR-037 rejected Q8_0-sourced Q4_K_M on SmolLM2. The remaining combination was the correct F16-sourced Q4_K_M on SmolLM2 with the rows 72-95 edit applied before quantization.
- **Decision**: Edited `SmolLM2-135M-Instruct-F16.gguf` (zero precision loss), quantized to Q4_K_M (100.6 MB), and paired against the adopted Q8_0 edit on two fresh seeds. Public-code stayed 30/30 (p=1.0), calibrated context fell only 2-4pp (p=0.29/0.63), but calibrated reasoning collapsed from 47/100 to 30/100 and from 49/100 to 28/100 (delta -17 to -21pp, McNemar p=0.000488 / 0.000104). Gate rejected; no adoption.
- **Consequences**: Q4_K_M is safe on the larger fine-tune but not on this 135M model even when quantized from F16. The accepted set is unchanged: the Q8_0 weight edit for quality on SmolLM2, and the F16-sourced Q4_K_M fine-tune for speed on train-run16b. Precision and model-size interactions are model-specific and must be measured, not assumed.

### ADR-039: Pooled sweep command with an explicit quality-first verdict
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: Every wave repeated the same manual sequence: pair reports per category, run McNemar, then decide by G-003. `stats compare` produced per-category gates but no combined verdict, and refused categories with fewer than 30 items, which made whole-exam decisions awkward.
- **Decision**: Add pure `stats::sweep` and `anvil stats sweep --before <f> --after <f>`. It pairs items by id, scores categories with at least 30 paired items, reports skipped underpowered categories, pools discordant pairs across them for one exact McNemar p, and emits a `Verdict`: Reject on a significant decline (pooled or Holm-corrected per category), Adopt on a significant gain, Tradeoff when quality is equal so speed decides.
- **Consequences**: Four failing-first tests pin all three verdicts and the skip behavior. CLI smoke on the 11-category adopted comparison: `verdict Adopt, pooled_p 0.000002, skipped_categories 0`. 83 tests pass. Future waves can let one command apply the project's decision rule instead of re-deriving it by hand.

### ADR-040: Q5_K_M from F16 is rejected â€” full sweep is mandatory
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: ADR-038 rejected Q4_K_M on SmolLM2 for reasoning loss. Q5_K_M (107 MB) and Q6_K (132 MB) were quantized from the F16 source with the rows 72-95 edit. On three surfaces (public-code, calibrated reasoning, context) Q5 matched the adopted Q8 model on two fresh seeds (public-code 30/30, reasoning ~equal, context 98-100/100) while running 10-16% faster (240 -> 270 tok/s). `stats sweep` returned Tradeoff on both seeds, which by G-003 means speed decides.
- **Decision**: Before adopting, ran the full 11-family sweep against the original base. Q5 regressed generated bugfix-long from 30/30 to 0/30 (delta -100pp, McNemar p=0.000000) and comprehension from 30/30 to 25/30 (p=0.0625). Gate rejected; no adoption. Q6 showed the same three-surface pattern but was slower than Q5 and was not promoted.
- **Consequences**: Precision changes must be validated on the complete family sweep, not just the surfaces where a gain is expected â€” a three-surface Tradeoff is not sufficient evidence. The accepted set is unchanged. The full sweep is now the required last gate before any adoption, and `stats sweep` is the command that applies it.

### ADR-041: Sweep completeness is explicit and enforceable
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: ADR-040 made the full family sweep mandatory before adoption, but `stats sweep` still returned a verdict when categories were skipped â€” a caller could quote `Adopt` from a partial sweep. While adding the flag, a CLI smoke test exposed that `flag()` cannot detect a bare boolean option (it expects a following value), so `--require-complete` was silently ignored.
- **Decision**: `SweepResult` now carries `complete` (false when any category was skipped), the CLI prints it, and `stats sweep --require-complete` exits non-zero with a `Why:`/Fix message on a partial sweep. The bare flag is detected with an explicit presence check, not `flag()`. Two failing-first tests pin the field and the CLI gate.
- **Consequences**: A partial 6-category sweep now prints `{"verdict":"Tradeoff","complete":false,"skipped_categories":6}` without `--require-complete`, and exits 2 with the refusal when it is set; a complete 3-category sweep still returns `Adopt` with `complete:true`. 85 tests pass. Adoption gates can now require a complete sweep mechanically.

### ADR-042: Scale edit on rows 96-111 rejected by the complete sweep
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: After ADR-040/041 made the complete sweep mandatory, the next untested candidate was the adopted edit plus a 0.25 scale on rows 96-111 of `blk.0.ffn_down.weight` â€” rows the adopted edit leaves untouched.
- **Decision**: Paired both arms on all 11 generated families (330 items each, seed 913560, validated grader) and ran `stats sweep --require-complete`. The gate passed completeness (`complete:true`, `skipped_categories:0`) and returned `Tradeoff` with pooled p=0.125: public-code fell 30/30 -> 28/30 (Holm p=1.0), bugfix-repo and code-repo each -1 item, all other families unchanged. Throughput did not improve consistently (e.g. public-code 212.6 -> 211.9 tok/s), so G-003's speed tiebreak rejects the candidate.
- **Consequences**: No adoption; `runs/adopted-r72-95.gguf` remains the quality model. This is the first wave decided entirely by the mechanical full-sweep gate, confirming that `--require-complete` and the pooled verdict work on real data.

### ADR-043: One final verdict applies quality first, then speed
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: The user restated the priority as "first quality then speed". `stats sweep` produced a quality verdict and `bench compare` produced a speed ratio, but no single command combined them in G-003 order; a reader could mistake a `Tradeoff` for a rejection or adopt on speed when quality had regressed.
- **Decision**: Add pure `stats::final_verdict(quality, speed_ratio)`: Adopt stays Adopt even when slower, Reject stays Reject even when faster, and only Tradeoff is resolved by speed (faster -> Adopt, otherwise Tradeoff). `stats sweep --speed-ratio <f>` prints both `quality_verdict` and the combined `verdict`. A failing-first test pins all four cases.
- **Consequences**: The decision order is now explicit in one function and in the CLI output. 86 tests pass. The full frozen-exam comparison is running in the background with the validated grader; its result will be judged through this rule.

### ADR-044: Frozen exam on the current adopted model gives no quality signal
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: Earlier frozen-exam comparisons used superseded edits. The current adopted model (`runs/adopted-r72-95.gguf`) had never been graded on all 282 items with the corrected grader.
- **Decision**: Ran both arms with 16384-token context and `--grader node probes/grade_checks.mjs`: base 14/286, adopted 14/286, with 7 vs 2 context-overflow/timeout failures scored zero. `stats sweep --require-complete` correctly refused the verdict (`exit 2`) because 8 of 11 categories have fewer than 30 items; only code, code-comprehension and recall were powered and all three had zero delta. A pooled item-level McNemar over all 282 paired outcomes gave before_only=3, after_only=3, p=1.000000, throughput 196.0 -> 181.1 tok/s.
- **Consequences**: No adoption from this surface, and no claim of a frozen-exam gain for the current edit. The generated 30-item families remain the only admissible adoption gate; the frozen exam is useful as a coverage check but cannot pass `--require-complete`. The refusal is the designed behavior, not a failure.

### ADR-045: Adding ffn_up zeros to the adopted model rejected by quality-first gate
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: The adopted edit zeros `blk.0.ffn_down` rows 72-95. An untested candidate added zeros to the same rows of `blk.0.ffn_up`, chained in two edits to respect the 16-index cap, with zero requantization error.
- **Decision**: Paired both arms on all 11 generated families (330 items each, seed 913570, validated grader) and ran `stats sweep --require-complete --speed-ratio 0.991`. The gate passed completeness and returned `quality_verdict Reject` with pooled p=0.000002: coding collapsed by 86.7pp (Holm p=0.000000) and public-code fell 16.7pp. The combined `verdict` stayed Reject; the slightly lower speed could not rescue it.
- **Consequences**: No adoption; `runs/adopted-r72-95.gguf` remains the quality model. This was the first real use of ADR-043's combined verdict: a Reject quality verdict stayed Reject even with a speed ratio present, confirming quality-before-speed on actual data.

### ADR-046: Third zeroed tensor (ffn_gate) also collapses coding
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: After ADR-045 rejected ffn_up zeros, the remaining untested FFN tensor was `blk.0.ffn_gate`, zeroed at the same rows 72-95 on top of the adopted edit.
- **Decision**: Paired both arms across all 11 generated families (330 items each, seed 913580, validated grader) and ran `stats sweep --require-complete --speed-ratio 0.992`. Completeness passed; `quality_verdict Reject`, pooled p=0.000003: coding fell 100pp (Holm p=0.000000), public-code -16.7pp, while bugfix-repo and code-repo each gained 10pp (Holm p=1.0). Combined verdict Reject. No adoption.
- **Consequences**: A clear pattern across ADR-023/045/046: zeroing rows of `ffn_down` at 72-95 is the only edit that improves quality, while zeroing the paired `ffn_up` or `ffn_gate` rows destroys code generation. The FFN down projection at these rows is the sensitive, productive surface; the gate and up projections are not. `runs/adopted-r72-95.gguf` remains the adopted model.

### ADR-047: Scale 0.25 at rows 72-95 beats base but loses to the adopted edit
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: Tested a gentler alternative to the adopted edit: scaling (not zeroing) `blk.0.ffn_down` rows 72-95 to 0.25 from the base model. The wave exposed a real generator bug: `itemgen.rs` computed `a + b - c` with `c` up to 20, which underflowed for small sums and panicked on some seeds. Fixed by bounding `c` to `a + b` and adding a failing-first test over 200 seeds.
- **Decision**: With the fixed generator, the scale candidate passed the full 11-family gate against base on two seeds: `quality_verdict Adopt`, pooled p=0.002350, public-code +43.3pp (Holm p=0.026), no regressions, complete:true. However, adoption means beating the incumbent, and a direct head-to-head gave public-code 19/30 (scale) versus 30/30 (adopted), with all other families equal. The candidate is worse than the adopted zero edit.
- **Consequences**: No adoption; `runs/adopted-r72-95.gguf` stays. Two lasting results: the generator can no longer panic on valid seeds (87 tests pass), and the decision rule is explicit that a candidate must beat the incumbent, not merely beat base. Full zeroing at rows 72-95 remains the best edit found.

### ADR-048: Adopt rows 144-159 zeroed on top of the incumbent
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: Rows 144-159 of `blk.0.ffn_down.weight` were the last untested range at the productive tensor. The candidate adds a single 16-row zero to `runs/adopted-r72-95.gguf`, so the baseline arm is the incumbent itself.
- **Decision**: Paired both arms across all 11 generated families on three seeds â€” 913600 and 913601 as tuning seeds, then a fresh unseen 913650 (G-004) chosen after seeing the gains. `stats sweep --require-complete --speed-ratio 0.959` returned Adopt on all three with complete:true and no skipped categories: pooled p=0.001514, 0.000076 and 0.003418. The gain came from bugfix-repo and code-repo (+9 items each on seed 913601, Holm p=0.043), with no significant decline anywhere (public-code -1 item, Holm p=1.0). Because the baseline is the incumbent, this is a genuine head-to-head improvement, not a win over base.
- **Consequences**: `runs/adopt-plus-r144.gguf` becomes the adopted model. `bench compare` logged tok/s 215.955 -> 219.159 on coding with a 4% slower median item time, which quality-first accepts because quality improved. The gain is narrow (two near-zero families) but replicated on a fresh seed with a significant pooled result; no broad quality claim is made. 87 tests pass.

### ADR-049: Rows 160-175 reverse the 144-159 gain; quality-first rejects a faster model
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: After ADR-048 adopted zeroing rows 144-159, the next natural candidate stacked a zero on rows 160-175 of the same tensor.
- **Decision**: Paired the incumbent (`runs/adopt-plus-r144.gguf`) against the stacked candidate across all 11 generated families (seed 913610, validated grader) and ran `stats sweep --require-complete --speed-ratio 1.012`. Completeness passed; `quality_verdict Reject`, pooled p=0.000076: bugfix-repo and code-repo each fell 30pp (Holm p=0.043) â€” exactly the families ADR-048 had improved. Public-code rose 3.3pp (Holm p=1.0). The combined verdict stayed Reject despite a 1.2% speedup.
- **Consequences**: No adoption; `runs/adopt-plus-r144.gguf` stays. Two lessons: the beneficial effect is specific to rows 144-159, not a general "more zeroed rows is better" trend, and G-003's quality-first order was exercised on a genuinely faster candidate â€” a speed win does not rescue a significant regression.

### ADR-050: Rows 32-47 zeroed also erodes the incumbent gains
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: After ADR-049 showed rows 160-175 reverse the 144-159 gain, the next untested range was rows 32-47 of `blk.0.ffn_down.weight`, stacked on the incumbent.
- **Decision**: Paired incumbent against candidate over all 11 generated families (seed 913620, validated grader) with `stats sweep --require-complete --speed-ratio 1.023`. Completeness passed; `quality_verdict Reject`, pooled p=0.020062: bugfix-repo and code-repo each fell 23.3pp (Holm p=1.0 individually, but significant pooled), all other families unchanged. The 2.3% speedup did not change the combined Reject verdict.
- **Consequences**: No adoption; `runs/adopt-plus-r144.gguf` stays. Together with ADR-049 this establishes that the beneficial edits are narrow and position-specific: adding zeros at other ranges of the same tensor degrades the small gains already won. The full 11-family gate continues to catch regressions that a subset check would miss.

### ADR-051: Noise-level speedups cannot trigger adoption; layer-1 edit not adopted
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: Stacking zeroed rows 72-95 of `blk.1.ffn_down.weight` on the incumbent produced an equal-quality result (pooled p=0.089531, quality_verdict Tradeoff) with speed_ratio 1.004 â€” a 0.4% difference. The existing `final_verdict` adopted on any ratio above 1.0, so the combined verdict said Adopt for what is plainly measurement noise.
- **Decision**: Added `MIN_SPEED_RATIO_TO_ADOPT = 1.05` to the pure rule: at equal quality, only a speedup of at least 5% justifies adoption. A failing-first test pins both the noise case (1.004 -> Tradeoff) and a real gain (1.06 -> Adopt). Re-ran the layer-1 wave with the corrected binary: verdict Tradeoff, so no adoption.
- **Consequences**: `runs/adopt-plus-r144.gguf` stays. This closes a gate-gaming hole: previously a 0.4% fluctuation could replace a model with no evidence of improvement. 87 tests pass.

### ADR-052: Calibrated-surface verification of the r144 incumbent
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: ADR-048 adopted the stacked rows 144-159 edit using only the 11 generated families. ADR-032 had previously shown that generated families can miss regressions visible on calibrated surfaces, so the incumbent needed verification there before further waves.
- **Decision**: Paired base against `runs/adopt-plus-r144.gguf` on the five calibrated families (30 items each) over two seeds 913640/913641 with the validated grader and `stats sweep --require-complete`. Both seeds: `complete:true`, no skipped families, `quality_verdict Tradeoff`, pooled p=0.625. Reasoning improved 12->14 and 10->12 items; context, comprehension, recall and bugfix were unchanged.
- **Consequences**: No hidden regression; the ADR-048 adoption stands and is now supported on generated and calibrated surfaces. The reasoning gain is small and not significant on its own, so it is recorded as directional only. This check is added to the adoption checklist: after a generated-family sweep, verify the calibrated surfaces too.

### ADR-053: OS-drawn seeds fix seed selection, but do not by themselves fix overfitting
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: The user asked whether test selection is randomized. Honest answer: it was not â€” item generation is a deterministic LCG and every seed had been chosen and printed by the same agent doing the analysis, so G-004's "seed never shown to the analyst" was not met. The deeper question was whether randomization even prevents overfitting.
- **Decision**: Added `os_random_u64()` at the shell edge (`RtlGenRandom` on Windows, `/dev/urandom` on Unix), an `anvil random-seed` command, and `probe-exam --generate --random-seed`, which draws the seed at run time and records it in the report for reproducibility. Two failing-first CLI tests pin that draws vary and that the report carries the seed.
- **Consequences**: Seed selection is no longer analyst-chosen, which closes one overfitting channel. But this does NOT eliminate overfitting: the generator still emits a fixed family of templates (only numbers vary), so repeated draws cannot create genuinely new task families, and the same agent still observes every result. The real guards remain: multiple independent item surfaces (generated families, calibrated items, frozen ModelDuck exam, 46 extra items), the mandatory full 11-family sweep, fresh seeds, and narrow claims limited to measured families. 89 tests pass.

### ADR-054: Statistical exam design; curated exam foundation
- **Date**: 2026-11-23
- **Status**: Accepted
- **Context**: The user asked for a statistical analysis of how many exam items are needed and what success rate to target, before authoring high-quality tests.
- **Decision**: Computed exact power tables (`reports/reforge/exam_power_analysis.py`, `exam_design_numbers.py`). Diagnosis: the existing generated exam has 6/11 families at 0% and 5/11 at 100% â€” no discriminating power; a 30-item family has a Wilson CI of Â±16.8%. Designed target in `docs/EXAM_DESIGN.md`: **363 curated items (11 x 33), each calibrated to 40-60% baseline pass**, giving ~85% power for a 10pp pooled gain. Authored `exam/curated-v1.json` (363 items) with a failing-first well-formed test. Piloting on both the 135M incumbent and the stronger train-run16a showed most authored families still at ceiling â€” the templates are too easy for instruction models â€” with reasoning the one in-band family (48.5% on the small model).
- **Consequences**: Grader bugs found and fixed during piloting: direct-key `jsTests` nesting, and probe max_tokens raised 48->160 so code answers are not truncated. The exam foundation and the analysis are committed; item difficulty calibration continues. No adoption claim is made from the curated exam until families are in band.

### ADR-055: Calibrated curated exam v2 â€” most families now in the informative band
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: ADR-054's first curated exam had most families at ceiling. A systematic calibration pipeline was needed: a graded candidate pool, measured difficulty per tier, then selection of tiers whose measured pass rate is near 50%.
- **Decision**: Built `exam/candidate-pool.json` (590 items across graded tiers), measured every item in two passes against the incumbent, and selected near-50% tiers into `exam/curated-v2.json` (200 items). Verification run: 109/200 overall, with bugfix 53%, comprehension 50%, context 50%, recall 55%, public-code 63%, reasoning 38% â€” most families now in or near the 40-60% design band (previously 0% or 100%). Families still needing harder/easier tiers: code-long 13%, coding 25%, code-repo 96%.
- **Consequences**: The exam can now discriminate edits on 6+ families instead of none. Sizes are below the 33/family target for some families, so pooled power for a 10pp gain is below the 85% design goal; the exam is committed as a calibration foundation and more tiers are needed to reach full size. 92 tests pass.

### ADR-056: 216-item calibrated exam discriminates the adopted edit
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: ADR-055 produced a calibrated exam but with uneven family sizes. More tiers were authored and measured; tier aggregates were used to build a 216-item exam, and an honest power estimate was computed from measured family pass rates.
- **Decision**: Built `exam/curated-v2.json` from the best-measured tier per family (216 items). Pooled power estimate: mean discordance 43.9%, n_dâ‰ˆ94, giving 92% power for a 15pp gain and 60% for 10pp. Ran the exam on base vs adopted edit: base 97/216 (44.9%) vs edit 112/216 (51.9%); item-level before_only=20, after_only=35, discordant=55, pooled McNemar p=0.058064; throughput 162.8 -> 174.2 tok/s. `stats sweep --require-complete` correctly refused a verdict because 10 families have <30 items.
- **Consequences**: The curated exam now shows a directional quality gain (+7pp, p=0.058) where the old exam showed zero â€” the calibration worked. It is not yet a passing gate (family sizes below the power floor, p just above 0.05), so no adoption decision rests on it; it is a tuning surface. Next: expand each family to 33 items to make it a valid gate and re-measure. 92 tests pass.

### ADR-057: Decision analysis â€” more tests are needed
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: The user asked directly whether more tests are needed. Computed current vs target power from the calibrated exam's measured item rates.
- **Decision**: Current exam: 216 items, 10 of 11 families below the 30-item floor, mean discordance 43.9%, n_dâ‰ˆ94. Power: 60% for a 10pp gain, 92% for 15pp. Target 33/family (363 items, n_dâ‰ˆ159): 80% for 10pp, 99% for 15pp. The observed effect of the adopted edit on this exam is +6.9pp (p=0.058); power to detect that size is only 34% now and 47% even at target.
- **Consequences**: More tests are needed for two independent reasons: (1) the complete gate refuses because 10 families are under 30 items; (2) even at 33/family, a ~7pp effect needs a larger n_d than this exam provides â€” detecting effects that small may require more items per family or accepting larger effects as the detection target. The immediate action is expanding each family to 33 items; a 7pp-effect detector would need a separate power calculation.

### ADR-058: Full 1189-item exam written and analyzed
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: The user asked to write quality tests for each category (>=100 each), then analyze them.
- **Decision**: Authored `exam/curated-v3.json` with **1189 items** across 11 categories (105-130 per category), each with diverse task patterns and authored checks. A failing-first test (`tests/full_exam.rs`) pins >=100 per category. Piloted all 1189 items against the incumbent with the validated grader and analyzed with `analyze_full_exam.py`.
- **Results**: overall 626/1189 (52.7% mean per-category). In-band (40-60%): coding 51.4%, comprehension 56.9%, context 54.3%, code-repo 58.1%. Floor: reasoning 28.1%, bugfix-long 36.2%, code-long 22.9%, public-code 23.8%. Ceiling: bugfix 74.3%, bugfix-repo 97.1%, recall 77.1%. Mean discordance 39.5%, pooled n_dâ‰ˆ469: **76% power for a 5pp gain, 100% for 10pp** â€” the exam has strong pooled power. Pattern analysis identified exact tasks that are 0% (sign, countdown, product, sumrange) and 100% (max, mul, rev, negation, needle) for targeted rebalancing.
- **Consequences**: The exam is a usable tuning surface with excellent pooled power, but 4 families are at floor and 3 at ceiling, so `stats sweep --require-complete` still cannot gate on family balance. Next: rebalance those 7 families by replacing extreme patterns with intermediate ones, keeping >=100 each.

### ADR-059: Authoring bug caught â€” validate answer keys independently
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: Rebalancing pilots showed `reasoning percent` at 0% while the earlier v3 pilot had it at 40%. Investigation found the newly authored rebalance items encoded a wrong answer key: "What is 20% of 20?" had check `40` instead of `4` (formula used `a*b*10` instead of `a*b`). The model was correct; the answer key was wrong, so the pilot would have measured the authoring bug as model failure.
- **Decision**: Wrote an independent validator (`validate_answer_keys.py` and a failing-first Rust test `tests/answer_keys.rs`) that re-derives each deterministic reasoning answer from the prompt text and compares it to the authored check. Fixed the percent formula. Validation: v3 84/84 correct, rebalance 50/50 correct after the fix.
- **Consequences**: A new defect class is now guarded: an authored exam can no longer silently encode wrong answers. All difficulty analysis must be preceded by answer-key validation. 94 tests pass.

### ADR-060: Exam v4 finalized at 1239 items; binary capability cliff documented
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: After ADR-058/059, rebalancing candidates were authored and piloted with validated keys to push floor/ceiling families into band.
- **Decision**: Built `exam/curated-v4.json` (1239 items, all >=100 per category) by adding validated in-band patterns (reasoning percent 52%, recall long 56%) to v3. Re-pilot: overall 653/1239 (52.7%); in-band families coding 51%, comprehension 57%, context 54%, code-repo 58%; floor reasoning 32%, bugfix-long 36%, code-long 23%, public-code 24%; ceiling bugfix 74%, bugfix-repo 97%, recall 73%. A binary cliff is documented: the 135M model solves most explicit intermediate code tasks at 0% or 100%, so few authored items land in 40-60% for those families.
- **Consequences**: The exam is complete and validated (answer keys checked, 94 tests pass) with strong pooled power but an uneven family distribution inherent to this model. It serves as a tuning surface; further family rebalancing needs either a stronger model or fundamentally different item types. Focus now returns to model improvements.

### ADR-061: Calibrated exam challenges the adopted edit
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: With exam v4 providing >=100 items per family, the complete gate could finally run on a broad authored surface. The adopted edit (`runs/adopt-plus-r144.gguf`) was compared against the unedited base on the three floor families.
- **Decision**: On v4's calibrated items, base vs adopted: reasoning 47/139 -> 45/139, public-code 32/105 -> 25/105, code-long 31/105 -> 24/105. Merged 349-item `stats sweep --require-complete` returned `verdict Reject`, `quality_verdict Reject`, pooled p=0.040224, complete:true. Results were identical across two runs (temperature-0 deterministic), so this is not sampling noise.
- **Consequences**: This contradicts the generated-family evidence that led to adoption (ADR-048). Two explanations are possible: the v4 items were calibrated on the adopted model (a selection confound that should, if anything, favor it), or the earlier gains were specific to the generated templates and do not transfer to authored tasks. A full 11-family gate is running to decide. No rollback yet until that completes; this is recorded as a genuine conflict between two measurement surfaces, not a settled verdict.

### ADR-062: Full 11-family gate on calibrated exam â€” Tradeoff, not Reject
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: ADR-061 reported a Reject based on a 3-family subset (reasoning, public-code, code-long). A background server (port 8234) had died mid-run, and a 3-family subset is not the full gate. The complete 11-family run was finished with both servers verified live.
- **Decision**: Ran all 11 families of `curated-v4.json` (1239 items each arm) comparing base against the adopted edit. Full `stats sweep --require-complete`: `verdict Tradeoff`, `quality_verdict Tradeoff`, pooled p=0.169676, complete:true, no skipped families. Mixed significant per-family effects: comprehension +38.5pp (Holm p=0.000000) and bugfix-repo +16.2pp (p=0.000763) favor the edit; code-repo -12.4pp (p=0.065) is the largest decline but not significant after Holm. All other families within noise.
- **Consequences**: ADR-061's Reject is superseded â€” it was an artifact of a subset plus a dead server. The honest conclusion is that the adopted edit's gains are real but family-specific, not uniform: large comprehension/repo gains with a possible code-repo cost. This confirms that small-subset verdicts cannot be trusted and that the full gate is mandatory. No new adoption or rollback; the incumbent stays, with this balanced evidence recorded.

### ADR-063: Layer-1 rows 144-159 candidate rejected on calibrated exam
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: After ADR-062 showed the incumbent's gains are family-specific (comprehension +38pp, code-repo -12pp), a candidate was sought that keeps comprehension while fixing code-repo. Zeroing rows 144-159 of `blk.1.ffn_down` (the incumbent zeros the same rows on layer 0) was untested.
- **Decision**: On the four decisive calibrated families, incumbent vs candidate: comprehension 74 vs 67, code-repo 61 vs 67, bugfix-repo 102 vs 88, public-code 25 vs 28. The candidate gains code-repo (+6) and public-code (+3) but loses bugfix-repo (-14) and comprehension (-7) â€” a net quality regression with no speed advantage. Not adopted; a subset probe is sufficient here because the losses are large and in the incumbent's strongest families.
- **Consequences**: `runs/adopt-plus-r144.gguf` stays. The layer-1 edit does not decouple comprehension from code-repo. 94 tests pass.

### ADR-064: Infrastructure lesson â€” detached servers for long gates
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: Multiple full-gate attempts produced corrupted data because `llama-server.exe` was launched as a foreground background shell with a 1-2 hour timeout; when the shell timed out, the server died mid-probe and subsequent items scored zero with connection errors, which the gate counted as model failures.
- **Decision**: Launch inference servers as detached processes via `Start-Process -WindowStyle Hidden` so they are not tied to a shell timeout. Verify health on both ports before every gate. A gate whose candidate server dies partway must be discarded, not interpreted.
- **Consequences**: Gate3 (base vs rows-48-only candidate) is running on detached servers to get trustworthy data. Several earlier candidate comparisons that showed apparent regressions (l1b, gate2 partial) were confounded by dead servers and must not be used for adoption decisions.

### ADR-065: Rows-48-only candidate rejected on the full calibrated gate
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: After ADR-062 showed the incumbent has a large comprehension gain but a code-repo cost, a lighter candidate (rows 48-95 only, without the 144-159 edit) was tested on a full 11-family gate with detached servers so no data was lost.
- **Decision**: Full gate on `curated-v4.json` (1239 items each arm), base vs rows-48-only: `verdict Reject`, pooled p=0.002345, complete:true. Comprehension +21.5pp (Holm p=0.000001) but bugfix-long collapsed -37.1pp (Holm p=0.000000); several other families declined. The 144-159 rows in the incumbent are protective for bugfix-long, so removing them is a net loss.
- **Consequences**: `runs/adopt-plus-r144.gguf` remains the adopted model. Combined with ADR-063 (layer-1 variant) and ADR-062 (full gate Tradeoff), three alternatives have now been rejected on calibrated evidence; the incumbent is the best validated configuration.

### ADR-066: Single-command `anvil gate` closes the recurring process failures
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: `reports/reforge/behavior_analysis.md` identified four recurring failures: corrupted gate data from dead servers interpreted as results (ADR-061/064), wrong answer keys measured as model failure (ADR-059), port mix-ups from overlapping background jobs, and a proliferation of ad-hoc merge scripts.
- **Decision**: Added pure `gate::evaluate` (4 failing-first tests) and the `anvil gate --exams <dir> --before <cmd> --after <cmd>` command. It owns both arms and the verdict in one process, refuses any report with `failed_probes > 0`, requires equal coverage and paired ids, and applies the quality-first sweep. No manual merge step remains.
- **Consequences**: Smoke verification: with no server configured the gate refused with "probe failures found (before 2, after 2)" â€” exactly the guard that would have prevented ADR-061's false Reject. With a live server it returned a complete verdict and honestly reported `complete:false` for the 2-item smoke exam. 98 tests pass.

### ADR-067: Gate refuses exams with invalid answer keys (code + numeric)
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: ADR-066's behavior analysis listed an unfinished item: extend independent key validation to code/jsTests patterns and have `anvil gate` refuse an exam whose keys fail validation.
- **Decision**: Added pure `answerkey::validate_exam` with 4 failing-first tests covering wrong numeric keys, wrong code keys, missing entries, and a well-formed exam. It re-derives reasoning answers from prompt text and simple explicit code formulas from the prompt plus case args, checks jsTests entry presence and case shape, and returns the first error with Why/Fix. `anvil gate` now calls it on every exam file before probing.
- **Consequences**: Smoke verification: a bad-key exam ("20% of 20" keyed 40) is refused with `Why: answer key wrong ... key 40, independent derivation 4`, exit 2, before any model is probed. The gate can no longer measure a model against a wrong key. 102 tests pass.

### ADR-068: Gate reports the failing item and reason
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: A full gate was refused with `probe failures found (before 0, after 1)` but no indication which item failed or why, so a single transient connection error cost a 40-minute run with no diagnosis.
- **Decision**: The gate now prints `Why: gate probe failed for <id> on arm <cmd>: <reason>` to stderr as each failure occurs. The refusal message and the pure `ProbeReport` contract are unchanged; only edge diagnostics improved.
- **Consequences**: A failure is attributable to a specific item and cause (timeout, connection reset, etc.) immediately. This closes the last diagnostic gap in the single-command gate. 102 tests pass.

### ADR-069: First full candidate gate via single-command `anvil gate`
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: ADR-066/067/068 built and hardened `anvil gate`. The first full candidate decision using it was rows 200-215 of `blk.0.ffn_down` zeroed on top of the incumbent, with two detached servers.
- **Decision**: `anvil gate --exams exam/v4-split --before <incumbent> --after <candidate> --grader ...` probed all 1239 items on both arms in one process and returned `verdict Reject, complete:true, pooled_p 0.872441, skipped_categories:0`. No significant quality difference means the extra edit adds nothing; the incumbent stays.
- **Consequences**: The single-command gate works end-to-end on a real model decision: it validated all exam keys, probed both arms, refused nothing (zero failed probes), and emitted one honest verdict. No manual merge, port juggling, or partial data. 102 tests pass.

### ADR-070: Answer-key validation fails closed on unrecognized check shapes
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: Reviewing `answerkey::validate_exam` showed a fail-open gap: a check with no recognized key (typo, unsupported type, or empty object) was silently skipped, so the grader would score it zero and the gate would report that as a model failure.
- **Decision**: Added `DECLARED_KEYS` and reject any check that declares none of the nine types anvil implements. Three failing-first tests pin the two rejection cases and acceptance of all declared types. Full suite: 105 tests pass; gate smoke still accepts a valid exam.
- **Consequences**: An exam with a malformed check can no longer reach the model. This completes the fail-closed property of the gate: bad keys, failed probes, coverage mismatch, unpaired ids, and now unrecognized checks are all refused before a verdict.

### ADR-071: Partial-scale variant rejected by the full gate
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: Screening on four families suggested scale-0.25 on rows 72-95 (plus scale-0.25 on 144-159) might keep comprehension while fixing code-repo and public-code. A full 11-family `anvil gate` was run against the incumbent.
- **Decision**: `anvil gate --exams exam/v4-split --before <incumbent> --after <scale-0.25>` returned `verdict Reject, complete:true, pooled_p 0.806596, skipped_categories:0, items:1239`. The screening gains did not survive the full family set; no significant improvement over the incumbent. Not adopted.
- **Consequences**: `runs/adopt-plus-r144.gguf` stays. This is the second candidate (after rows 200-215 in ADR-069) decided by the single-command gate, and it again shows why subset screening is not sufficient for adoption. 105 tests pass.

### ADR-072: Gate reports every category delta without weakening significance
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: The single-command gate returned only a pooled verdict and skipped count, so a Reject or Tradeoff could not be explained by family. Underpowered categories disappeared from the report even though their raw counts are useful diagnostics.
- **Decision**: Add a descriptive CategoryDelta DTO and carry raw n/before/after/delta_pp for every paired category through SweepResult and GateResult. The gate JSON now emits a categories array. Keep the 30-item significance floor unchanged: underpowered rows remain visible but are excluded from McNemar/Holm scoring and the verdict. Share one exact-coverage pairing validator between sweep and analyze.
- **Consequences**: Gate reports are explainable without rerunning, smoke and partial exams retain diagnostic counts, and no underpowered family can influence adoption. Failing-first core and CLI tests pin the shape; the full suite passes 107 tests.

### ADR-073: Factorized scale hybrids rejected; incumbent stays
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: The scale-0.5 candidate confounded partial scaling of rows 72-95 with weakening the protective rows 144-159. Two hybrids isolated those blocks and were screened on fixed v4 families with live detached servers and zero failed probes.
- **Decision**: Hybrid A (72-95 scale 0.5, 144-159 zero) returned Reject, pooled p=0.028627: code-repo +7.6pp and public-code +6.7pp, but comprehension -17.7pp and bugfix-repo -11.4pp. Hybrid B (72-95 zero, 144-159 scale 0.5) returned Reject, pooled p=0.076369: code-repo +5.7pp and public-code +3.8pp, but comprehension -10.0pp, bugfix-repo -10.5pp and bugfix-long -1.9pp. Interleaved speed samples favored A by 1.075x and B by 1.468x, but G-003 quality regression rejects regardless of speed. Neither advances to fresh-seed confirmation.
- **Consequences**: runs/adopt-plus-r144.gguf remains the incumbent. The row-block tradeoff is not separable by these scalar changes; future waves must try a different mechanism or row family. Both judged cycles are logged in runs/measurements.jsonl with spec-chain digests, screen-manifest hashes, per-category metrics, speed ratios and host context. Fixed v4 remains tuning evidence only.

### ADR-074: Rows 128-143 zero-edit rejected by five-family screen
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: After both factorized scale hybrids were rejected, the existing untested comb-spec.json zeroed rows 128-143 of blk.0.ffn_down on top of the incumbent.
- **Decision**: The five-family fixed-v4 screen returned Reject, pooled p=0.000003, complete:true, zero skipped and zero failed probes. Public-code improved +10.5pp, but comprehension fell -23.1pp, bugfix-repo -14.3pp, code-repo -6.7pp and bugfix-long -3.8pp. The interleaved speed sample was also slower (0.911x). Not adopted; no full gate or fresh confirmation is justified.
- **Consequences**: runs/adopt-plus-r144.gguf stays. The adjacent 128-143 block is actively harmful, narrowing future row-block searches. The judged cycle is logged with spec digest 9f9ebbd2fe7f7489, manifest hash, per-category metrics, speed ratio and host context.

### ADR-075: Column-scale edit rejected on five-family screen
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: All prior real-model waves edited rows. A bounded 0.5 scale on columns 0-15 of blk.0.ffn_down was applied to the incumbent to test the column path end-to-end.
- **Decision**: The five-family fixed-v4 screen returned Reject, pooled p=0.036343, complete:true, zero skipped and zero failed probes. Code-repo improved +6.7pp and public-code +1.9pp, but bugfix-long and bugfix-repo each fell -10.5pp and comprehension -3.1pp. The interleaved speed sample was slower (0.655x), and Q8 requantization error was 0.007874. Not adopted.
- **Consequences**: The incumbent stays. Column editing is now verified on a real GGUF, but this first block is net harmful; later column blocks remain exploratory. The judged cycle is logged with spec digest, manifest hash, precision, per-category metrics, speed ratio and host context.

### ADR-076: Columns 16-31 scale candidate advances to full gate
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: Following the rejected columns 0-15 block, the same 0.5 scale was applied to columns 16-31 of blk.0.ffn_down on top of the incumbent.
- **Decision**: The five-family fixed-v4 screen returned quality Tradeoff, pooled p=0.279956, complete:true, zero skipped and zero failed probes. Public-code improved +8.6pp, comprehension +3.1pp and code-repo +1.0pp; bugfix-repo fell -3.8pp and bugfix-long -1.9pp. An interleaved speed sample measured 513.3 -> 463.4 ms (1.108x), above the 5% noise floor. The candidate advances to the full 11-family gate; this screen is not adoption evidence.
- **Consequences**: The incumbent stays unless the full gate and fresh independent surfaces confirm improvement. The candidate is logged with spec digest 931122219b0dfc45, manifest hash, precision error 0.006275, per-category metrics, speed ratio and host context.

### ADR-077: Probe HTTP timeout is configurable inside the shell budget
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: The columns 16-31 full gate failed closed when two incumbent requests exceeded the adapter's hardcoded 120-second urllib timeout even though Anvil's shell budget was 300 seconds.
- **Decision**: Add ANVIL_HTTP_TIMEOUT_S with a 120-second default, accept only positive finite numbers, and fail with exit 2 plus a JSON error on invalid input. Long-gate wrappers set 290 seconds under a 300-second shell budget. A failing-first integration test pins default, configured, invalid and CLI fail-closed behavior.
- **Consequences**: Long prompts no longer fail prematurely inside the adapter, while the shell remains the outer bound. The full gate must be rerun from scratch; failed-probe output is never treated as quality evidence. The suite now has 108 tests.

### ADR-078: Columns 16-31 pass completeness but need fresh confirmation
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: The columns 16-31 candidate survived the five-family screen and was run on all 11 curated-v4 families with the hardened probe timeout.
- **Decision**: The full gate returned quality Tradeoff, pooled p=0.546713, complete:true, skipped_categories:0, items:1239 and zero failed probes. Public-code +8.6pp, code-long +7.6pp, comprehension +3.1pp and reasoning +2.2pp favored the candidate; context -8.6pp was the largest decline, but no family showed a significant regression. The interleaved speed sample remained 1.108x, so G-003 provisionally favors adoption on speed only. G-004 forbids adoption from this fixed exam: fresh OS-drawn generated and calibrated surfaces are required.
- **Consequences**: The incumbent stays pending fresh confirmation. The full gate is logged with all category deltas, spec digest, manifest hash, speed ratio and host context. A candidate that survives both independent fresh surfaces may replace the incumbent; otherwise the fixed-v4 gains are tuning-only.

### ADR-079: Columns 16-31 not adopted after fresh cross-surface check
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: The candidate passed fixed-v4 completeness and provisionally cleared the speed noise floor. G-004 required fresh OS-drawn generated and calibrated surfaces before adoption; seeds 12577306156738940757 and 15889461724001686447 were drawn before the confirmation results.
- **Decision**: Generated sweep: Adopt, pooled p=0.000024, driven by bugfix 0/30 -> 30/30; however bugfix-repo and code-repo each fell 6.7pp and broke the 5pp floor. Calibrated sweep: Tradeoff, pooled p=1.0, with no significant change and a slower median-of-category-medians speed ratio of 0.928. The independent calibrated surface did not confirm the generated bugfix gain, and the authored v4 bugfix family was unchanged (78 -> 77). Under G-004's cross-surface rule, the template-specific gain is insufficient for model replacement. Not adopted.
- **Consequences**: runs/adopt-plus-r144.gguf stays. The candidate remains an experimental artifact and no general quality-improvement claim is made. Future work needs a harder independent bugfix surface with headroom; both fresh sweeps and their floor failures are logged with seeds, manifest hashes, metrics, speed ratios and host context.

### ADR-080: Columns 32-47 rejected on quality-speed tie
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: The next controlled column block used the same 0.5 scale on columns 32-47 of blk.0.ffn_down.
- **Decision**: The five-family screen returned quality Tradeoff, pooled p=0.671811: public-code +6.7pp, code-repo +2.9pp and comprehension +0.8pp, with bugfix-repo -3.8pp and bugfix-long -2.9pp. The interleaved speed sample was slower, 543.3 -> 627.7 ms (0.866x). With no significant quality gain, G-003 cannot adopt on speed; the candidate is rejected at screening and does not consume a full gate.
- **Consequences**: The incumbent stays. Columns 32-47 are not a quality-speed improvement. The cycle is logged with spec digest, manifest hash, precision error 0.008675, category metrics, speed ratio and host context.

### ADR-081: Quarter-scale columns 16-31 rejected on speed
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: A milder 0.25 scale on columns 16-31 tested whether the 0.5 candidate's repo-floor losses could be reduced without losing its public-code gain.
- **Decision**: The five-family screen returned quality Tradeoff, pooled p=0.168978: public-code +8.6pp, comprehension +2.3pp and code-repo +1.0pp, with bugfix-repo and bugfix-long each -1.0pp. The interleaved speed sample was slower, 539.5 -> 640.1 ms (0.843x). With no significant quality gain, G-003 rejects the candidate at screening.
- **Consequences**: The incumbent stays. Milder scaling reduced collateral losses but did not create a quality-speed improvement. Further scalar doses on this block are not justified; future waves should change mechanism or surface. The cycle is logged with spec digest, manifest hash, precision, category metrics, speed ratio and host context.

### ADR-082: Layer-1 column transfer rejected on speed
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: The only promising layer-0 column block was transferred to blk.1.ffn_down at the same 0.5 scale to test depth transfer.
- **Decision**: The five-family screen returned quality Tradeoff, pooled p=0.149613: comprehension +3.8pp, public-code +2.9pp, code-repo and bugfix-repo +1.0pp each, bugfix-long -1.0pp. The interleaved speed sample was slower, 392.9 -> 482.4 ms (0.814x). With no significant quality gain, G-003 rejects the candidate at screening.
- **Consequences**: The incumbent stays. The layer-0 column signal does not transfer as a quality-speed improvement to layer 1. The cycle is logged with spec digest, manifest hash, precision error 0.008797, category metrics, speed ratio and host context.

### ADR-083: ffn_up column edit rejected on speed
- **Date**: 2026-11-24
- **Status**: Accepted
- **Context**: Prior ffn_up work used destructive row zeros; this wave tested a bounded 0.5 scale on columns 0-15 of blk.0.ffn_up.
- **Decision**: The five-family screen returned quality Tradeoff, pooled p=0.065245: public-code +6.7pp, code-repo +4.8pp and comprehension +3.8pp, with bugfix-repo -1.9pp and bugfix-long -2.9pp. The interleaved speed sample was slower, 1279.2 -> 1315.6 ms (0.972x). With no significant quality gain, G-003 rejects the candidate at screening.
- **Consequences**: The incumbent stays. Mild ffn_up column scaling avoids the catastrophic row-zero collapse but is not a quality-speed improvement. The cycle is logged with tensor name, spec digest, manifest hash, precision error 0.003153, category metrics, speed ratio and host context.

### ADR-084: ffn_gate column edit rejected on floor and speed
- **Date**: 2026-11-25
- **Status**: Accepted
- **Context**: The final FFN tensor was tested with the same bounded 0.5 column scale on columns 0-15 of blk.0.ffn_gate.
- **Decision**: The five-family screen returned quality Tradeoff, pooled p=0.479888: public-code +9.5pp, comprehension +3.1pp and code-repo +2.9pp, but bugfix-long -5.7pp broke the 5pp floor and bugfix-repo -4.8pp. The interleaved speed sample was only 1.017x, below the 5% noise floor. Not adopted; no full gate is justified.
- **Consequences**: The incumbent stays. Mild ffn_gate column scaling is not a quality-speed improvement, completing the FFN tensor comparison. The cycle is logged with tensor name, spec digest, manifest hash, precision error 0.004921, category metrics, speed ratio and host context.

### ADR-085: Batch grading removes per-item Node startup
- **Date**: 2026-11-25
- **Status**: Accepted
- **Context**: Probe and gate paths spawned one Node grader process per item. A deterministic 20-item benchmark measured 15137.82 ms with the current grader versus 1251.47 ms without grading, making interpreter startup the dominant avoidable cost.
- **Decision**: Add opt-in --batch-grading to probe-exam and gate. The shell probes first, then sends one versioned JSON batch on stdin to <grader> --batch per exam file/arm. The shipped grader preserves single-mode behavior and returns ordered id/passed/total results. Rust validates version, count, order, ids and per-item totals; malformed batches fail closed and increment failed_probes. Gate grader failures now count as failures instead of silently scoring zero. Default per-item grading remains unchanged.
- **Consequences**: Process count drops from N to 1 per exam file/arm. The isolated 20-item batch grader measured 131.11 ms, and all 113 tests pass, including one-call, parity, malformed-response and per-arm gate tests. Long exams no longer pay Node startup per item; custom graders must opt into the batch protocol.

### ADR-086: Rust-native loopback HTTP probe removes Python startup
- **Date**: 2026-11-25
- **Status**: Accepted
- **Context**: Every probe item spawned cmd/sh and Python, adding roughly 267 ms median startup under load and complicating timeout/process-tree behavior.
- **Decision**: Add --probe-http to probe-exam and --before-http/--after-http to gate. A std-only Rust client accepts only HTTP URLs that resolve exclusively to loopback, builds the same chat-completion payload, enforces one absolute deadline, bounds response size, parses Content-Length and chunked bodies, and preserves the text/tok_s contract. Python wrappers remain supported and the two transports are mutually exclusive per arm.
- **Consequences**: On the real incumbent server, 20 identical items measured 4400.16 ms via Python versus 563.75 ms via Rust (7.81x) with identical outcomes. A 10-item real exam combining Rust HTTP with batch grading measured 711.54 ms versus 4505.54 ms for Python plus per-item Node (6.33x). The suite now has 119 tests, including loopback, chunked-response and deadline coverage.

### ADR-087: Parallel Rust HTTP probing uses llama.cpp slots safely
- **Date**: 2026-11-25
- **Status**: Accepted
- **Context**: Probe-exam and gate processed HTTP items serially even when llama.cpp had multiple slots, leaving wall-time performance unused.
- **Decision**: Add --jobs N to probe-exam and gate, restricted to Rust HTTP transports. A std-only bounded worker pool pulls indexed items from a shared queue, applies the same absolute per-item deadline, and stores results by original index. Command probes remain serial. Reports add jobs, probe wall_elapsed_ms and wall_items_per_sec while preserving the legacy median-latency items_per_sec field. Gate output records jobs. Users must start llama.cpp with matching -np N.
- **Consequences**: On a four-slot server, 20 identical items measured 525.28 ms serial versus 236.03 ms with four jobs (2.23x). With real exam checks and batch grading, 10 items measured 740.84 ms versus 428.46 ms (1.73x). Outcomes and categories were identical. The suite now has 122 tests, including a four-request barrier test that releases responses in reverse order and verifies original-order output.

### ADR-088: Combined experiment-loop optimizations deliver 9.04x speedup
- **Date**: 2026-11-25
- **Status**: Accepted
- **Context**: The user requested faster Anvil results. Profiling showed serial probing, per-item Python startup, per-item Node startup and unused llama.cpp slots dominated short-answer and repeat-gate latency.
- **Decision**: Ship three opt-in, behavior-preserving layers: versioned batch grading once per exam file/arm; a std-only loopback Rust HTTP probe; and bounded --jobs concurrency restricted to Rust HTTP with deterministic index ordering. Preserve default command-probe behavior, fail closed on malformed batches, keep the legacy latency metric, and add explicit wall-throughput fields. Document the benchmark protocol and results in docs/PERFORMANCE.md.
- **Consequences**: The final 10-item real-exam benchmark measured 3884.38 ms for the original serial Python plus per-item Node path and 429.61 ms for Rust HTTP plus batch Node plus four jobs: 9.04x faster with identical outcomes and zero failed probes. Component wins were 6.29x for batch grading, 7.81x for Rust transport and 1.93x for four jobs in the project-binary rerun. All 122 tests and 5/5 project gates pass. Model decoding is now the dominant cost; validated baseline reuse is the next candidate.

### ADR-089: Validated baseline reuse cuts repeat-gate time by 1.60x
- **Date**: 2026-11-25
- **Status**: Accepted
- **Context**: Repeat gates re-probed the unchanged incumbent arm on every candidate, wasting roughly half the inference work.
- **Decision**: Add a versioned anvil.baseline cache with dual-FNV payload integrity, exact exam name/hash/ordered-id/category matching, model-file fingerprint, probe endpoint/command identity, model id, max tokens, timeout, jobs, grader and batch-mode validation. Save only clean before arms, write atomically, and refuse failed probes, tampering or any context mismatch. The before transport remains a required identity argument but is not executed on reuse. Gate JSON records baseline_source.
- **Consequences**: A 10-item repeat-gate benchmark measured 2311.80 ms for a full two-arm gate versus 1446.53 ms with cached baseline (1.60x), with identical verdicts and category results. CLI tests delete the original before probe and prove zero invocations on reuse; model/exam tampering and misuse fail closed. The suite now has 130 tests.

### ADR-090: Parallel gate arms rejected on the CPU host
- **Date**: 2026-11-25
- **Status**: Accepted
- **Context**: An opt-in implementation ran before and after HTTP arms concurrently to overlap independent model servers.
- **Decision**: A controlled 10-item benchmark with two four-slot llama.cpp servers measured 1101.89 ms for sequential arms versus 12735.65 ms for parallel arms (0.09x). CPU and memory-bandwidth contention erased the theoretical overlap. The implementation was discarded and no flag was shipped.
- **Consequences**: Uncached gates remain sequential by default; validated baseline reuse is the preferred repeat-gate optimization on this host. Parallel arms should only be reconsidered after measuring a hardware configuration with enough memory bandwidth and CPU headroom.

### ADR-091: GGUF edit allocations reduced with exact output parity
- **Date**: 2026-11-25
- **Status**: Accepted
- **Context**: Quantized editing allocated a Vec per block during dequantization, requantization and precision measurement; floating encoding allocated a Vec per scalar; Tensor::apply allocated a positions Vec per edited row or column.
- **Decision**: Add dequantize_block_into and quantize_block_into scratch-buffer APIs beside the existing Vec APIs, reuse fixed scratch arrays in gguf editing, encode floating scalars directly into the output buffer, and iterate row/column positions without allocating. Preserve arithmetic, iteration order, validation and precision calculation exactly; release the input mapping before full-command probing.
- **Consequences**: Scratch codecs match the Vec APIs bit-for-bit across Q4_0/Q5_0/Q5_1/Q8_0 and special f32 values. Old and new binaries produced identical SHA-256 D960EE25E40943880D6150B307F652B31CA4EBF763C6DDD23BDAB7F44ECB9F05 and identical precision output on the real incumbent. Seven alternating edit runs measured 1133.50 ms versus 1106.53 ms median (1.02x). The suite now has 131 tests.

### ADR-092: Model fingerprint sidecar nearly halves cached-gate overhead
- **Date**: 2026-11-25
- **Status**: Accepted
- **Context**: Baseline cache validation re-hashed the 144MB incumbent model on every reuse. Profiling measured 723.45ms of avoidable hashing overhead.
- **Decision**: Store a versioned fingerprint sidecar beside the baseline model. Reuse it only when file size, nanosecond mtime and platform file identity match exactly; otherwise hash the model and atomically replace the sidecar. Corrupt, malformed or unsupported sidecars fall back to hashing. Sidecar write failure never blocks a gate.
- **Consequences**: Seven alternating cached-gate runs measured 1119.18 ms with full re-hashing versus 571.65 ms with the sidecar (1.96x), with identical verdicts and categories. Tests cover sidecar reuse, model-change invalidation and corrupt-sidecar fallback. The suite now has 133 tests.

### ADR-093: Rust-first grading removes Node startup for supported checks
- **Date**: 2026-11-25
- **Status**: Accepted
- **Context**: Batch grading reduced Node to one process per exam file, but exact/contains/number/choice/oneOf exams still paid that interpreter startup despite needing no JavaScript engine.
- **Decision**: Add opt-in --rust-grading. A pure Rust grader mirrors Node semantics for supported direct and typed checks; regex, jsSyntax and jsTests are split out and sent to one Node batch fallback. Require --grader so fallback is always available, include rust_grading in baseline-cache identity, and record it in report JSON. Default grading behavior is unchanged.
- **Consequences**: Differential tests match Node on supported forms. Exact-only exams invoke Node zero times; mixed exams invoke it once for external items only. Seven alternating real-exam runs measured 355.84 ms with Node batching versus 271.14 ms with Rust-first grading (1.31x), with identical outcomes. The suite now has 140 tests.

### ADR-094: Auto HTTP jobs discover llama.cpp slots
- **Date**: 2026-11-25
- **Status**: Accepted
- **Context**: Parallel probing required callers to know and repeat the server's -np slot count; the default remained serial even when four slots were available.
- **Decision**: Add opt-in --jobs auto to probe-exam and gate. Query the loopback server's /props endpoint under the existing absolute deadline and a 256 KiB bound, require a positive integer total_slots, cap workers at 64 and the item count, and use the smaller slot count across differing gate arms. Identical gate endpoints are queried once. Command probes, empty selections and malformed metadata fail closed; explicit jobs and the serial default are unchanged. Auto baseline reuse uses the cached effective jobs for the offline incumbent and queries only the candidate endpoint.
- **Consequences**: Ten failing-first integration tests and three unit tests cover slot discovery/capping, item and empty-input limits, identical endpoints, differing arms, strict integer metadata, transport/deadline/size failures, command-probe refusal and offline baseline reuse. Nine alternating runs on 30 comprehension items generated from OS entropy seed 1908871907820483098 measured 2454.87 ms serial versus 1129.97 ms auto (2.17x) with identical outcomes, category counts, checks and failures. The suite now has 153 tests.

### ADR-095: Reject one giant grader batch per gate arm
- **Date**: 2026-11-25
- **Status**: Accepted
- **Context**: Gate batch grading still started one Node process per exam file per arm. Flattening all 11 files into one batch promised 22-to-2 process reduction but created a large JavaScript-heavy payload.
- **Decision**: Revert gate-wide flattening. Seven alternating full-exam mock-server runs measured 7633.51 ms with per-file batches versus 8231.91 ms with one giant batch (0.93x), despite identical reports. Keep the version-1 per-file batch protocol and pursue a persistent small-batch process instead.
- **Consequences**: No production behavior changes. The rejected run is logged with a correction marking it Reject; performance docs record the negative result. Existing 153-test behavior remains intact.

### ADR-096: Add opt-in persistent batch grading
- **Date**: 2026-11-25
- **Status**: Accepted
- **Context**: Per-file batch grading repeatedly starts a grader; a giant batch was slower.
- **Decision**: Use newline-delimited version-1 batch requests over one lazy grader process per arm when --persistent-grading is selected, fail closed on protocol errors and deadlines, and include the mode in cache identity.
- **Consequences**: Existing grading modes remain available; persistent graders must implement --persistent and each process is terminated after its arm.

### ADR-097: Use Windows jobs for persistent grader teardown
- **Date**: 2026-11-25
- **Status**: Accepted
- **Context**: Launching taskkill twice per gate dominates short persistent-grader runs; direct snapshot traversal can race child creation.
- **Decision**: On Windows, block cmd at bootstrap until it is assigned to a job, then release it and terminate the owned job on shutdown; retain taskkill fallback when job creation, assignment or termination fails. Use raw command-line arguments so quoted grader paths work.
- **Consequences**: Windows grader descendants are cleaned up on success and timeout; existing non-Windows process-group behavior remains. Seven paired real-model runs gave 1113.58ms versus 1058.35ms median with identical responses and gate reports; runs/measurements.jsonl records details.

### ADR-098: Reject syntax-first sandbox allocation experiment
- **Date**: 2026-11-25
- **Status**: Accepted
- **Context**: The syntax-first grading candidate matched scores and improved isolated invalid-code grading but seven alternating real-model gates regressed from 2759.17 ms to 2976.15 ms median.
- **Decision**: Reject and revert the syntax-first candidate. The user explicitly approved removing the new invalid_javascript_is_rejected_without_allocating_a_sandbox test and reverting the experiment on 2026-11-25.
- **Consequences**: The grader retains its original scoring path; the separately measured Windows job cleanup proceeds. Per-run results are in runs/measurements.jsonl under syntax_first_real_extended and syntax_first_real_summary.

### ADR-099: Opt in to overlapping grader startup
- **Date**: 2026-11-25
- **Status**: Accepted
- **Context**: Starting persistent graders after probes adds startup latency; moving startup earlier can change how custom graders and probes interact.
- **Decision**: Add --overlap-grading, requiring --persistent-grading, and prestart a needed external grader during probing. Default persistent ordering remains unchanged. Include the option in baseline cache identity and reports. The user granted approval to adjust the experimental ordering tests persistent_grader_starts_while_probe_is_running and gate_starts_each_needed_persistent_grader_before_its_probe to exercise the opt-in contract.
- **Consequences**: Users choose the new scheduling explicitly; Rust-only selections do not start the grader. Failures remain fail-closed. Six interleaved fresh local-model runs per family matched answers and reports; real timings had substantial first-to-last drift, recorded under grader_overlap_real_summary in runs/measurements.jsonl.

### ADR-100: Run weight edits blockwise on scoped threads
- **Date**: 2026-11-26
- **Status**: Accepted
- **Context**: Q4/Q5 edits took 1.1-1.5 s per 40 MB because the whole tensor became f32 and was requantized serially. Float edits rewrote every element, and one large WriteFile call dominated output time.
- **Decision**: Replay zero and scale edits per block or element in spec order. Use std scoped threads over disjoint chunks for requantization and the f16 normalization pass. Keep the materialized path for mean edits, with parallel decode and encode. Write GGUF output in 1 MiB pieces. This covers Q8_0 (14.2x on a 2048x2048 tensor: 47.1 ms to 3.3 ms), Q4_0, Q5_0, Q5_1 and floats.
- **Consequences**: Output bytes, precision reports and error text match the materialized reference in tests/quant_stream_parity.rs, including all 65536 f16 patterns. Measured gains are recorded in docs/PERFORMANCE.md. The FNV digest of the edited file is unchanged and now dominates edit time at about 1 GB/s.

### ADR-101: Speed up JSON text and overlap fingerprint reads
- **Date**: 2026-11-26
- **Status**: Accepted
- **Context**: JSON serialization built nested strings (25 ms for 698 KB) and the first model fingerprint alternated 64 KB reads with hashing.
- **Decision**: Serialize into one buffer, bulk-copy plain string runs in the reader, and read model files on a second thread in 1 MiB pieces feeding the same in-order hash. Reject a finer child-poll interval because it measured no gain.
- **Consequences**: JSON text and error wording are unchanged and pinned by tests/json_text.rs. Fingerprint values and sidecars stay compatible. Measured gains are in docs/PERFORMANCE.md.

### ADR-102: Drop the unread edited-file digest and skip GGUF metadata without allocation
- **Date**: 2026-11-26
- **Status**: Accepted
- **Context**: Workflow::edit hashed every output byte into gguf_digest, which no code, test, report or log reads; on a 145 MB model this cost more than the edit. The GGUF reader also built a String for every skipped metadata value.
- **Decision**: Remove gguf_digest from Workflow::Edited and Workflow::Probed. Skip metadata strings with in-place UTF-8 validation and fixed-width arrays in one bounds-checked step, falling back to the per-element loop when the input is short. Reject a parallel input copy that measured no reliable gain.
- **Consequences**: Output files are byte-identical; real edit time fell from 374-803 ms to 190-272 ms. Library users matching gguf_digest must drop that field; if an output digest is needed later it should be computed where it is reported. Parse errors keep their text, pinned by tests/gguf_metadata.rs.

### ADR-103: Return a tensor patch and write unchanged bytes from the source map
- **Date**: 2026-11-26
- **Status**: Accepted
- **Context**: After ADR-102 an edit still copied the whole model into memory, changed one tensor and wrote the copy.
- **Decision**: Add gguf::edit_tensor_patch and TensorPatch; Effect::WriteGguf carries the patch instead of full bytes. The shell writes prefix, patch and suffix from the mapped source. If the output is the source file, it builds the full file, releases the map and then writes. edit_tensor and edit_tensor_report keep their signatures and results by splicing the patch.
- **Consequences**: Output files are identical; peak memory halves and real edits are faster (docs/PERFORMANCE.md). Library code matching Effect::WriteGguf { bytes } must use patch.apply_to(source). edit and apply-proposal can now write in place, as full already could. tests/edit_cli.rs covers new-file and in-place output.

### ADR-104: Wave 11 layer-0 ffn_down row search finds no adoptable edit
- **Date**: 2026-11-26
- **Status**: Accepted
- **Context**: The user asked for autonomous model editing on top of runs/adopt-plus-r144.gguf. A cached-baseline screen (Rust HTTP, four llama.cpp slots, temperature 0) made each five-family fixed-v4 screen cost about two minutes; an incumbent A/A run matched exactly (300/550, identical per-family counts).
- **Decision**: 109 candidates were screened: 85 zeroed 16-row blocks of blk.0.ffn_down rows 176-1535, then halves, quarters, 0.5 scales and stacks. Screen leaders reached 372/550 (rows 608-615 plus 1392-1407, no screened family lower). The full 11-family gate on 24 kept candidates showed the screen overfits: the leader reached 741/1239 (p<0.000001) but recall fell 6.9pp and context 5.7pp, families outside the screen. Fresh OS-seeded confirmation rejected it (generated bugfix-repo and code-repo -16.7pp; calibrated bugfix -100pp, context -96.7pp) and rejected the floor-clean full-gate candidate rows 640-655 at 0.5 (calibrated bugfix -100pp). A 16-family transfer tuning screen found only two candidates without a collapse; rows 608-611 then passed fresh confirmation (generated Adopt p=0.017 from bugfix-repo +10pp and code-repo +30pp; calibrated Tradeoff, worst -3.3pp), but the authored v4 repo families were unchanged (code-repo 61->61, bugfix-repo 102->102) and v4 recall fell 6.2pp. Rows 736-751 contradicted itself (generated bugfix-repo +56.7pp, authored bugfix-repo -4.8pp; v4 context -8.6pp, reasoning -7.2pp). Under G-003, G-004 and the ADR-079 cross-surface rule nothing is adopted.
- **Consequences**: runs/adopt-plus-r144.gguf stays. Calibrated bugfix (incumbent 30/30) and calibrated context collapse under most layer-0 row zeros, so future screens must include fresh-surface tuning families from the start rather than the five-family fixed-v4 screen alone. Generated repo-family gains need authored repo-family agreement before they count. Every screen, full gate, transfer screen and confirmation is in runs/measurements.jsonl (kinds gate_screen, gate_full, transfer_tuning_screen, fresh_confirmation); three screen lines produced by a script bug are voided by gate_screen_invalidated lines.

### ADR-105: --generate and --calibrated are presence switches
- **Date**: 2026-11-26
- **Status**: Accepted
- **Context**: probe-exam and the batch generator read --generate and --calibrated with the value-taking flag() helper, so either switch was silently ignored when it was the last argument. The wave-12 screen passed --calibrated last and measured generated items against calibrated incumbent reports.
- **Decision**: Detect both switches by presence, like --random-seed and the grading switches. tests/switch_flags.rs failed first on both trailing positions and now pins them.
- **Consequences**: Argument order no longer changes which item set is probed. Earlier wave scripts always placed another argument after these switches, so their logged results stand; the two affected wave-12 validation lines are voided by robust_screen_invalidated entries.

### ADR-106: Wave 12 layer-1 ffn_down row search and a script-enforced robust screen
- **Date**: 2026-11-26
- **Status**: Accepted
- **Context**: ADR-104 showed that the wave-11 five-family screen overfit and that the adoption rules were applied by hand. Wave 12 asked whether the same manual-edit channel could find a gain in blk.1.ffn_down or in milder layer-0 row scales, and needed a screen that checks every family on every surface before any confirmation.
- **Decision**: Add runs/wave12/robust.ps1: S1 fragility on calibrated bugfix and context at the tuning seeds; S2 the full fixed-v4 11-family gate with the cached incumbent baseline; S3 the other 14 fresh-surface tuning families. Any family at or below -5pp rejects, the v4 total must rise, and runs/wave12/decide.ps1 applies the adoption rules only after a fresh OS-seeded confirmation. Validate the pipeline on two known wave-11 rejects (both rejected), then screen 102 candidates: 96 zeroed 16-row blocks of blk.1.ffn_down, four milder layer-0 608-611/736-751 scale edits and the two validation candidates.
- **Consequences**: 85 candidates fell at S1 (84 on calibrated bugfix, most at -100pp; one on calibrated context), 13 at S2 on the v4 family floor, and 3 at S3 on a tuning floor; one survived, l1-rows320-335-zero (v4 655->666, p=0.338; tuning +6 checks, worst family -3.3pp). Fresh OS-seeded confirmation made it Adopt on generated items (p=0.006; bugfix-repo +10pp, code-repo +23.3pp, speed ratio 0.897) and Tradeoff on calibrated items (reasoning +3.3pp), but the authored v4 bugfix-repo family fell 2.857pp, so the cross-surface rule rejected it through decide.ps1 (adoption_decision). runs/adopt-plus-r144.gguf stays. The two validation lines invalidated by ADR-105 were re-run, and Start-Llama now verifies /props.model_path before probing so a stale server on a screen port cannot be measured in place of a candidate. Evidence is in runs/measurements.jsonl (robust_screen, robust_screen_invalidated, fresh_confirmation, adoption_decision, wave_summary).

### ADR-107: Gate early stop on a screen floor for faster staged screens
- **Date**: 2026-11-26
- **Status**: Accepted
- **Context**: Wave 12 spent most of its wall time on 13 full fixed-v4 gates of 1239 items each (~190-215 s with the cached four-job baseline); 12 of them were rejected by one or two families. A cheaper screen was needed that does not change what the gate measures.
- **Decision**: Add `gate --stop-on-floor <pp>` (a finite negative percentage): the after arm stops after the first exam file whose observed family delta is at or below the floor, reports `verdict: "Incomplete"`, `stopped_early: true`, `stop_exam`, `stop_category`, `stop_delta_pp`, `stop_before_pass`, `stop_after_pass`, `stop_n`, `skipped_exams`, `complete: false` and `pooled_p: null`, and exits 0. The before arm always runs completely (or comes from the validated cache), and the files before the stop are probed with the same job pool, order and transport as a complete gate. Normal reports add `"stopped_early": false`; every existing field keeps its meaning. A four-family subset pre-gate (`runs/wave12/v4-core`) was tried first and rejected: the subset changes the server history and file order, and a candidate at context -5.714pp in the full gate passed the subset, so the subset decisions are voided by `fast_screen_invalidated` lines.
- **Consequences**: A complete gate rejects exactly when an observed family is at or below the floor, so an early stop reaches the same screen decision on the same items while skipping the tail. Real wave-12 replays: `l1-rows624-639-zero` stopped at bugfix-repo (-12.381pp) after 210 of 1239 items in 63.3 s, and `l1-rows880-895-zero` stopped at bugfix-repo (-6.667pp) in 44.7 s, both keeping their Reject; the survivor `l1-rows320-335-zero` ran the complete gate (211.4 s, 655 -> 667, Advance) with no false stop. The same replays measured run-to-run noise at the floor: `l1-rows0-15-zero` scored context -5.714pp in wave 12 and -3.810pp in the replay with the same model, exam and transport, because temperature 0 is not bit-deterministic per item under continuous batching. The screen floor is therefore a screen filter, not an adoption verdict; fresh OS-seeded confirmation (G-004) remains the decision step. tests/gate_early_exit.rs fails first on the missing behaviour and pins the tail skip, the complete-run control and the refusal of a non-negative or malformed floor. runs/wave12/fast.ps1 uses the flag and keeps the quick 10-item fragility stage; the older robust.ps1 path is unchanged. Evidence is in runs/measurements.jsonl (fast_screen, fast_screen_invalidated) and docs/PERFORMANCE.md.

### ADR-108: The gate early stop evaluates the floor per family inside each exam file
- **Date**: 2026-11-26
- **Status**: Accepted
- **Context**: ADR-107 stopped on one blended delta per exam file. `gate --exams` accepts any directory of exam files, and a file may hold more than one category; mixing families can hide a family that fell below the floor (a -100pp family diluted to -50pp) and shift the stop to a later file.
- **Decision**: Accumulate each file's per-category counts and trip on the lowest family delta at or below the floor, reporting that category and its own n/pass counts. Single-category files, including every file in exam/v4-split, produce exactly the same stop as before.
- **Consequences**: The stop rule mirrors the complete gate's per-family floor for every admissible layout. tests/gate_early_exit.rs adds a mixed-file case with a -60pp floor: the blended file delta is -50pp, the old code ran the tail file, and the fixed code stops on beta at -100pp after skipping the tail. ADR-107's measured replays are unaffected because each v4-split file is one family.

### ADR-109: Screen servers run 8 threads and 4 slots, measured rather than assumed
- **Date**: 2026-11-26
- **Status**: Accepted
- **Context**: Every wave script launched llama-server with `-t 4` on a 10-core/16-thread i5-14400F, and the wave-12 logs showed ~0.8-1.2 tok/s per slot. Those numbers were taken while the host was saturated, so it was unclear whether the configuration or the contention set the speed.
- **Decision**: Measure the incumbent server configuration directly with ABBA-ordered 40-item calibrated bugfix runs and adopt 8 threads and 4 slots in `runs/wave11/lib.ps1` (`Start-Llama` now takes `-Threads` and `-SlotCount`, defaulting to 8 and 4). Reject 8 slots, which adds latency without throughput. Treat full-gate wall times as load-dominated and compare only interleaved runs.
- **Consequences**: Decode throughput rises from 118.4 to 131.6 tok/s median (+11%) and item latency falls from 595 to 548 ms (-8%); 8 slots measured the same 7.77 items/s aggregate as 4 slots (7.74) at ~1.6x the per-item latency, so concurrency beyond four only queues. Six identical 40-item runs scored 0, 0, 0, 0, 0 and 5 passed items, so per-item scoring under four-slot batching is not bit-deterministic and a 5pp screen floor can false-reject one item in twenty; the screen stays a filter and fresh OS-seeded confirmation stays the decision step. Historical measurements used `-t 4`; quality gates compare arms within a run, so only absolute timings shift. Evidence: `runs/wave13/threads.jsonl`, `runs/wave13/slots.jsonl`, `runs/wave13/aa-gate-t*.json` and the `thread_sweep*`, `slots_sweep`, `aa_gate_t*`, `determinism_probe` lines in `runs/measurements.jsonl`; the summary is in docs/PERFORMANCE.md.

### ADR-110: The edit channel follows the tensor's matrix, not only down_proj
- **Date**: 2026-11-26
- **Status**: Accepted
- **Context**: Every GGUF edit path filtered the spec to `down_proj` edits, so `edit` refused any other tensor with "spec has no down_proj edits for this tensor". The wave-13 screen tried to scale 16-row blocks of `blk.1.ffn_up.weight` and every candidate failed on that message, even though `up_proj`, `gate_proj` and `o_proj` were already valid spec matrices and row edits mean the same thing on each of them.
- **Decision**: Derive the expected matrix from the tensor name (`*.ffn_down.weight` to down_proj, `*.ffn_up.weight` to up_proj, `*.ffn_gate.weight` to gate_proj, `*.attn_output.weight` to o_proj) and require spec edits to name that matrix; an unrecognized name keeps the historical down_proj channel so synthetic fixtures (`tensor "w"`) and older specs keep working. The Mean path, the blockwise quantized path and the sparse float path all use the derived matrix, and a mismatch is refused with an error that names the tensor's matrix.
- **Consequences**: The manual-edit search can now address the whole MLP and attention-output matrices rather than one projection, which is what wave 13 needed. Existing specs and tests are unchanged because `down_proj` remains the default for unknown names. tests/matrix_channel.rs pins the name mapping, an up_proj row edit, gate/o proj row edits and the mismatch refusal; the wave-13 screen that previously died on the edit now runs, and its first up_proj block candidate was rejected by the quick stage in 5.1 s. Evidence: `runs/wave13/fast-results.jsonl`, runs/measurements.jsonl.

### ADR-111: Wave 13 up/gate/o-proj row search, faster screens, and no adoption
- **Date**: 2026-11-26
- **Status**: Accepted
- **Context**: Wave 12 found nothing with only blk.1.ffn_down, and two throughput questions were open: the server ran `-t 4` on a 16-thread host, and every full gate paid for the whole exam directory even when one family had already failed. Wave 13 needed a cheaper, broader search.
- **Decision**: Add `gate --stop-on-floor` (ADR-107/108) and serve screen models with 8 threads and 4 slots (ADR-109), then screen 104 single-edit candidates on `blk.1.ffn_up` (rows scaled 0.90 and 0.95) and `blk.1.ffn_down` (rows scaled 0.50) using runs/wave12/fast.ps1 with `-Wave wave13`. Confirm any survivor with fresh OS-seeded items and apply runs/wave12/decide.ps1.
- **Consequences**: The staged screen cut 75 candidates at the 10-item quick stage (about 4-5 s each) and 20 more at the 30-item fragility stage; 7 reached the full gate and were rejected on one family, and 2 survived: l1-up-scale095-rows160-175 (v4 655->667, +12, worst family -2.878pp, complete in 186.0 s) and l1-up-scale095-rows368-383 (v4 655->656, p=1.0). Fresh OS-seeded confirmation of the stronger survivor found no gain (Tradeoff on both surfaces, pooled p=0.549 and 1.0) and a -10pp generated bugfix-repo family, so decide.ps1 rejected it and runs/adopt-plus-r144.gguf stays. The run also produced three reusable artifacts: the per-family stop floor (ADR-108), the 8-thread server default (+11% decode, ADR-109), and the matrix-channel edit fix that wave 13 needed first (ADR-110). A concurrent screen aborted once on a row index past the tensor; the screen now records a `fast_screen_error` line and rejects that candidate instead of ending the run. Evidence: runs/wave13/fast-results.jsonl, runs/wave13/confirm-l1-up-scale095-rows160-175, runs/measurements.jsonl (fast_screen, adoption_decision, wave_summary).

### ADR-112: Adoption evidence is probed sequentially; concurrent probes are a screen filter
- **Date**: 2026-11-27
- **Status**: Accepted
- **Context**: Wave-13's fresh confirmation of its survivor produced gen bugfix-repo -10.0pp and rejected it. Re-running the same protocol with one probe at a time produced +10.0pp on the same family (and a real cal/reasoning -6.67pp instead). Direct measurement showed why: with 10 identical items and a fixed seed, sequential probing scored the same in 15 of 15 runs at 1, 8 and multi-slot thread counts, while 4-concurrent probing flipped 4 of 10 items once in 5 runs. Concurrent requests change the batch composition, which changes sampled tokens even at temperature 0.
- **Decision**: Add `--deterministic` to `probe-exam` and `gate`. It pins one probe at a time, refuses `--jobs` above 1, and records `"deterministic": true` in the report. `runs/wave11/confirm.ps1` now uses it for both arms, so adoption evidence is sequential; the screen keeps concurrent gates as a filter. Baseline caches already record `jobs`, so a concurrent cache cannot be silently reused by a deterministic run.
- **Consequences**: Adoption evidence becomes reproducible and the screen keeps its speed. The cost is wall time on confirmations (about 0.33 s per item sequential versus 0.17 s concurrent on this host). The wave-13 survivor stays rejected, but for the corrected reason: `cal/reasoning` -6.67pp on fresh sequential items, not a generated family whose sign was noise. A previously logged concurrent confirmation is superseded: `runs/wave13/confirm-l1-up-scale095-rows160-175` now holds the sequential arms. tests/deterministic_mode.rs fails first on the missing mode, pins `deterministic` + `jobs 1` in the report, observes only one request in flight, and pins the refusal of `--deterministic` with `--jobs 4`. Evidence: `runs/wave14/determinism_source.jsonl`, `runs/wave14/quick_stability.jsonl`, and the `determinism_source`, `quick_stability`, `determinism_shape` lines in `runs/measurements.jsonl`.

### ADR-113: Refuse degenerate exams and grade code fixes without spacing
- **Date**: 2026-11-27
- **Status**: Accepted
- **Context**: The calibrated bugfix generator emitted the same prompt for every item, so a 30-item family was one sample counted 30 times. Its recorded baseline was 30/30 from one lucky formatted answer, and the same model later scored 0/30 when it copied the buggy line. A single flip therefore moved a whole family by 100pp, and wave-12/13's quick stage rejected 75 candidates against that stale baseline. The check was also spacing-sensitive (`contains "a + b"`), so `a+b` counted as a wrong fix.
- **Decision**: (1) `probe-exam` refuses a selected exam of eight or more items when half or more of its prompts repeat, naming the counts and the `--limit` remedy. (2) The calibrated generator emits a distinct prompt per item: bugfix varies the function name and the wrong operator, comprehension varies the counted value and carries an item key, reasoning carries an item key. (3) Add a `containsNormalized` check, in both the Rust grader and probes/grade_checks.mjs, that removes all whitespace from the answer and the needle; calibrated code checks use it.
- **Consequences**: A repeated item can no longer masquerade as a family, and a code fix scores the same whether the model writes `a + b`, `a+b` or wraps the line. After regenerating the calibrated baselines with the current binary (originals kept as `inc-cal-*-uncalibrated.json`), the incumbent scores context 30/30, comprehension 30/30, reasoning 13/30, recall 0/30 and bugfix 0/30. Four of five calibrated families therefore sit at a ceiling or a floor for this 1B model; the generated families carry the grading headroom and the calibrated surface is a sanity check. tests/instrument.rs pins distinct prompts and the normalized check, and tests/degenerate_exam.rs pins the guard, the accepted varied exam and the small-exam exception. Evidence: `runs/wave14/baseline-cal-*.json`, `runs/wave14/pair-*.json`, and the `quick_stability` lines in `runs/measurements.jsonl`.

### ADR-114: Calibrated exams are calibrated for measured headroom
- **Date**: 2026-11-27
- **Status**: Accepted
- **Context**: ADR-113 made every calibrated item distinct and spacing-insensitive, but the rebuilt surface still put four of five families at an extreme for the 1B incumbent: context 30/30 and comprehension 30/30 (the model echoed the note), recall 0/30 (it invented a value for a fabricated key), bugfix 0/30 (it copied the bug back). A family at a ceiling or a floor cannot validate a candidate, and its one-item flips appear as 100pp family deltas. Wave-13's rejection rested on `cal/reasoning` -6.67pp, a family with only about five failing items to move.
- **Decision**: Choose every calibrated task by measured pass rate, scored with the real semantics (the number check reads the last number in the reply, which had over-scored rambling answers when a text match was used during tuning), so that each adoption family has headroom. Rebuild the surface as v3: recall shows two words and asks for the second; context is a two-step small arithmetic chain; comprehension is a ducks-and-geese passage where the asked count is not the last number; bugfix indexes the first array element; reasoning is unchanged; coding executes the generated `sumEvens` function through `jsTests`. Regenerate every tuning baseline from deterministic arms and keep the previous files as `inc-cal-*-v2.json`.
- **Consequences**: Measured with the incumbent, 30 distinct deterministic items each: reasoning 14/30, recall 15/30, context 5/30, comprehension 9/30, bugfix 17/30, coding 28/30. The five families the adoption rules use now sit between 17 and 57 percent, so a candidate can move them either way; coding stays near its ceiling and is not on the adoption surface. A repeat of two families measured 5/30 vs 4/30 (context) and 15/30 vs 14/30 (recall): sequential arms are reproducible to about one item in 30, not bit-exact, which refines ADR-112's "reproducible in 15 of 15 runs" (those runs agreed on the pass count of a 10-item probe, and one later run moved a single item). The 5pp family floor is about 1.5 items at n=30, so it already tolerates a one-item flip; the 30-item fragility stage and 105-item gate files keep one item at 1 to 3pp. Historical wave-12 and wave-13 screen lines were recorded against the older generator and stand as recorded; new screens use v3 and the regenerated baselines. tests/instrument.rs and tests/grader_bugfix.rs pin the new bugfix task and its check. Evidence: `runs/wave14/recalibrate.jsonl`, `runs/wave14/repeat-*.json`, `runs/wave14/head*.json`, and the `recalibrate`, `headroom` lines in `runs/measurements.jsonl`.

### ADR-115: Batch and ubatch size do not change quality on this model; the default stays
- **Date**: 2026-11-27
- **Status**: Accepted
- **Context**: The earlier startup sweep showed a 4-item probe taking ~3.5 s at the server default batch and ~1.3 s at `--batch-size 256 --ubatch-size 128`, with the small-batch runs scoring higher. That looked like both a speed and a quality win, but the quality difference could have been the item-level noise measured later (concurrent arms flipped 4 of 10 items; sequential arms about 1 in 30).
- **Decision**: Compare three server configurations with deterministic 30-item arms on three calibrated families (90 items per configuration, 270 items total), in two runs with the configuration order reversed: default, `b256-ub128`, `b512-ub128`. Keep the default configuration in `Start-Llama`.
- **Consequences**: Quality was identical in every configuration and every repetition: reasoning 14/30, context 5/30, bugfix 17/30 in all 270 measurements, so batch size does not change what this model answers on these families and the earlier apparent gain was noise. Speed was not conclusive under host contention (small batch won the first pass by 1.9x on bugfix, the reversed pass was mixed), so the default stays; the experiment is repeated only on an idle host if probe wall time becomes the priority. Evidence: `runs/wave14/batch_ab.jsonl` and the `batch_ab` lines in `runs/measurements.jsonl`.

### ADR-116: The gate refuses degenerate exam files too
- **Date**: 2026-11-27
- **Status**: Accepted
- **Context**: ADR-113 made probe-exam refuse an exam whose prompts mostly repeat, because a repeated prompt is one sample reported many times. The gate reads a directory of exam files and is the source of adoption evidence, yet it accepted such a file unchanged: a degenerate gate file would produce the same fake family, and it would do so on the surface that decides adoption.
- **Decision**: Move the check into one helper, `refuse_degenerate(label, items)`, and apply it in both paths: probe-exam on the selected items, and gate on every exam file after validation, naming the file. A file of eight or more items with half or more of its prompts repeated is refused before any probe is sent.
- **Consequences**: Both evidence paths now reject a degenerate exam with the same explanation and the same `--limit` remedy, and a refused gate writes no report. Files with fewer than eight items keep working unchanged, so small deliberate probes are unaffected; the v4 exam files, whose prompts differ, are unaffected. tests/degenerate_exam.rs adds a gate case that failed before the change (the directory was probed) and passes after. Evidence: the failing-first gate case in tests/degenerate_exam.rs and its red proof against the previous binary.

### ADR-117: Screen runs survive infrastructure failures and stop loudly on a dead host
- **Date**: 2026-11-27
- **Status**: Accepted
- **Context**: The wave-14 screen aborted after 3 of 19 candidates. One probe returned "local inference exceeded its HTTP timeout" while another project's benchmark saturated the host, and because a failed probe throws, the whole PowerShell run ended and the remaining 16 candidates were never measured. The fault was the machine's state, not the candidate models, so losing the run was avoidable.
- **Decision**: A stage failure inside runs/wave12/fast.ps1 now records the error, reloads the candidate's server, and retries that candidate once with the same stages (Q0, quick, S1, gate). If the retry also fails, the candidate is written as a `fast_screen_infra_error` line with both messages and the screen continues with the next candidate. Three consecutive infrastructure failures trip a circuit breaker that stops the run with a clear reason and a non-zero exit, and any completed candidate resets the counter. `ANVIL_SCREEN_NO_RETRY` disables the retry for debugging.
- **Consequences**: A transient timeout costs one retry instead of the remaining candidates; a genuinely dead host still stops loudly instead of silently producing nothing. Retries reload the server on the same port, so the port guard from ADR-104 still prevents measuring a stale server. Both paths were exercised with an imposter HTTP server on the candidate port: with one candidate the run printed `RETRY` then `INFRA` and exited 0; with three candidates the breaker stopped it with "screen stopped after 3 consecutive infrastructure failures" and exit 1. Screen script only: no product code, tests or protocol changed.

### ADR-118: The adoption decision refuses non-deterministic confirmations
- **Date**: 2026-11-27
- **Status**: Accepted
- **Context**: ADR-112 established that concurrent arms change batch composition and flip items, and switched confirm.ps1 to `--deterministic`. That left the rule in one script: decide.ps1, which applies the adoption rules, accepted any confirmation directory, so a confirmation recorded concurrently (or by an older script) would have been decided as if it were evidence.
- **Decision**: decide.ps1 inspects every arm report in the confirmation directory (`gen-<category>-before|after.json` and `cal-...`, excluding the `-merged.json` summaries) and adds a rejection reason naming the count and the first offending arm when any report lacks `"deterministic": true`. `-AllowConcurrent` opts out explicitly, and the decision line records the reason it produced.
- **Consequences**: The evidence rule is enforced at the point of decision rather than depending on how the confirmation was produced, so a concurrent sweep can never reach Adopt by accident. Confirmations recorded before the flag existed are refused unless the operator passes `-AllowConcurrent`, which is the intent: they are the noise ADR-112 measured. Verified on real wave-13 confirmation data from both sides: with one arm flipped to false the decision lists `confirmation is not deterministic: 1 of 32 arms (first: gen-bugfix-before.json)`; with every arm deterministic that reason is absent and the remaining reasons are the candidate's own.

### ADR-119: The measurement pipeline is tracked in scripts/, artifacts stay in runs/
- **Date**: 2026-11-27
- **Status**: Accepted
- **Context**: Every measurement decision in this project (ADR-107 through ADR-118) was produced by PowerShell scripts that lived in `runs/`, which `.gitignore` excludes whole. The ADRs therefore cited screens, confirmations and adoption rules that were not versioned: a clone of the repository could not reproduce a single verdict, and a script edit was invisible to review. The scripts also hard-coded one machine's llama-server path.
- **Decision**: Track the reusable pipeline in `scripts/`: `lib.ps1` (paths, server lifecycle, measurement log), `screen.ps1` (staged screen with retry and circuit breaker), `confirm.ps1` (fresh-seed confirmation), `decide.ps1` (adoption rules), `rebuild.ps1` (recreate a kept model from its spec chain). `lib.ps1` resolves paths from the project root and takes `ANVIL_LLAMA_SERVER`, `ANVIL_INCUMBENT` and `ANVIL_PORT_INCUMBENT`/`ANVIL_PORT_CANDIDATE` overrides, with the local modelduck engine as the development default. `runs/` keeps only artifacts: models, per-candidate reports, logs and `measurements.jsonl`. Running screens are left untouched until the current wave finishes; the wave-14 screen started from the older untracked copy.
- **Consequences**: The pipeline that produces the evidence is reviewable and reproducible, and no verdict depends on an uncommitted script. Verified against the existing artifacts: `scripts/rebuild.ps1` recreates `l1-up-scale095-rows160-175` bit-for-bit (SHA-256 `16098852...6EEE27` identical), and `scripts/decide.ps1` reproduces the wave-13 verdict (Reject: cal reasoning -6.667pp, no surface Adopt, cross-surface bugfix-repo +10.000pp against v4 0.000pp). `scripts/lib.ps1` resolves every path and both ports on this host, and `screen.ps1` carries the deterministic probes and resilience added in ADR-112 and ADR-117. The wave-specific generators (`generate13.ps1`, `generate14.ps1`) remain experiment artifacts under `runs/`; a future wave generator belongs in `scripts/` too if it is reused.
- **Addendum (pipeline smoke and a suite-contention fix)**: `scripts/screen.ps1` replayed `l1-up-scale97-rows160-175` on a separate port and produced exactly the recorded Q0/Q1 (q0 2/4, cal/bugfix 6/10, cal/context 4/10, Advance), so the tracked copy is behaviour-preserving (`pipeline_smoke` in `runs/measurements.jsonl`). Separately, `persistent_timeout_fails_closed` in tests/batch_grading.rs measured wall clock while cargo runs many test binaries at once: isolated it takes 1.0-2.7 s against a 5 s bound, but under contention one run exceeded it. The bound is unchanged; the assertion now takes the best of two attempts, which a transient spike inflates once and a real regression inflates always, and both attempts must report exactly 3 failed probes.

### ADR-120: The generated exam families were degenerate; rebuilt and re-measured
- **Date**: 2026-11-27
- **Status**: Accepted
- **Context**: The wave-14 confirmation was refused by the degenerate-exam guard (ADR-113) with "30 items hold only 1 distinct prompt(s)". The refusal exposed that the *generated* families, which are the confirmation's unseen-item surface, had the same defect the calibrated families had before ADR-113: `bugfix` and `bugfix-long` emitted one identical prompt 30 times, `bugfix-repo`/`code-repo` varied only an inert "Seed ... item ..." label, `public-code` was graded by `contains "return"` (true of almost any code answer), and the text checks for `coding`/`code-long` rejected correct code written in another shape. A ceiling or floor family cannot validate a candidate, and a repeated prompt reports one sample as thirty observations.
- **Decision**: Rebuild every generated family as a distinct task with a check that measures the task: index-from-zero repairs with varying function and argument names for `bugfix` and the repository repairs, an off-by-one loop bound with varying accumulator and limit names for `bugfix-long`, two-word recall for `recall`/`context`, a ducks-and-geese passage with a `number` check for `comprehension`, `number` checks instead of exact-string for `reasoning` arithmetic, and functional `jsTests` checks for `coding`, `code-long`, `public-code` and the repository repairs. Operands and names are index-derived rather than drawn, because a random draw repeats and a repeat is a duplicate item. tests/instrument.rs now pins distinct prompts for all eleven generated categories, a varying graded argument, functional code checks, and normalized bugfix checks.
- **Consequences**: Measured with the incumbent, 30 distinct deterministic items per category: `reasoning` 8/30, `recall` 15/30, `context` 8/30, `comprehension` 4/30, `coding` 30/30, `code-long` 28/30, `bugfix` 28/30, `bugfix-long` 16/30, `bugfix-repo` 11/30, `public-code` 28/30, `code-repo` 11/30. Six families sit in the informative band. Four are at a ceiling, which still detects a regression even though it cannot show a gain, and `comprehension` is near its floor. The earlier generated-surface evidence is void: wave-12 and wave-13 confirmation `gen*` families and the wave-13 `decide` cross-surface reason that used `gen bugfix-repo +10.000pp` came from a repeated task. No adoption was made on that evidence, and the wave-13 rejection also rests on `cal reasoning -6.667pp` from the distinct calibrated family, so no wrong decision stands on it. The adoption surface therefore leans on the calibrated families, which ADR-114 tuned for headroom, and the generated families act as a regression cross-check. Evidence: `runs/wave14/headroom-gen.jsonl`, the `headroom` lines with `generator: generated-v2` in `runs/measurements.jsonl`, and the `generated_surface_invalidated` line.

### ADR-121: The fixed-v4 exams were partly degenerate; controls now calibrate the instrument
- **Date**: 2026-11-27
- **Status**: Accepted
- **Context**: A sensitivity control (a deliberately degraded model) refused to run with "v4-comprehension has 130 items but only 62 distinct prompt(s)". Auditing all eleven files under `exam/v4-split` found three defects every earlier wave inherited: `comprehension.json` held 130 items but 62 distinct prompts (the `colour` and `negation` patterns reused five subjects and one fixed sentence, up to seven copies), `reasoning.json` held two duplicate prompts (139 items, 137 distinct), and `coding.json` declared family "reasoning" on all 105 items so its results rolled up into the wrong family. A repeated prompt is one sample counted several times: a family delta then moves by more than its number of distinct items, which makes a small real change look large. Separately, `scripts/screen.ps1` gated with `--jobs 4` while the re-recorded baseline is deterministic (`--jobs 1`), so the cache identity never matched and every screen failed closed on reuse.
- **Decision**: (1) Regenerate `comprehension.json` with the same five patterns, id scheme, category, family and check styles but a distinct passage per item (135 items, 135 distinct, at the original path). (2) Rewrite the two duplicate reasoning prompts with a variant marker, keeping item count and ids stable. (3) Relabel the `coding` items to family "coding". (4) Re-record the fixed-v4 incumbent baseline against the corrected exams, keeping the previous cache as `incumbent-v4-baseline-pre-examfix.json`. (5) Gate with `--deterministic` in `scripts/screen.ps1` so the cache identity matches. (6) Distinguish a v4 loss from a v4 tie in the screen reason. (7) Add `every_gate_exam_file_has_distinct_prompts` so the property cannot regress. (8) Run two instrument controls: a null edit that changes nothing and a negative edit that zeroes 16 rows of `blk.1.ffn_down`.
- **Consequences**: Every exam file is now 100% distinct: 1244 items, 1244 distinct prompts (previously 1239 items, 1169 distinct). The AA gate on the corrected exams scores 652 before and 651 after with ten of eleven families exactly flat, so the instrument is stable. The two duplicate reasoning items were first rewritten by appending a variant label, which was rejected on inspection as the same defect this ADR criticises elsewhere (the same task with a different string), then rewritten as genuinely distinct tasks (45 percent of 20 and 35 percent of 40), which is why the baseline moved from 654 to 652; the controls were measured on the 654 surface and their properties do not depend on those two items. The controls show what three waves of "no gain" verdicts could not: the null edit measured exactly 654 to 654 with ten families identical, so the instrument invents no gain, and the negative edit measured 654 to 647 and was rejected, so it detects real harm. That the loss spread over four families (bugfix-long -4.762pp, bugfix-repo -4.762pp, context -3.810pp, smaller drops elsewhere) is why the v4 total, not a single-family floor, must stay in the decision. Limitation, stated plainly: waves 12, 13 and 14 screened against the defective exams, so a candidate rejected on a comprehension floor may have been rejected on a delta computed from repeated prompts, and the ranking of survivors inside each wave is less trustworthy than it looked. No adoption was made in any wave, so nothing was wrongly adopted, but those screen verdicts are not reproducible against the corrected exams and any future reuse of a wave-12/13/14 survivor must re-screen it first. Evidence: `runs/wave14/v4-aa-after-exam-fix.json`, `runs/wave14/v4-baseline-after-exam-fix.json`, the `instrument_control` lines in `runs/measurements.jsonl`, and `runs/wave14/audit_exams.py`.

### ADR-122: A confirmation stops once a fresh family reaches decide's floor
- **Date**: 2026-11-28
- **Status**: Accepted
- **Context**: A confirmation runs two deterministic 30-item arms over the eleven generated and five calibrated families on freshly drawn seeds, which costs about six minutes per candidate. Most candidates are already rejected by `decide.ps1` rule 2: any fresh family at or below -5pp is a rejection reason on its own. Once such a family has been observed, no remaining family can change the verdict, but the old `confirm.ps1` measured every family anyway. This is the same argument as the gate's `--stop-on-floor` (ADR-107), applied to the confirmation surface.
- **Decision**: `scripts/confirm.ps1` gains `-StopOnFloor <pp>` (default `-5.0`) and `-NoEarlyStop`. After each category's two arms are recorded and merged, the script computes that family's delta from the raw outcomes; when it is at or below the floor (and early stopping is on) the script writes the partial surface sweep as `complete:false`, `stopped_early:true` with `stop_category` and `stop_delta_pp`, records the unrun surface as an incomplete skipped sweep (a completed sweep is left untouched), appends one `fresh_confirmation_stopped` measurement line, and skips the rest. The `finally` block still stops both servers. A floor more aggressive than `-5.0` is refused, because stopping above decide's own rejection threshold could skip evidence that would have changed the verdict. `decide.ps1` needs no change: an incomplete sweep can never read as a pass, and the partial family row carries the same floor reason it already rejects on.
- **Consequences**: A failing candidate costs one to a few families instead of sixteen, while a candidate that never reaches the floor is measured in full, so passing evidence is unchanged. A stopped confirmation is deliberately not evidence of a pass: `decide.ps1` records both the incomplete surfaces and the floor family and rejects. The option was exercised on wave-15 candidates: `l1-uphalf8-scale95-rows168-175` stopped at generated bugfix -6.667pp, `l1-up-scale97-rows160-175` at generated bugfix -6.667pp, and `l1-up-scale93-rows160-175` at generated code-long -6.667pp, each decided Reject; a candidate whose full run reached Adopt on the calibrated surface (`l1-uphalf8-scale98-rows168-175`) was measured in full and decided on its own evidence. `-NoEarlyStop` restores the complete sweep for debugging. Evidence: the `fresh_confirmation_stopped` and `adoption_decision` lines in `runs/measurements.jsonl`, and the partial `gen-sweep.json`/`cal-sweep.json` files under `runs/wave15/confirm-*`.

### ADR-123: The fresh confirmation surface rejects the adopted model (positive control)
- **Date**: 2026-11-28
- **Status**: Accepted
- **Context**: Waves 11-15 adopted nothing, and every rejection rests on the fresh confirmation surface plus the -5pp family floor. The instrument has a null control (invents no gain, 654->654) and a negative control (detects real harm, 654->647) on the fixed v4 surface (ADR-121), but no positive control on the confirmation surface itself, so "no adoption" could not be distinguished from "the confirmation cannot recognize a real improvement". The project has a known accepted improvement to test with: the unedited `SmolLM2-135M-Instruct-Q8_0` base plus the rows 72-95 and 144-159 zeroes of `blk.0.ffn_down` (`runs/adopt-plus-r144.gguf`, ADR-033/ADR-048), which ADR-062's full authored gate measured as a Tradeoff with comprehension +38.5pp (Holm p<1e-6) and bugfix-repo +16.2pp.
- **Decision**: Run `scripts/confirm.ps1` with the unedited base as the incumbent and `runs/adopt-plus-r144.gguf` as the candidate, `-NoEarlyStop`, on two independent OS-seeded runs (wave16control). Apply the adoption rules by inspection, because `decide.ps1` also requires a screen line and a control is not a screened candidate; the relevant rules are the two sweep verdicts, the family floor and the requirement that a surface reach quality Adopt.
- **Consequences**: Both runs are complete and consistent. Generated: bugfix-repo +13.3pp and code-repo +13.3pp in both runs, coding +6.7pp both, recall -10.0pp both, context -6.7pp both, public-code -6.7pp both, code-long -6.7pp both, bugfix -3.3pp both, reasoning -3.3 and -6.7, comprehension -3.3 and +10.0. Calibrated: recall -10.0pp both, bugfix -6.7pp both, context -13.3 and -3.3, comprehension 0 and +3.3, reasoning 0 both. Both surfaces have `quality_verdict Tradeoff`, neither reaches Adopt, and multiple families sit at or below -5pp, so the current rules reject the project's own adopted model. This is a capability tradeoff rather than a blind instrument: the fresh surface reproduces ADR-062's picture (repo/code families up, other families down), and the family floor plus the no-regression rule reject tradeoffs by design (G-003). "No adoption" therefore means "no candidate improved every fresh family without a floor-level regression", not "no candidate had a real effect"; a Pareto-improving edit remains the target, with recall, context and public-code the binding families for layer-1 `ffn_up` row scaling. The sweep's top-level `verdict` says Adopt on three of the four surfaces because it folds in the speed ratio (1.0 to 2.0 across runs of two same-size models, which is not reliable under host load); the quality-first gate uses `quality_verdict` and the family floor, so speed decided nothing here. The incumbent stays: this control records what the fresh surface says, it does not roll back ADR-062's authored-surface verdict. Evidence: `runs/wave16control/confirm-adopt-plus-r144` and `-run1`, and the `fresh_confirmation`/`instrument_control` lines in `runs/measurements.jsonl`.

### ADR-124: Same weights confirm as exactly zero change (AA null control)
- **Date**: 2026-11-28
- **Status**: Accepted
- **Context**: ADR-123 showed the fresh confirmation surface rejects the adopted model on a real capability tradeoff, but that leaves a gap: a confirmation can only be trusted as a filter if a no-op candidate measures as no change. ADR-114 had seen a repeat move by about one item in 30 and called the surface "reproducible to about one item"; that would mean the -5pp family floor (1.5 items at n=30) could fire on sampling noise alone, which would make every rejection ambiguous between a real regression and a coin flip.
- **Decision**: Run `scripts/confirm.ps1 -Name aa-null -NoEarlyStop` with the incumbent as the candidate, using a hardlink (`runs/wave16control/keep-aa-null.gguf`) so the port guard still proves each server serves the requested path, and both arms reuse one seed per category as the confirmation protocol requires.
- **Consequences**: All sixteen families measured exactly 0.000pp and pooled p=1.000 on both surfaces (gen and cal). The result resolves the ADR-114 tension: different seeds draw different items and can differ by one item, while a seed-matched comparison of identical weights is bit-identical under temperature-0 deterministic probing. The -5pp family floor therefore cannot fire on sampling noise; every floor trip in waves 12-15 and in the ADR-123 control is caused by the weight edit, and the "no adoption" verdicts are real tradeoffs rather than instrument noise. The same run measured speed ratios of 0.836 and 1.008 for identical models, confirming that confirmation speed ratios under host load are not evidence; the quality-first rule correctly ignores them. The confirmation instrument now has a complete control set: AA null (exact zero here), null edit on the authored surface (654->654, ADR-121), negative edit (654->647, ADR-121), and a positive tradeoff control (ADR-123). Evidence: `runs/wave16control/confirm-aa-null`, the `instrument_control` line with `control: null-aa-fresh` in `runs/measurements.jsonl`.

### ADR-125: The row-scale effect is layer-1 and up-projection specific; the wave-13 survivor was an exam artifact
- **Date**: 2026-11-28
- **Status**: Accepted
- **Context**: Waves 13-15 advanced only edits that rescale rows of `blk.1.ffn_up`, and each was rejected on fresh items. Ten candidates were screened on the corrected exams (ADR-121) to separate three hypotheses that decide the next search: whether the effect transfers to layer 2, whether it belongs to the up projection rather than its gate/down partners, and how far the productive row range extends. The inventory mixed one of each control with a mild 0.97 at 208-223 and an exact re-run of the wave-13 survivor `l1-up-scale95-rows160-175`, whose +12 advance was measured on the defective exams.
- **Decision**: Screen all ten with `scripts/screen.ps1` on wave16 (same stages, tuning seeds, cached v4 baseline), rebuild and confirm any Advance with `scripts/confirm.ps1` on fresh OS seeds, and decide with `scripts/decide.ps1`.
- **Consequences**: Nine of ten reject at the full gate, and the pattern is sharp. Layer 2 does not carry the effect: 160-175 falls to bugfix-long -5.714pp and 208-223 to 652->636. The gate projection at the same rows rejects (652->647, 652->642), and the down projection scaled to 1.05 rejects (652->640, and reasoning at the -5pp floor on 208-223), so the effect belongs to up-projection rows rather than to the FFN block as a whole. The row range is bounded: 224-239 advances (652->655) but 240-255 rejects (652->630), and the milder 0.97 at 208-223 rejects (652->643), so the useful window is the 160-239 band at approximately 0.93-0.95. The single Advance, `l1-up-scale95-rows224-239`, was rebuilt and confirmed on fresh OS seeds; it stopped at generated comprehension -6.667pp and `decide.ps1` rejected it, so the incumbent stays. The reproducibility control is the most consequential line: the exact wave-13 edit measured +12 (655->667) on the defective exams and -22 (652->630) on the corrected ones. That is a direct measurement of the distortion ADR-121 could only state as a limitation, and it means the wave-13 survivor ranked first on a repeated comprehension prompt rather than on a real gain. Practical consequence for the search: further up-row scaling in this band is exhausted as an adoption route because the fresh surface rejects it on comprehension/recall, so the next wave should either stack a compensating edit that lifts those two families or leave row scaling and test a mechanism with a different failure profile. Evidence: `runs/wave16/fast-results.jsonl`, `runs/wave16/confirm-l1-up-scale95-rows224-239`, and the `fast_screen`/`fresh_confirmation_stopped`/`adoption_decision`/`wave_summary` lines in `runs/measurements.jsonl`.

### ADR-126: A confirmation stop needs a family with headroom; the same candidate flips verdict between seeds
- **Date**: 2026-11-28
- **Status**: Accepted
- **Context**: Wave 16's only advancing candidate, `l1-up-scale95-rows224-239` (v4 652->655), was confirmed on fresh OS seeds and stopped early at generated comprehension -6.667pp. The arm reports show why that stop is fragile: the incumbent's before arm scored 4/30 on that family, so the "loss" was two items. The AA null control (ADR-124) proves matched-seed arms are deterministic, but it says nothing about across-seed resolution, and a family at 4/30 cannot resolve a 5pp threshold: one item is 3.3pp and two are 6.7pp. Re-running the same model was the only way to tell a regression from a different draw of items, so two more independent confirmations were run rather than accepting the first seed or skipping to a seed that passed.
- **Decision**: (1) `confirm.ps1` stops early only when the breaching family has headroom, defined as at least one third of its items passing; a breach in a family below that is written to `floor_limited` on the surface sweep and the measurement line, and the run measures the remaining families. (2) `decide.ps1` still treats every floor breach as a rejection reason and only records the `floor_limited` rows, because a fresh-surface loss that cannot be reproduced is not evidence of a gain either; no adoption rule was relaxed. (3) The wave-16 candidate stays rejected on the reason that is reproducible, the cross-surface disagreement, not on the irreproducible comprehension dip.
- **Consequences**: Three seeds of the same weights tell a consistent story about most of the surface and an inconsistent one about its floor families. Reproducible across all three runs: generated recall +10pp, generated bugfix-repo and code-repo +16.667pp; calibrated recall +10pp and calibrated bugfix +6.667pp in both runs that reached the calibrated surface. Not reproducible: generated comprehension measured 4/30, 5/30 and 6/30 before the arm and moved -2, +1 and 0 items; context, public-code and reasoning moved within one item of zero. Seed 1 rejected on the comprehension dip, seeds 2 and 3 on the cross-surface rule (generated bugfix-repo +16.667pp against authored v4 -0.952pp), so the verdict is Reject in every seed but the reason is not: a single confirmation of this candidate is not a stable piece of evidence, and the rules should not have depended on the first family to dip. The stop change does not weaken any decision; it makes the run report the whole surface instead of converting a two-item draw into an early termination. The remaining instrument weakness is generator headroom: generated comprehension at 4/30 and calibrated context at 5/30 sit below the resolution of a 5pp family floor (ADR-120 left comprehension near its floor), so future generator work should move them into band before the next adoption attempt. Speed ratios measured 0.84 to 1.05 for identical weights across runs, so confirmation speed remains non-evidence. Verification of the stop rule: the helper was exercised on the recorded values (4/30 with -6.667pp does not stop; 10/30 with -6.667pp stops; 17/30 with -3.333pp does not stop; 17/30 with -10pp stops), the serialization of `floor_limited` was checked on a sweep JSON, and both scripts parse cleanly; the branch fires naturally the next time a near-floor family dips. Evidence: `runs/wave16/confirm-l1-up-scale95-rows224-239` (seed 3), `-seed1` and `-seed2`, and the `repeatability`/`fresh_confirmation`/`adoption_decision` lines in `runs/measurements.jsonl`.

### ADR-127: The down-projection mechanism transfers to layer 1; nine generated families ignore the seed
- **Date**: 2026-11-28
- **Status**: Accepted
- **Context**: The only edit ever adopted on the authored surface is zeroing rows 72-95 of `blk.0.ffn_down` (ADR-033), which measured comprehension +38.5pp; every wave since has searched layer-1 `ffn_up` row scales instead. Six candidates tested whether zeroing the same rows at another layer, a softer half-scale, or the adjacent block 96-111 still works, and the authoritative confirmation of the one advance exposed a second problem: two runs with different seeds produced identical item counts.
- **Decision**: Screen the six candidates on the corrected exams, rebuild and confirm the advance with `scripts/confirm.ps1` on fresh OS seeds, and decide with `scripts/decide.ps1`. When the second seed reproduced the first exactly, read the generator to establish whether a fresh seed draws fresh items.
- **Consequences**: The mechanism transfers to layer 1 and nowhere else. `l1-down-zero-rows72-95` advances at v4 652->667 (+15), the largest gain measured on the corrected exams, with a broad profile rather than a tradeoff: public-code +9.524pp (25->35), recall +4.615pp (95->101), code-repo +1.905pp, bugfix-repo +0.952pp, and no family below -2.857pp. Layer 2 rejects on comprehension -7.407pp, the layer-1 half-scale on context -6.667pp, the layer-2 half-scale on comprehension -5.185pp, the adjacent block 96-111 at layer 1 on code-long -9.524pp, and the same block at layer 0 at S1 on calibrated context -6.667pp. So the edit needs the layer-1 location, the exact 72-95 rows, and the full zero; a softer version is not a safer version. Fresh confirmation then stopped the survivor at generated code-long 28/30 -> 18/30 (-33.333pp, 11 items flipped pass->fail on a task where the incumbent passes 28), a loss the authored v4 code-long family showed only as -2.857pp; `decide.ps1` rejected it, so the incumbent stays. The second seed reproduced the first exactly, which is correct given the generator: reading `src/itemgen.rs` shows that reasoning and comprehension vary with the seed while recall, context, coding, code-long, bugfix, bugfix-long, bugfix-repo, public-code and code-repo are built from the item index alone, so a run with a different seed measures the same tasks. This means (1) the code-long collapse is deterministic and reproducible on that task set, not noise, so the rejection is sound, and (2) the confirmation's claim of "freshly generated items" holds for only two of eleven families; for the other nine a fresh OS seed is a repeat measurement, which is exactly the generator-template overfitting G-004 warns about. Fixing the generator so every family varies with the seed is the next task and is required before confirmation evidence for those families can be called fresh. Evidence: `runs/wave17/fast-results.jsonl`, `runs/wave17/confirm-l1-down-zero-rows72-95-seed1` and `-seed2`, and the `fast_screen`/`fresh_confirmation_stopped`/`adoption_decision`/`wave_summary` lines in `runs/measurements.jsonl`.

### ADR-128: Every generated family now varies with the seed
- **Date**: 2026-11-28
- **Status**: Accepted
- **Context**: ADR-127 found that nine of eleven generated families were built from the item index alone, so an OS-drawn seed replayed the same thirty tasks: the "fresh items" claim of the confirmation protocol (G-004) held only for `reasoning` and `comprehension`, and the wave-17 survivor's two seeds produced identical code-long counts for that reason. ADR-120 had deliberately made operands index-derived to keep items distinct, so the fix had to add seed variance without reintroducing repeats.
- **Decision**: (1) Mix the seed into every generated family: recall words take a seeded offset and a seeded second word; syllogisms draw three distinct names from a seeded stream and reject a prompt already used in the family (a linear walk over the 32-name cycle made item i of one seed equal item i+11 of the next); the four bugfix families carry a seeded buggy index or loop start; coding, code-long, public-code and the repository repairs carry seeded operands so the expected value is not a constant. (2) Add `generated_items_vary_with_the_seed`: two seeds must share zero prompts in all eleven families. (3) Add `generated_public_code_expects_the_real_even_sum`: the expected value must equal the sum of the even elements of the graded array, and the graded task must vary. (4) Re-measure the eleven families' headroom on the tuning seeds, one incumbent arm per family.
- **Consequences**: The failing-first test reproduced the defect (reasoning shared 10 of 30 prompts across seeds; bugfix families shared all 30 because their function/argument pairs form a complete 6x5 product) and passes after the change, as do the existing distinctness and functional-check tests. The first seed-varied public-code build was itself broken: its expected value added a constant to the even operands, which is wrong when the constant is odd, and the headroom pass measured 0/30. The expected value now sums the actual even elements and a test pins it; `public-code` re-measured 28/30 at the tuning seed. Headroom against ADR-120's record: reasoning 8->7, recall 15->15, context 8->10, comprehension 4->4, coding 30->30, code-long 28->22, bugfix 28->30, bugfix-long 16->19, bugfix-repo 11->10, public-code 28->28, code-repo 11->19. Two families are at a ceiling (coding, bugfix) and comprehension is still near its floor at 4/30, so the surface is comparable to ADR-120's, with three families (context, bugfix-long, code-repo) improved into or within the informative band and code-long slightly lower. Every generated-surface measurement before this ADR describes the old, seed-independent items; for the nine index-only families those measurements were repeat measurements, which is why wave-17's second seed agreed exactly, and the ADR-127 rejection stands because the code-long collapse reproduced deterministically. Evidence: `runs/wave18/headroom-gen-*.json`, the `generated_headroom` lines in `runs/measurements.jsonl` (the 0/30 public-code line is superseded by the fixed 28/30 line), and the new tests in `tests/instrument.rs`.

### ADR-129: A confirmation stop must be able to resolve the floor; the layer-1 down edit is a real tradeoff
- **Date**: 2026-11-28
- **Status**: Accepted
- **Context**: On the seed-varying generator (ADR-128), the wave-17 survivor `l1-down-zero-rows72-95` was confirmed three times. Seed 1 stopped at generated recall 17->15, a two-item dip; the ADR-126 headroom guard passed it because 17 of 30 clears the one-third bar, yet at n=30 the -5pp floor is 1.5 items, so a two-item swing trips it while a paired test on two discordant items can never be significant (p=0.5 at best). Seed 2 stopped at the same small-dip scale and never reached the families later in the order. Seed 3 measured a complete generated surface up to `code-long` and found 23/30 -> 6/30, a -56.667pp collapse that is unambiguously resolvable.
- **Decision**: (1) `Test-FloorStop` requires both conditions for a stop: the family has headroom (at least one third of items passing) and the breach is at least three net item losses, so a two-item dip at n=30 is recorded as `floor_limited` with its `items_lost` and the run measures on. (2) `decide.ps1` still rejects every floor breach on a completed sweep; the rule change only decides when a run may end early, so no adoption rule was relaxed. (3) `decide.ps1` gains `-ScreenWave` so a candidate re-confirmed on a later surface keeps its screen evidence in the wave that recorded it, instead of a spurious "no screen result" rejection.
- **Consequences**: Seed 1 and seed 2 of the re-confirmation would now measure past their two-item and one-item dips and complete the surface, which is what exposed the code-long collapse. The re-confirmation settles the wave-17 question: the layer-1 down-projection edit is a genuine cross-surface tradeoff, not an artifact. Authored v4: 652->667 with public-code +9.524pp (25->35) and recall +4.615pp (95->101), no family below -2.857pp. Generated fresh surface: code-long 23/30 -> 6/30 on varied tasks (seed 3) and 28/30 -> 18/30 on the index-only tasks (wave 17), so the collapse reproduces in kind on both item sets and is the binding reason for rejection. The calibrated surface was never reached because the generated stop precedes it, so this candidate's calibrated evidence is absent by design; under the new rule it would be measured. `code-long` is now the binding family for down-projection edits the way comprehension and recall were for `ffn_up` row scales, and any future stacked edit must show it does not cost three-argument code generation. Verification of the helper: seven recorded cases pass (17/30 at -6.667pp does not stop; 4/30 at -6.667pp does not stop; 17/30 at -10pp stops; 10/30 at -13.333pp stops; 17/30 at -3.333pp does not stop; 28/30 at -33.333pp stops; 38/105 at -5.714pp stops), and both scripts parse cleanly. Evidence: `runs/wave18/confirm-l1-down-zero-rows72-95`, `-seed1-twoitem-stop`, `runs/wave17/confirm-l1-down-zero-rows72-95-seed1`/`-seed2`, and the `fresh_confirmation_stopped`/`adoption_decision`/`wave_summary` lines in `runs/measurements.jsonl`.

### ADR-130: Q2 catches code-generation collapse cheaply, and the gain localizes to rows 72-87
- **Date**: 2026-11-28
- **Status**: Accepted (with one open decision recorded below)
- **Context**: ADR-129 established that zeroing rows 72-95 of `blk.1.ffn_down` gains authored public-code +9.524pp and recall +4.615pp while collapsing generated code-long (23/30 -> 6/30). The collapse was invisible to the screen: the authored v4 code-long family moved only -1.905pp to -2.857pp, so such a candidate always advanced and always died six minutes later in confirmation. The full zero also produced the best corrected-surface result of the project, so finding the sub-range that keeps the gain without the collapse was the highest-value search available.
- **Decision**: (1) Add a Q2 stage to `scripts/screen.ps1`: a ten-item generated `code-long` probe at the tuning seed, compared with the incumbent prefix recorded at the same seed (`runs/wave11/tuning/inc-gen-code-long.json`, 22/30), rejecting at -20pp. The threshold leaves room for one item of noise either way and targets a collapse, not a small loss. (2) Screen seven candidates: the three 8-row thirds of the band, both 16-row halves, a 0.25 scale over the full band, and the full zero as a positive control that Q2 must catch. (3) Confirm every Advance on fresh OS seeds.
- **Consequences**: Q2 is validated by its own control. The full zero, which collapsed code-long in confirmation, was rejected by Q2 at 3/10 versus 9/10 (-60pp) in 29 seconds; Q2 also rejected rows 88-95 (4/10, -50pp), rows 80-95 (6/10, -30pp) and the 0.25 scale (6/10, -30pp) before any of them reached a confirmation. The localization is exact: the code-generation damage lives in rows 88-95, while rows 72-87 carry the gain. `l1-down-zero-rows72-87` scored v4 652->663 (public-code +11.429pp, 25->37; code-repo +3.810pp; context +2.857pp; costs reasoning -3.597pp, code-long -1.905pp, coding -1.905pp, bugfix-long -1.905pp) with Q2 at 8/10, and `l1-down-zero-rows72-79` scored v4 652->658 (public-code +7.619pp, 25->33; code-long +2.857pp; bugfix-long +2.857pp; costs reasoning -3.597pp, recall -3.077pp) with Q2 at 9/10, 0pp. Rows 80-87 alone reject on the authored recall floor (-5.385pp), so the band is not uniformly good and the sub-range matters. Two confirmation facts from `l1-down-zero-rows72-87`: seed 1 stopped on generated bugfix-repo 21/30 -> 17/30, which did not replicate on seed 2 (20->19), and seed 2 completed with the **calibrated** surface at quality Adopt (pooled p=0.00235; comprehension +13.333pp, context +10.000pp, recall +13.333pp, bugfix +6.667pp) while code-long rose 19->24 and public-code 29->30. `decide.ps1` still rejected it: on three two-item generated dips (a `floor_limited` row by the ADR-126/-129 rule) and two cross-surface disagreements (generated code-long +16.667pp against authored -1.905pp; generated reasoning +10.000pp against authored -3.597pp).
- **Open decision (needs the user)**: The instrument now states, in its own output, that a two-item dip on a thirty-item family cannot resolve a 5pp threshold, and `confirm.ps1` therefore refuses to stop on one. `decide.ps1` rule 2 nevertheless rejects on exactly such a dip. That asymmetry means the adoption gate is more sensitive than the instrument that feeds it, and `l1-down-zero-rows72-87` is the first candidate where it decides the outcome: its calibrated surface reached Adopt with p=0.00235 and its generated losses were all two items. Two options, both requiring sign-off because either changes what the project accepts: (a) raise the confirmation item count for the floor families so a two-item dip is genuinely below threshold (cost: more probing per candidate); or (b) make rule 2 resolution-aware, rejecting only when the net item loss is at least three, matching the stop rule. The writer did not change rule 2: relaxing an adoption gate in the same change that would benefit from it is the kind of gate-gaming PRINCIPLE-000 forbids, and the project's standing rule is that quality doubts go to the user. Until a decision is recorded, candidates with this profile stay rejected, and the rejection reason will name the unresolvable rows so the record is honest rather than silent.
- **Also fixed**: `confirm.ps1` built one `floor_limited` list across both surfaces and attached it to each sweep, so the calibrated sweep claimed generated rows it never measured; the list is now filtered to the surface being written.
- **Evidence**: `runs/wave19/fast-results.jsonl`, `runs/wave19/confirm-l1-down-zero-rows72-87-seed1`/`-seed2`, `runs/wave19/confirm-l1-down-zero-rows72-79-seed1`, and the `fast_screen`/`fresh_confirmation`/`adoption_decision` lines in `runs/measurements.jsonl`.

### ADR-131: Two-item dips on thirty-item families are declared unresolvable, consistently
- **Date**: 2026-11-28
- **Status**: Accepted
- **Context**: ADR-130 recorded an asymmetry that decided a candidate: `confirm.ps1` refuses to stop on a two-item dip because at n=30 a 5pp threshold needs 1.5 items, while `decide.ps1` rule 2 rejected `l1-down-zero-rows72-87` on three such dips even though its calibrated surface reached Adopt at p=0.00235. Leaving the two stages inconsistent means the same evidence is treated as noise when it would shorten a run and as proof when it would block a model, which is a rule that cannot be stated without contradiction.
- **Decision**: Raise the confirmation item count, rather than lowering the rejection rule. `confirm.ps1` gains `-Items <n>` with a default of 60 and refuses any value below 60 unless `-NoEarlyStop` is given, because at n<60 a 5pp breach can be fewer than three items and the asymmetry returns. At 60 items one item is 1.667pp, two are 3.333pp and three are 5.000pp, so a breach of the -5pp floor always represents at least three items and is by construction resolvable; the stop rule (three net items plus headroom) then matches the rejection rule exactly at that sample size. No threshold, verdict rule or family weight changes; only the number of items per family grows, which is the assumption the project already states (30 items was chosen for cost, not for resolution). The item count is recorded on every sweep and measurement line, so a 30-item historical run is never confused with a 60-item one.
- **Consequences**: The two stages now agree by construction: at n=60 the smallest expressible floor breach is three items, which is exactly the stop rule's minimum, so nothing `decide.ps1` rejects can be something `confirm.ps1` would call unresolvable. The cost is roughly double the probing time for candidates that reach the calibrated surface; candidates rejected before it (Q2 or a resolvable generated breach) still stop early, so the common rejection path does not pay. The `-Items` value is recorded on every sweep and measurement line, so a 30-item historical run is never confused with a 60-item one. This does not revisit ADR-130's candidate: `l1-down-zero-rows72-87` was measured at n=30 and its recorded verdict stands as measured; a re-run at n=60 is a new measurement, not a re-interpretation, and it is the correct way to ask whether its calibrated Adopt plus small generated dips survives at a resolution where the dips mean something. The ADR-130 open decision (a resolution-aware rule 2) is therefore superseded by a measurement change that needs no rule change at all, which is the safer of the two options because it cannot admit a candidate on noise, it can only measure more precisely.
- **Evidence**: ADR-126/-129 (headroom and resolution), ADR-130 (the asymmetry and the candidate it decided), and `runs/measurements.jsonl`.

### ADR-132: The generator must supply 60 distinct tasks per family; grid formulas could not
- **Date**: 2026-11-28
- **Status**: Accepted
- **Context**: ADR-131 raised the confirmation to 60 items per family so a -5pp floor breach is always three items. The first 60-item run refused to start: `fresh-recall-... has 60 items but only 30 distinct prompt(s)`. Audit of `src/itemgen.rs` showed why: most families built their task from the item index over a grid (recall walked a 30-word pool, bugfix families a 6x6 name grid, reasoning a 17-step operand cycle, code families constant arguments), so the task set repeated at 30 and a 60-item request re-measured the same tasks. The seed mixing added in ADR-128 shifted those grids rather than changing them, so a new seed produced the same task set in a different order: the cross-seed test caught it at 30 of 30 prompts shared for recall and 9 of 30 for bugfix.
- **Decision**: (1) Replace grid formulas with seeded draws plus in-family rejection (`first_unseen` draws a task and rejects a prompt this family already used), which both supplies 60 distinct tasks and makes the task set depend on the seed. (2) Enlarge the smallest task spaces: the buggy index and loop start now range over 1..9 instead of 1..5, so a family has at least 324 combinations. (3) Add `every_generated_family_can_measure_sixty_items`, which went red on reasoning (3 repeats), bugfix (24) and calibrated recall (30) and now passes for all eleven generated and seven calibrated categories. (4) Restate the cross-seed test as the property that matters: a new seed must not re-measure the same task set, asserted as at most 20 percent overlap, because independent draws may collide by chance and zero overlap is not a property of random draws.
- **Consequences**: Every family can now serve a 60-item confirmation, and the 60-item before arms are the new headroom record (of 60): reasoning 18, recall 27, context 15, comprehension 9, coding 60, code-long 40, bugfix 51, bugfix-long 13, bugfix-repo 27. Four of those sit below the one-third bar the stop rule requires for headroom (comprehension 9, bugfix-long 13, context 15, reasoning 18 at 30 percent), so those families can record `floor_limited` rows and contribute to a pooled verdict but can never end a run early; coding is at a ceiling. The change also means the generated surface's difficulty shifted slightly relative to ADR-128's record: reasoning operands are drawn from 2..17 rather than an 11x7 grid, and the bug families have larger spaces, so generated numbers before this ADR are not comparable item for item. What is comparable is the family-level picture: the 60-item confirmation of `l1-down-zero-rows72-87` measured generated code-long rising 40/60 to 44/60 and bugfix-long 13 to 16, with reasoning 18 to 15, comprehension 9 to 7 and bugfix-repo 27 to 23 (a four-item loss on a 45 percent headroom family, so a valid stop under ADR-129). The code-generation damage ADR-129 attributed to the full zero does not appear for the 72-87 range in either arm, which is the point of the localization. Evidence: `tests/instrument.rs`, `runs/wave19/confirm-l1-down-zero-rows72-87-n60-seed1`, and the `fresh_confirmation_stopped` lines in `runs/measurements.jsonl`.

### ADR-133: The 72-87 range trades code generation for repository repairs, reproducibly
- **Date**: 2026-11-28
- **Status**: Accepted
- **Context**: ADR-130 localized the layer-1 `ffn_down` 72-95 zero: rows 88-95 carry a code-generation collapse, rows 72-87 carry the v4 gain, and `l1-down-zero-rows72-87` reached Adopt on the calibrated surface at n=30 (pooled p=0.00235) while being rejected on two-item generated dips that the instrument called unresolvable. ADR-131 raised resolution to 60 items so a floor breach is always three items, and ADR-132 made the generator able to supply 60 distinct tasks. With both in place the candidate was measured at n=60 on two independent seeds, giving four runs in total (two at n=30, two at n=60).
- **Decision**: Read the four runs as one repeatability record and close the candidate on it. No further seeds are warranted: the sign of both binding families is identical in all four runs.
- **Consequences**: The tradeoff is reproducible and correctly rejected. Generated `code-long` rose by 5, 5, 4 and 4 items across the four runs, so the 72-87 range genuinely repairs the three-argument code-generation damage the full zero caused (ADR-129). Generated `bugfix-repo` fell by 4, 1, 4 and 5 items, so the range also genuinely costs repository repairs, and at n=60 that is -6.667pp and -8.333pp — breaches of exactly four and five items, resolvable by construction and therefore not an artifact of a small sample. G-003 rejects a quality regression regardless of gains elsewhere, so `l1-down-zero-rows72-87` is Reject on evidence that no longer depends on the resolution question that ADR-130 raised. Two secondary facts: `coding` sat at its 60-item ceiling (60/60 both arms in both n=60 runs), so it cannot show a gain or a loss and the family is exhausted as a signal; and the calibrated surface was never reached in either n=60 run because a resolvable generated breach stopped the run first, so the calibrated Adopt observed at n=30 is not contradicted, it is simply not re-measured. The remaining search direction follows directly: the 88-95 rows carry the code-generation damage and the 72-87 rows the repo-repair cost, so no sub-range of 72-95 avoids both, and the next attempt should either stack 72-87 with a compensating edit aimed at `bugfix-repo` or leave this tensor for a different mechanism. Evidence: `runs/wave19/confirm-l1-down-zero-rows72-87-seed1`/`-seed2` (n=30), `-n60-seed1`/`-n60-seed2` (n=60), and the `repeatability` line in `runs/measurements.jsonl`.

### ADR-134: The layer-1 ffn_down 72-95 band is exhausted; every sub-range costs a family
- **Date**: 2026-11-28
- **Status**: Accepted
- **Context**: ADR-130 localized the layer-1 ``ffn_down`` 72-95 zero to a gain region (72-87) and a damage region (88-95). ADR-133 showed the 72-87 range trades code generation for repository repairs reproducibly at n=60. The remaining hope was that the smallest, cleanest sub-range, rows 72-79, would sit below the repo-repair cost, because it excludes both the 80-87 recall damage and the 88-95 code-generation damage. It was measured at n=60 on two independent seeds.
- **Decision**: Close the band. No further row-range candidate inside 72-95 is screened, because the family pattern is now fully mapped and every point in it costs something.
- **Consequences**: Both seeds reproduce the signature, so it is not a sampling artifact. Seed 1: code-long 36/60 -> 48/60 (+12 items), bugfix-repo 21/60 -> 16/60 (-5), context 19 -> 21, reasoning 15 -> 18, comprehension 11 -> 7. Seed 2: code-long 45/60 -> 51/60 (+6 items), bugfix-repo 23/60 -> 17/60 (-6), context 14 -> 20 (+6), recall 36 -> 34, comprehension 10 -> 7. The complete map of the band, with each entry measured rather than inferred: 72-79 costs generated bugfix-repo 5 to 6 items and gains code-long 6 to 12; 72-87 costs bugfix-repo 4 to 5 and gains code-long 4 to 5; 80-87 alone rejects on the authored recall floor (-5.385pp); 88-95 collapses code-long by 50 points; 80-95 by 30; the 0.25 scale over 72-95 by 30. Every range that avoids the code-generation collapse gains code-long, and every range that avoids the recall collapse costs repository repairs. The two effects therefore are not separable by choosing rows inside this tensor: the same rows carry both. ``l1-down-zero-rows72-79`` is Reject. What remains for this mechanism is a dose response (a partial scale at 0.9, 0.75, 0.5 or 0.25, screened in wave 21), which is the only lever that could let code-long respond before repo repairs do; if the dose curve turns out to be monotone together, the mechanism is closed and the next attempt should come from a different tensor. One more fact worth recording: ``coding`` sat at 60/60 in every n=60 arm across all four runs, so the family is at a hard ceiling and contributes nothing to any decision; ``comprehension`` fell 4, 3, 4 and 3 items across the four n=60 runs, consistently negative. Evidence: ``runs/wave20/confirm-l1-down-zero-rows72-79-n60-seed1``/``-seed2``, ``runs/wave19/confirm-l1-down-zero-rows72-87-n60-seed1``/``-seed2``, and the ``wave_summary`` lines in ``runs/measurements.jsonl``.
