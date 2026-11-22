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

## First increment (this repository)

- `Cargo.toml`: no dependencies, release LTO profile.
- `src/lib.rs`: `Edit`, `EditSpec`, `Axis`, `Value`, `Tensor`, `Metrics`, `judge`.
- `tests/core.rs`: four failing-first tests for validation, row/col distinction, speed metric
  direction, and the full verdict rule.
- `src/main.rs`: command skeleton (`help` today; `plan` and `judge` next).

## Next milestones

1. JSON edit-spec parser and `anvil plan --spec ...` dry-run (no model load).
2. GGUF tensor reader/writer with memory mapping; row/col edit application on real weights.
3. One-process fast test harness: frozen item set, pinned hashes, random-patch control,
   saved-generation regrade, `qualityPerSec` report.
4. Analyst adapter: propose edits from a structured diff/prompt, constrained to the validated spec;
   human gate before any edit touches a sealed artifact.

Host note: this box has no MSVC linker; use `cargo +stable-x86_64-pc-windows-gnu test` (recorded as
the project test command).
