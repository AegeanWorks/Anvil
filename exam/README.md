# Frozen exam

`frozen-v1.json` is a small, pinned subset of ModelDuck's item suites
(`projects/modelduck/benchmarks/suite.mjs`): `code-repair` (coding), `squad`
(comprehension) and `factual` (recall). Prompts are copied verbatim; the original
`regex` / `jsSyntax` checks are represented here as `contains` checks so the pure
Rust harness can evaluate them without a JS runtime.

The exam hash printed by `anvil bench` is computed from the item ids, families,
prompts and checks. Any edit to this file changes the hash and invalidates
comparisons against older arms.
