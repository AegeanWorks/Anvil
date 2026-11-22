# Frozen exams

## `frozen-v1.json` (representative, 3 items)
Fast smoke subset: `code-repair` (coding), `squad` (comprehension), `factual` (recall).

## `frozen-full-v1.json` (full anvil exam, 282 items)
Exported from `projects/modelduck/benchmarks/suite.mjs` (suite v18, `PROMPTS`) plus the five
`reasoning` items that remain in `ALL_PROMPTS` but are filtered out of v18's active suite.
This project owns the combined exam; article-writer cites its hash.

Families: `coding`, `comprehension`, `recall`, `reasoning`.
Categories carried per item: `code`, `code-long`, `code-repo`, `bugfix`, `bugfix-long`,
`bugfix-repo`, `public-code`, `code-comprehension`, `context`, `recall`, `reasoning`.

Pinned identity: **`6304c69e67aa2727`** (`anvil-frozen-full-v2`), asserted in `tests/bench.rs`.
Any edit to this file changes the hash and invalidates comparisons against older arms; re-pin
deliberately with a new assertion and ADR.

The export script lives in `reports/reforge/export_anvil_exam.mjs` (local tooling, not part of the
Rust build). `anvil bench run --exam exam/frozen-full-v1.json ...` prints families and hash.
