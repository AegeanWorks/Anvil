# Project Guidelines

Rules for this project only, written by people or AI agents. They add to AIKit's principles and
rank below them: a guideline never overrides a principle (PRINCIPLE-000 R6, PRINCIPLE-001 R4).
Add one with `python aikit.py guideline <name> "<rule>" --source <user|ADR-NNN|person>`, or by
hand as one line below in the form `- **G-NNN** (source): rule`; IDs are never reused.

Persisted state carries a format version. A loader refuses a version it does not support,
without modifying or quarantining that file; older versions migrate when a migration exists.

## Rules
- **G-001** (user): Every edit/probe/judge cycle must append one measurement log line to runs/measurements.jsonl with spec digest, manifest hash, metrics, verdict and host context; article claims must cite those logs.
- **G-002** (user): No analyst proposal may be written or applied without ANVIL_APPROVER=human; a dry proposal print is always allowed and every applied proposal must be followed by a judged measurement log.
- **G-003** (user): For benchmark verdicts, quality changes decide first (regression rejects, gain adopts even if slower); speed decides only at equal quality, and every comparison must log before/after median_ms, tok/s and speed_ratio.
- **G-004** (user): Confirmation of improvement must use freshly generated items with a seed that was not chosen by the analyst — prefer `--random-seed` (OS entropy drawn at run time) over a hand-picked `--seed`; fixed exams are for tuning only and must not be quoted as unbiased evidence. Randomizing the seed does not by itself prevent overfitting to the generator's fixed templates: confirm across independent item surfaces and keep claims limited to measured families (ADR-053).
- **G-005** (user): Every GGUF the pipeline reads or writes lives in the model store (ANVIL_MODELS_DIR, default E:\CodingWorkspace\AI-Models\Anvil-Models); scripts must write models only through Get-ModelPath in scripts/lib.ps1 and never under runs/.
- **G-006** (user): A candidate chain is a delta from the current incumbent: never re-apply an edit the incumbent already carries, because scale multiplies in place and would compound (ADR-151).
