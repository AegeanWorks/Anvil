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
- **G-004** (user): Confirmation of improvement must use freshly generated items with a human-chosen --seed that was never shown to the analyst; fixed exams are for tuning only and must not be quoted as unbiased evidence.
