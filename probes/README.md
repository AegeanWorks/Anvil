# Real local-model probe

This directory makes anvil measure a real local model instead of a canned stdout fixture.
No external API, no keys, no downloads: the model and inference binary already exist on this box.

## 1. Start the local inference server

```
probes/start_llama_server.cmd
```

It runs ModelDuck's `llama-server.exe` against a local GGUF on `127.0.0.1:8089` and applies the
model's own chat template. Override `ANVIL_MODEL` / `ANVIL_LLAMA_CLI` before the call if those
paths differ on your machine. Leave this terminal open while measuring. For long prompts,
set `ANVIL_HTTP_TIMEOUT_S=290` in the probe wrapper and pass `--timeout-ms 300000` so the HTTP
request fails inside the shell budget instead of racing it.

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

### Batch grading

For exams that need the Node grader, add `--batch-grading`:

```
anvil probe-exam --exam exam/v4-split/coding.json --probe probes/probe_inc.cmd ^
  --grader "node probes/grade_checks.mjs" --batch-grading ^
  --out runs/coding.json --timeout-ms 300000
```

`gate` accepts the same flag and runs one grader process per exam file per arm. The batch
protocol is stdin/stdout JSON: request `{"version":1,"items":[{"id","answer","checks"}]}`;
response `{"version":1,"results":[{"id","passed","total"}]}`. Result order and ids must match
the request exactly, and every total must equal that item's check count. Invalid batches fail
closed and are counted as grader failures. Omitting the flag preserves one grader process per
item for custom graders.

### Rust-native HTTP probe

The Python adapter remains supported, but local llama.cpp can now be probed without spawning
an interpreter per item:

```
anvil probe-exam --exam exam/v4-split/coding.json ^
  --probe-http http://127.0.0.1:8089/v1/chat/completions ^
  --grader "node probes/grade_checks.mjs" --batch-grading ^
  --out runs/coding.json --timeout-ms 300000
```

`gate` accepts `--before-http` and `--after-http`. URLs must be HTTP and resolve only to
loopback addresses. The client enforces one absolute deadline, bounds response size, supports
Content-Length and chunked bodies, and preserves the `{text,tok_s}` contract.

For parallel probing, start llama.cpp with the desired slots (for example `-np 4 -c 4096`) and
pass `--jobs 4`, or pass `--jobs auto` to read `total_slots` from `/props`. Auto mode requires
a positive integer, caps workers at 64 and the item count, and uses the smaller count when gate
endpoints differ.
Concurrency is intentionally limited to Rust HTTP probes; command probes stay serial. Reports
add `jobs`, `wall_elapsed_ms` and `wall_items_per_sec` without reordering outcomes or changing
the legacy median-latency field.

### Validated baseline reuse

`gate` can save the unchanged before arm with `--save-baseline runs/incumbent-baseline.json
--baseline-model runs/adopt-plus-r144.gguf`, then skip it on later candidates with
`--reuse-before runs/incumbent-baseline.json`. The before transport is still supplied for exact
identity comparison but is not executed. Model fingerprint, exam identity, endpoint, grader,
timeout, jobs and batch mode must all match; failed probes and tampered caches are refused.
With `--jobs auto`, the cache stores the effective numeric slot count after metadata discovery.
Reuse keeps the incumbent offline: its cached jobs value is used and only the candidate endpoint
is queried for current slot metadata.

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

## Local model inventory

`C:\Users\Yunus-Emre\.modelduck\models` holds 16 GGUFs (set `ANVIL_MODEL` to use any of them):
qwen2.5-coder 0.5B/1.5B, qwen2.5 0.5B/1.5B, Llama-3.2-3B, Phi-3.5-mini, SmolLM2-135M variants,
and `train-run16a/b` fine-tunes. `.cache/brain/models` holds the SmolLM2-135M-Q8_0 used for the
adopted edit. Measured on seed 913500 with 30 generated items per family:

| model | reasoning | recall/context/bugfix/public-code | tok/s |
|---|---:|---|---:|
| SmolLM2-135M-Q8_0 | 0/30 | partly solvable (public-code 10/30) | ~240 |
| qwen2.5-coder-0.5B-Q8_0 | 12/30 | mostly 30/30 | ~50-67 |
| train-run16a-Q8_0 | 18/30 | 30/30 | ~23 |

Zero-row edits in `blk.0.ffn_down` were searched on qwen (layers 0/1/5, rows 0/48/72) and
train-run16a (rows 0/48/72): none improved generated reasoning; qwen's calibrated reasoning moved
72 -> 74-75/100, which is not significant. ADR-034 records the inventory and null results.

## Faster fine-tune: Q4_K_M from F16

`runs/train16b-q4km.gguf` is `train-run16b-F16.gguf` (2,950 MB) quantized with the local
`llama-quantize.exe ... Q4_K_M 4` to 940 MB. On two fresh seeds it matched F16 exactly on generated
reasoning (18/30) and bugfix (30/30), McNemar p=1.0, while throughput rose from 16.0 to 41.2 tok/s.
`bench compare` logged qualityPerSec 9.58 -> 24.72, verdict Adopt. This differs from the rejected
Q4_0 experiment in ADR-026: k-quant from F16 preserves quality, hand-reconversion of Q8_0 does not.
ADR-035 records the decision; this is a speed improvement on a different model, not a replacement
for the adopted SmolLM2 weight edit.

ADR-038 records a further rejection: F16-sourced Q4_K_M on SmolLM2 keeps public-code (30/30)
but collapses calibrated reasoning by 17-21pp (p<0.001). Q4_K_M is safe on the larger fine-tune
but not on this 135M model.

ADR-037 records another rejection: requantizing the adopted **Q8_0** edit to Q4_K_M keeps
public-code at 30/30 but collapses calibrated context from ~100/100 to ~27/100 (p=0.000000).
Precision reduction must start from F16, not from an already-quantized file.

ADR-036 records a null result: zeroing rows 72-95 in the F16 fine-tune **before** quantizing to
Q4_K_M gave no quality or speed gain (reasoning +1 then -1 item, p=1.0 on both seeds). The row edit
does not transfer from SmolLM2 to the larger fine-tune.

## Grading the full frozen exam

Add `--grader "node probes/grade_checks.mjs"` to `probe-exam`. The shell passes the answer and checks
to the grader through `ANVIL_GRADE_JSON`; the grader runs JS tests in a timeout-bounded `vm` sandbox
and returns `{passed,total}`. Each `jsTests` case is invoked inside its own 1 s bounded script, so an
answer whose function body never returns fails that case instead of hanging the grader and turning a
whole arm into failed probes (ADR-140). Without a grader, the core only scores
`exact`/`contains`/`number`/`choice` (136 of 286 checks). With it, all 286 checks are scorable. Run
the server with `-c 16384` because two exam prompts exceed 8k tokens; those two are recorded as
`failed_probes` and scored zero.

On the fully graded exam the adopted edit scored 9/286 versus the base model's 11/286 — an
item-level McNemar p=0.500 with only 2 discordant items, i.e. no significant regression — while
throughput rose from 161.5 to 178.3 tok/s.

## Adopted edit (waves 2-4, 2026-11-23)

`anvil stats sweep` over the adopted model's three-surface confirmation (230 paired items, seed
913413) returns `verdict Adopt`, pooled p≈0: public-code +66.7pp (Holm p=0.000006), calibrated
reasoning +8pp (Holm p=0.043), context -1pp (p=1.0). No category was skipped.

Current adopted model: `runs/adopt-plus-r144.gguf` — the rows 72-95 edit below plus rows 144-159
of `blk.0.ffn_down.weight`. On three seeds (including a fresh unseen 913650) the full 11-family
`stats sweep --require-complete` returned Adopt with pooled p=0.0015 / 0.000076 / 0.0034; the gain
is +9 items each in bugfix-repo and code-repo with no significant decline (ADR-048).

Previous adopted model: `runs/adopted-r72-95.gguf` — zeroes rows 72-95 of `blk.0.ffn_down.weight`
in two 16-row edits. Confirmed on two fresh seeds across three surfaces: public-code
`10/30 -> 30/30` (+66.7pp, p=0.000002), calibrated reasoning +8pp and +11pp (both significant),
calibrated context -1pp and -3pp (not significant; gate passes). An 11-category sweep found no
quality regression. `bench compare` logged qualityPerSec `73.7 -> 215.9`, verdict **Adopt**.

The superseded `runs/range-48.gguf` (rows 48-95) also gained quality but caused a significant
decline on easy calibrated context items (p=0.000977); the narrower 72-95 edit keeps the gains
without that loss (ADR-032/033). Earlier waves are in ADR-023/024.

## Factorized scale probes (2026-11-24)

Two local wrappers isolate the confounded row blocks from the scale-0.5 candidate:

- `probe_hybrid_a.cmd` → `127.0.0.1:8260`, `runs/hybrid-a.gguf`:
  rows 72-95 scaled 0.5, rows 144-159 kept zero.
- `probe_hybrid_b.cmd` → `127.0.0.1:8262`, `runs/hybrid-b.gguf`:
  rows 72-95 kept zero, rows 144-159 scaled 0.5.
- `probe_row128.cmd` → `127.0.0.1:8264`, `runs/row128.gguf`:
  incumbent plus rows 128-143 zeroed.
- `probe_col015.cmd` → `127.0.0.1:8266`, `runs/col0-15-scale05.gguf`:
  incumbent plus columns 0-15 of `blk.0.ffn_down` scaled 0.5.
- `probe_col1631.cmd` → `127.0.0.1:8268`, `runs/col16-31-scale05.gguf`:
  incumbent plus columns 16-31 of `blk.0.ffn_down` scaled 0.5.
- `probe_col3247.cmd` → `127.0.0.1:8270`, `runs/col32-47-scale05.gguf`:
  incumbent plus columns 32-47 of `blk.0.ffn_down` scaled 0.5.
- `probe_col1631q.cmd` → `127.0.0.1:8272`, `runs/col16-31-scale025.gguf`:
  incumbent plus columns 16-31 of `blk.0.ffn_down` scaled 0.25.
- `probe_l1col1631.cmd` → `127.0.0.1:8274`, `runs/l1-col16-31-scale05.gguf`:
  incumbent plus columns 16-31 of `blk.1.ffn_down` scaled 0.5.
- `probe_upcol015.cmd` → `127.0.0.1:8276`, `runs/up-col0-15-scale05.gguf`:
  incumbent plus columns 0-15 of `blk.0.ffn_up` scaled 0.5.
- `probe_gatecol015.cmd` → `127.0.0.1:8278`, `runs/gate-col0-15-scale05.gguf`:
  incumbent plus columns 0-15 of `blk.0.ffn_gate` scaled 0.5.

Start each detached server with the existing `llama-server.exe`, for example:

```
llama-server.exe -m runs/hybrid-a.gguf --host 127.0.0.1 --port 8260 -t 4 --no-webui -c 1024
llama-server.exe -m runs/hybrid-b.gguf --host 127.0.0.1 --port 8262 -t 4 --no-webui -c 1024
llama-server.exe -m runs/row128.gguf --host 127.0.0.1 --port 8264 -t 4 --no-webui -c 1024
llama-server.exe -m runs/col0-15-scale05.gguf --host 127.0.0.1 --port 8266 -t 4 --no-webui -c 1024
llama-server.exe -m runs/col16-31-scale05.gguf --host 127.0.0.1 --port 8268 -t 4 --no-webui -c 1024
llama-server.exe -m runs/col32-47-scale05.gguf --host 127.0.0.1 --port 8270 -t 4 --no-webui -c 1024
llama-server.exe -m runs/col16-31-scale025.gguf --host 127.0.0.1 --port 8272 -t 4 --no-webui -c 1024
llama-server.exe -m runs/l1-col16-31-scale05.gguf --host 127.0.0.1 --port 8274 -t 4 --no-webui -c 1024
llama-server.exe -m runs/up-col0-15-scale05.gguf --host 127.0.0.1 --port 8276 -t 4 --no-webui -c 1024
llama-server.exe -m runs/gate-col0-15-scale05.gguf --host 127.0.0.1 --port 8278 -t 4 --no-webui -c 1024
```

Verify `/health` on both ports before a gate. The fixed v4 screen is tuning evidence only;
any adoption still needs fresh OS-drawn seeds across independent generated/calibrated surfaces.

### Screen results

The first four candidates were rejected on the fixed v4 tuning screen (zero failed probes);
columns 16-31 advanced to the full gate:

| candidate | code-repo | public-code | comprehension | bugfix-repo | bugfix-long | verdict |
|---|---:|---:|---:|---:|---:|---|
| hybrid A | +7.6 pp | +6.7 pp | -17.7 pp | -11.4 pp | — | Reject, pooled p=0.028627 |
| hybrid B | +5.7 pp | +3.8 pp | -10.0 pp | -10.5 pp | -1.9 pp | Reject, pooled p=0.076369 |
| rows 128-143 zero | -6.7 pp | +10.5 pp | -23.1 pp | -14.3 pp | -3.8 pp | Reject, pooled p=0.000003 |
| columns 0-15 scale 0.5 | +6.7 pp | +1.9 pp | -3.1 pp | -10.5 pp | -10.5 pp | Reject, pooled p=0.036343 |
| columns 16-31 scale 0.5 | +1.0 pp | +8.6 pp | +3.1 pp | -3.8 pp | -1.9 pp | Tradeoff, p=0.279956; full p=0.546713; not adopted |
| columns 32-47 scale 0.5 | +2.9 pp | +6.7 pp | +0.8 pp | -3.8 pp | -2.9 pp | Tradeoff, p=0.671811; slower 0.866x; rejected |
| columns 16-31 scale 0.25 | +1.0 pp | +8.6 pp | +2.3 pp | -1.0 pp | -1.0 pp | Tradeoff, p=0.168978; slower 0.843x; rejected |
| layer 1 columns 16-31 scale 0.5 | +1.0 pp | +2.9 pp | +3.8 pp | +1.0 pp | -1.0 pp | Tradeoff, p=0.149613; slower 0.814x; rejected |
| ffn_up columns 0-15 scale 0.5 | +4.8 pp | +6.7 pp | +3.8 pp | -1.9 pp | -2.9 pp | Tradeoff, p=0.065245; slower 0.972x; rejected |
| ffn_gate columns 0-15 scale 0.5 | +2.9 pp | +9.5 pp | +3.1 pp | -4.8 pp | -5.7 pp | Tradeoff, p=0.479888; speed 1.017x; rejected |

The first four candidates' gains do not survive their losses in the incumbent's strong
families. Columns 16-31 avoided a significant regression on the full 1,239-item gate
(quality Tradeoff, p=0.546713) and cleared the fixed-prompt speed noise floor (1.108x).
Fresh confirmation then showed why the cross-surface rule matters: generated `bugfix`
rose 0/30 -> 30/30 (pooled p=0.000024), but two generated repo families broke the 5 pp
floor, while the independent calibrated surface was unchanged (p=1.0) and slower. The
template-specific gain was insufficient, so the incumbent stays (ADR-079).
