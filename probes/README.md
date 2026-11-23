# Real local-model probe

This directory makes anvil measure a real local model instead of a canned stdout fixture.
No external API, no keys, no downloads: the model and inference binary already exist on this box.

## 1. Start the local inference server

```
probes/start_llama_server.cmd
```

It runs ModelDuck's `llama-server.exe` against a local GGUF on `127.0.0.1:8089` and applies the
model's own chat template. Override `ANVIL_MODEL` / `ANVIL_LLAMA_CLI` before the call if those
paths differ on your machine. Leave this terminal open while measuring.

## 2. Capture an arm

From `projects/anvil`:

```
cargo +stable-x86_64-pc-windows-gnu run --quiet -- probe-exam ^
  --generate --category reasoning --seed 424242 --count 30 ^
  --probe "python probes/llama_cpp_probe.py" ^
  --out runs/baseline-reasoning.json --timeout-ms 20000
```

The probe reads the item from `ANVIL_PROMPT`, POSTs it to the localhost server, and prints
`{"text":"...","tok_s":N}`. Each category produces 30 items — the floor required by
`anvil stats compare`.

## 3. Confirm a change

Use a **new seed chosen by a human** (G-004), never the baseline seed, and never show it to the
analyst. Re-run step 2 for the same categories, then:

```
anvil stats compare --before runs/baseline-reasoning.json --after runs/after-reasoning.json
```

The command emits Wilson intervals, exact McNemar p, Holm-adjusted p and a `pass_gate`. It
refuses mismatched item ids, duplicates, and any category with fewer than 30 paired items.

## Measured baseline (2026-11-23)

Model: `SmolLM2-135M-Instruct-Q8_0.gguf` (Q8_0, CPU, 4 threads, chat template, temperature 0).
Seed `424242`, 30 fresh items per category. Throughput is the model's reported generation speed;
the shell also records `median_item_ms` and `items_per_sec` independently.

| category | checks | median tok/s | items/s |
|---|---:|---:|---:|
| reasoning | 0/30 | 194.9 | 3.19 |
| recall | 0/30 | 181.6 | 2.01 |
| context | 0/30 | 184.1 | 2.39 |
| comprehension | 30/30 | 198.0 | 3.32 |
| coding | 60/60 | 221.9 | 2.37 |
| code-long | 30/30 | 236.1 | 2.63 |
| bugfix | 0/30 | 232.0 | 2.78 |
| bugfix-long | 30/30 | 226.8 | 2.54 |
| bugfix-repo | 1/30 | 169.9 | 1.84 |
| public-code | 10/30 | 197.9 | 2.00 |
| code-repo | 1/30 | 226.1 | 2.65 |

"checks" counts individual checks (coding items carry two). This is a baseline of the unedited
model, not evidence for any edit. Reports live in `runs/baseline-<category>.json`.

## Grading the full frozen exam

Add `--grader "node probes/grade_checks.mjs"` to `probe-exam`. The shell passes the answer and checks
to the grader through `ANVIL_GRADE_JSON`; the grader runs JS tests in a timeout-bounded `vm` sandbox
and returns `{passed,total}`. Without it, the core only scores `exact`/`contains`/`number`/`choice`
(136 of 286 checks). With it, all 286 checks are scorable. Run the server with `-c 16384` because two
exam prompts exceed 8k tokens; those two are recorded as `failed_probes` and scored zero.

On the fully graded exam the adopted edit scored 9/286 versus the base model's 11/286 — an
item-level McNemar p=0.500 with only 2 discordant items, i.e. no significant regression — while
throughput rose from 161.5 to 178.3 tok/s.

## Adopted edit (waves 2-4, 2026-11-23)

Current adopted model: `runs/range-48.gguf` — zeroes rows 48-95 of `blk.0.ffn_down.weight` in three
16-row edits. Confirmed on two fresh seeds: public-code `10/30 -> 30/30` (+66.7pp, McNemar
p=0.000002), no quality change in the other 10 categories, and throughput improved
(tok/s `209.8 -> 213.7`). `bench compare` logged qualityPerSec `69.9 -> 213.7`, verdict **Adopt**.
Earlier waves are recorded in ADR-023/024: wave 3 (also zeroing `ffn_up`) was rejected for a
coding floor break, and the earlier rows 0-47 edit was superseded because it was slower.
