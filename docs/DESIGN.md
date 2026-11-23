# Anvil design: what we carry from crucible

Crucible is archived (`projects/archive/crucible`). It proved the *discipline* and found the
*failure modes*; anvil keeps the discipline and rebuilds the loop in Rust so one edit→test cycle
is measured in milliseconds, not minutes.

## Carried rules (binding unless an ADR changes them)

1. **Direct weight edits, no gradients.** Weight-space programming from crucible's WSP tracks:
   propose a small set of tensor cells, edit them, regrade. Anvil's `Edit` / `Tensor` types pin
   this contract in `src/lib.rs`.
2. **Units have an axis.** Crucible's WSP4 defect: analyst units are residual-stream coordinates
   (0..hidden) and therefore **rows** of `mlp.down_proj.weight[hidden, intermediate]`, not columns.
   Anvil exposes `Axis::Row` explicitly; `tests/core.rs` fails if row and column edits ever produce
   the same tensor.
3. **Cap the edit surface.** Crucible used ≤16 columns across 1–2 layers. `MAX_EDITS = 16` is a
   hard validation gate.
4. **Fail closed on identity.** Missing split files, pin hashes, seals or approval variables must
   stop the run, never fall back to retired v1 data. The WSP4 seal guard in crucible was added only
   after review; anvil puts the guard before model load.
5. **A verdict is a gate, not a vibe.** Crucible's win rule is encoded in `judge()`: ≥10pp over
   base, >5pp over the best matched random control, sanity drop ≤2pp, and no quality-per-second
   regression.
6. **Speed metric is multiplicative.** `qualityPerSec = pass_rate × median_tok_s` (crucible
   ADR-068). Dividing by tok/s inverted speed and misled several historical runs.
7. **Never weaken a test silently.** Every behaviour fix here starts with a failing test.
8. **Regrade without decode where possible.** Crucible's best evidence was regrading saved
   generations under a pinned grader; anvil should separate "decode once" from "score many".

## Deliberately not carried over

- **Python/torch training loop.** It dominated cycle time; anvil is Rust-first, std-only for the
  core, with model IO as an explicit later boundary.
- **Analyst server with implicit trust.** Crucible's `/evals/train` allowlist had a fail-open
  fallback to the burned v1 manifest. Anvil has no long-lived API in the first iteration.
- **Copy-pasted scorer families.** WSP5/5b/5c/6/7/8 each independently had the same trailing
  `--force` parser bug and missing coverage guards. One shared judge/metrics implementation here.
- **Hand-maintained prior-wall lists.** Crucible froze v13/v14 walls without checking v12/v13.
  A future "wall registry" must be single-source.

## Architecture contract (hard constraints)

- **Functional core** (`src/lib.rs`, `src/json.rs`, `src/state.rs`, `src/gguf.rs`, `src/harness.rs`,
  `src/analyst.rs`): pure data and pure transitions. No `std::fs`, `std::env`, `std::process`, `std::time` or network. A test
  (`tests/architecture.rs::core_modules_import_no_io`) fails if that changes.
- **Imperative shell** (`src/shell.rs`): the only module that reads args/files and writes stdout or
  stderr. It parses edge bytes into core values, calls transitions, and performs `Effect`s.
- **I/O at the edges**: JSON specs and metrics enter as text at the CLI boundary; the core sees
  only parsed `EditSpec`/`Metrics`. GGUF bytes enter through a shell-owned memory map (Win32
  `CreateFileMapping`/`MapViewOfFile`, Unix fallback) and the core edits a byte slice. Probe
  commands are spawned only by the shell when it performs `Effect::RunProbe`.
- **Explicit state machine**: `Workflow` is `Draft → Parsed → Validated → Applied → Edited →
  Probed → Measured → Judged → Reported`, with the analyst branch
  `Proposed → Approved → Validated → …`. Every illegal transition is a typed `Err` with Why/Fix,
  and both legal walks and refusals are tested. The core compares an approval string passed by the
  shell; it never reads an environment variable itself.
- **Human gate (G-002)**: analyst signals can always be dry-printed, but writing or applying a
  proposal requires `ANVIL_APPROVER=human`, read at the edge and passed into `approve()`.

This makes the programmer loop deterministic: `plan` never loads a model, `judge` never decodes,
and `run` is the same pure walk with edge-provided metrics.

## First increment (this repository)

- `Cargo.toml`: no dependencies, release LTO profile.
- `src/lib.rs`: `Edit`, `EditSpec`, `Axis`, `Value`, `Tensor`, `Metrics`, `judge`, `spec_from_json`,
  `metrics_from_json`.
- `src/json.rs`: dependency-free JSON reader (objects, arrays, strings, numbers, escapes; rejects
  trailing bytes) — programmers get a familiar spec format without a crate dependency.
- `src/state.rs`: the `Workflow` state machine and `Effect` type.
- `src/shell.rs` + `src/main.rs`: `anvil plan|judge|run`, all I/O at the edge.
- `examples/spec.json` and `examples/metrics_*.json`: copy-pasteable inputs.
- `src/gguf.rs`: pure GGUF header/tensor reader and f32 row/col editor; `tests/gguf.rs` (3 tests)
  builds a real 120-byte GGUF and verifies that a row edit changes only that row's 3 floats while
  the header bytes stay identical.
- `tests/core.rs` (4) + `tests/architecture.rs` (5) + `tests/gguf.rs` (3) + `tests/harness.rs` (4)
  + `tests/analyst.rs` (3) + `tests/probe.rs` (2) + `tests/f16.rs` (2) + `tests/feedback.rs` (3)
  + `tests/evidence.rs` (4) + `tests/wall.rs` (2) + `tests/log_data.rs` (2)
  + `tests/wall_feedback.rs` (2) + `tests/bf16.rs` (2) + `tests/quant.rs` (4)
  + `tests/precision.rs` (2) + `tests/trend.rs` (2) + `tests/bench.rs` (5)
  + `tests/itemgen.rs` (2) + `tests/bench_feedback.rs` (2) + `tests/real_probe.rs` (4)
  + `tests/stats.rs` (8) + `tests/probe_adapter.rs` (4) + `tests/probe_resilience.rs` (1)
  + `tests/json_roundtrip.rs` (1) + `tests/itemgen_calibrated.rs` (3)
  + `tests/stats_sweep.rs` (7) + `tests/random_seed.rs` (2) = 89 tests.
  Full inventory: `docs/TESTS.md`.

Now implemented: pure GGUF F32+F16+BF16 (dtype 32) plus Q4_0/Q5_0/Q5_1/Q8_0 subset parse/edit
(`src/gguf.rs`, `src/quant.rs`), measurement-log feedback and
a citable claim table (`src/analyst.rs`, `src/harness.rs`), the pure claim-evidence gate
(`verify_claims`), a pure multi-family confirmation wall (`confirm_wall`), pure frozen harness
(`src/harness.rs`), `Effect::WriteGguf`, `Effect::RunProbe` (timeout carried as a value),
`Effect::WriteReport`, `Effect::WriteWall`, `Effect::WriteArticle`, shell mmap, the pure analyst
adapter (`src/analyst.rs`) including wall-aware feedback reweighting, pure probe-stdout metrics
parsing, and the `edit` / `full` / `harness` / `propose` / `apply-proposal` / `wall` /
`delivery-check` CLI commands. A repeatable before/after harness (`src/bench.rs`, `anvil bench
run|compare`) times a probe against a 282-item frozen exam (`exam/frozen-full-v1.json`) spanning
coding, comprehension, recall and reasoning categories from ModelDuck, and logs both quality and
speed deltas. `src/stats.rs` adds pure 95% Wilson intervals, two-sided exact McNemar and Holm
correction with a hard 30-paired-items-per-category floor; `anvil stats compare` pairs two
`probe-exam` reports by item id and refuses a verdict on underpowered or mismatched runs.
The `full` command walks
`Draft → Parsed → Validated → Edited → Probed → Measured → Judged → Reported → Walled` in one
process; `plan`, `judge` and `harness regrade` remain model-free fast paths.

**Boundary with article-writer:** anvil does not write articles. It produces the evidence an article
must cite — `runs/measurements.jsonl` (now carrying `family` tags), `runs/claims.md`, the
`delivery-check` result, and a confirmation-wall verdict. article-writer consumes those artifacts.

Project guideline **G-001** requires every cycle to append a measurement log line to
`runs/measurements.jsonl` (spec digest, manifest hash, metrics, verdict, family, timestamp, host)
so articles can cite reproducible evidence. The shell writes that line when it performs
`Effect::WriteReport`; the core only produces the log content. `project.json` runs
`anvil delivery-check` as a gate, so the evidence gate is enforced on every `aikit check`.

## Next milestones

1. **Every adoption must end with the full 11-family sweep plus `stats sweep`** against the
   incumbent (ADR-048 adopted a stacked row edit that beat the incumbent on a fresh seed). A gain on a
   subset is not sufficient (ADR-040: Q5_K_M looked equal-and-faster on three surfaces but
   collapsed generated bugfix-long by 100 points). Then look for gains in the remaining zero
   families (generated recall/context/bugfix) or for a speed improvement that keeps quality. The adopted edit (`runs/adopted-r72-95.gguf`)
   now gains on public-code (+66.7pp), calibrated reasoning (+8 to +11pp) and the fully graded
   frozen exam shows no significant regression; no measured family has a significant decline
   (ADR-028, ADR-032, ADR-033).

Host note: this box has no MSVC linker; use `cargo +stable-x86_64-pc-windows-gnu test` (recorded as
the project test command).
