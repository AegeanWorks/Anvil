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

- **Functional core** (`src/lib.rs`, `src/json.rs`, `src/state.rs`): pure data and pure
  transitions. No `std::fs`, `std::env`, `std::process`, `std::time` or network. A test
  (`tests/architecture.rs::core_modules_import_no_io`) fails if that changes.
- **Imperative shell** (`src/shell.rs`): the only module that reads args/files and writes stdout or
  stderr. It parses edge bytes into core values, calls transitions, and performs `Effect`s.
- **I/O at the edges**: JSON specs and metrics enter as text at the CLI boundary; the core sees
  only parsed `EditSpec`/`Metrics`. No model IO exists yet; when added it will be a shell effect.
- **Explicit state machine**: `Workflow` is `Draft → Parsed → Validated → Applied → Measured →
  Judged`. Every illegal transition is a typed `Err` with Why/Fix, and both legal walks and
  refusals are tested. Transitions return `Effect::Print` for the shell to execute.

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
- `tests/core.rs` (4 tests) and `tests/architecture.rs` (5 tests) — all written before the code
  they pin, all passing in 0.0s.

## Next milestones

1. GGUF tensor reader/writer with memory mapping; row/col edit application on real weights.
2. One-process fast test harness: frozen item set, pinned hashes, random-patch control,
   saved-generation regrade, `qualityPerSec` report.
3. Analyst adapter: propose edits from a structured diff/prompt, constrained to the validated spec;
   human gate before any edit touches a sealed artifact.
4. Effect expansion: add `Effect::WriteModel` and `Effect::RunProbe` so the shell can execute the
   real edit→test cycle while the core stays pure.

Host note: this box has no MSVC linker; use `cargo +stable-x86_64-pc-windows-gnu test` (recorded as
the project test command).
