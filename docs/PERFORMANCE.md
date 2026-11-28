# Anvil experiment-loop performance

Measured on **2026-11-25** on Windows with an Intel Core i5-14400F, the GNU Rust toolchain,
and the incumbent `SmolLM2-135M-Instruct-Q8_0` model served by llama.cpp on CPU. The parallel
server used `-np 4 -t 8 -c 4096`; the original server configuration used one slot.

## Headline result

On 10 identical curated comprehension items, with the same Node grader and zero failed probes:

| path | median wall time |
|---|---:|
| Original: Python probe process per item + Node grader process per item | 3884.38 ms |
| Optimized: Rust HTTP + one batch grader + 4 concurrent requests | 429.61 ms |
| **Speedup** | **9.04×** |

Outcomes, category counts, passed checks and totals were identical. The fixed exam is a tuning
surface; this benchmark measures loop latency, not unbiased model quality.

## Component measurements

| change | workload | before | after | speedup |
|---|---|---:|---:|---:|
| Batch grading | 20 short-answer items, fake probe | 4641.52 ms | 737.78 ms | 6.29× |
| Rust HTTP transport | 20 real model items | 4400.16 ms | 563.75 ms | 7.81× |
| Four HTTP jobs | 20 real model items | 525.28 ms | 236.03 ms | 2.23× |
| Four HTTP jobs, project binary rerun | 20 real model items | 513.58 ms | 266.03 ms | 1.93× |
| Four HTTP jobs + batch grading | 10 real exam items | 740.84 ms | 428.46 ms | 1.73× |
| Full optimized loop | 10 real exam items | 3884.38 ms | 429.61 ms | 9.04× |
| Fully optimized cached gate | 10-item repeat gate | 2311.80 ms | 486.76 ms | 4.75× |
| Validated baseline reuse | 10-item repeat gate | 2311.80 ms | 1446.53 ms | 1.60× |
| Allocation-safe GGUF edit | one-row edit, 144 MB model | 1133.50 ms | 1106.53 ms | 1.02× |
| Fingerprint sidecar | 10-item cached gate | 1119.18 ms | 571.65 ms | 1.96× |
| Rust-first grading | 10 real exam items | 355.84 ms | 271.14 ms | 1.31× |
| Automatic HTTP jobs | 30 generated comprehension items | 2454.87 ms | 1129.97 ms | 2.17× |

The startup microbenchmark measured Python probe startup at **266.76 ms median/item** and Node
grader startup at **490.68 ms median/item** under load. Those fixed costs explained most of the
short-answer penalty.

## Reproduce

Start a four-slot local server (models live in `ANVIL_MODELS_DIR`, default
`E:\CodingWorkspace\AI-Models\Anvil-Models`):

```
llama-server.exe -m "%ANVIL_MODELS_DIR%\adopt-plus-r144.gguf" --host 127.0.0.1 --port 8280 -np 4 -t 8 -c 4096
```

Original path:

```
anvil probe-exam --exam exam/v4-split/comprehension.json --limit 10 ^
  --probe probes/probe_inc.cmd --grader "node probes/grade_checks.mjs" ^
  --out runs/old-loop.json --timeout-ms 300000
```

Optimized path:

```
anvil probe-exam --exam exam/v4-split/comprehension.json --limit 10 ^
  --probe-http http://127.0.0.1:8280/v1/chat/completions ^
  --grader "node probes/grade_checks.mjs" --batch-grading --jobs auto ^
  --out runs/new-loop.json --timeout-ms 300000
```

For a full candidate cycle the tracked pipeline is `scripts/screen.ps1` (staged screen), `scripts/confirm.ps1` (fresh-seed confirmation with deterministic arms), `scripts/decide.ps1` (adoption rules) and `scripts/rebuild.ps1` (recreate a kept model from its spec chain). `scripts/lib.ps1` documents the environment overrides for the model store, the server binary, the incumbent and the ports.

For gates, use `--before-http` and `--after-http`. `--jobs auto` reads each llama.cpp server's
configured slots; when the endpoints differ, the smaller count is used for both arms.

## Automatic HTTP jobs

`--jobs auto` replaces a manually repeated `-np N` value with one bounded loopback `GET /props`.
Anvil requires a positive integer `total_slots`, caps workers at 64 and the item count, and
fails closed on missing/invalid metadata. Identical gate endpoints are queried once; differing
arms use the smaller slot count. Command probes still require an explicit serial `--jobs 1`.
The report records the effective numeric `jobs` value, which is also part of baseline-cache
identity.

Nine alternating runs on 30 comprehension items generated from OS entropy seed
`1908871907820483098` measured 2454.87 ms with `--jobs 1` versus 1129.97 ms with `--jobs auto`
(2.17x). Outcomes, categories, passed/total checks and failed-probe counts were identical.
Per-item median latency rose from 75.91 ms to 136.56 ms under contention, while wall throughput
improved; the legacy latency metric is intentionally unchanged. This generated single-family
run is a tuning measurement, not an unbiased model-quality claim.

## Validated baseline reuse

Save the unchanged before arm once:

```
anvil gate --exams exam/v4-split ^
  --before-http http://127.0.0.1:8250/v1/chat/completions ^
  --after-http http://127.0.0.1:8251/v1/chat/completions ^
  --grader "node probes/grade_checks.mjs" --batch-grading --jobs 4 ^
  --baseline-model "%ANVIL_MODELS_DIR%\adopt-plus-r144.gguf" ^
  --save-baseline runs/incumbent-baseline.json --out runs/gate.json
```

Reuse it on later candidates with the same before transport, model file, grader, timeout and
jobs:

```
anvil gate --exams exam/v4-split ^
  --before-http http://127.0.0.1:8250/v1/chat/completions ^
  --after-http http://127.0.0.1:8251/v1/chat/completions ^
  --grader "node probes/grade_checks.mjs" --batch-grading --jobs 4 ^
  --baseline-model "%ANVIL_MODELS_DIR%\adopt-plus-r144.gguf" ^
  --reuse-before runs/incumbent-baseline.json --out runs/gate.json
```

The cache is versioned and checksummed. Reuse is refused if the model fingerprint, exact exam
names/hashes/ordered ids/categories, endpoint, model id, max tokens, timeout, jobs, grader or
batch mode differ; failed probes are never cached. The before command is still passed for
identity comparison but is not executed. Gate JSON records `baseline_source: "probed" | "cache"`.

## GGUF edit allocations

Quantized editing now reuses fixed scratch arrays instead of allocating per block, and floating
scalars are encoded directly into the output buffer. The old and new binaries produced the same
SHA-256 and precision report on the real incumbent. Seven alternating one-row edits measured
1133.50 ms before versus 1106.53 ms after (1.02x). The gain is small because full-file output and
tensor-wide requantization still dominate; sparse block patching would require an explicit
precision-semantics change and is not treated as a behavior-preserving optimization.

## Parallel blockwise edits and chunked output
Zero and scale edits now run blockwise on every supported weight type, not only Q8_0. Q4_0, Q5_0 and Q5_1 requantize each block on scoped threads that write disjoint output ranges; the precision report is a max, so chunk order cannot change it. F32, F16 and BF16 edits touch only the named elements, plus the f16 values whose reference decode/encode round trip is not the identity (infinities, NaNs, subnormals). Mean edits keep the materialized path, with decode and requantize parallelized. The GGUF writer now emits 1 MiB pieces because one 68 MB WriteFile call was slower than the same bytes in pieces.
A 2048x2048 Q8_0 tensor with two row-scale edits took 47.1 ms through the materialized reference and 3.3 ms blockwise (14.2x, 5 runs each). Measured on 8192x8192 tensors (release, two row-scale edits, 16 logical CPUs): Q4_0 edit 1132 ms to 74-102 ms, Q5_1 1482 ms to 128-171 ms, Q5_0 about 600 ms to 90-108 ms, Q8_0 121 ms to 20-30 ms. On 8192x4096 float tensors the reference took 313-655 ms and the sparse path 90-153 ms. Writing 68 MB took 343-484 ms with one write and 20-22 ms in 1 MiB pieces. Output bytes and precision reports match a materialized reference in 	ests/quant_stream_parity.rs, including every f16 bit pattern.
## JSON text and model fingerprint reads
The JSON writer now appends into one buffer and copies unescaped runs in bulk, and the reader copies plain string runs instead of pushing byte by byte. On the 698 KB curated-v4 exam, serialization fell from 25.0 ms to 1.2 ms and parsing from 5.0 ms to 3.1 ms (release, best of 5). Text output and error wording are pinned by 	ests/json_text.rs. The first fingerprint of a model file now reads 1 MiB buffers on a second thread while the serial hash runs: 256 MB took 294-339 ms instead of 336-359 ms, with the same fingerprint. The 5 ms child-status polling interval was tried at 100 us start with backoff; 40-60 item probe runs showed no difference beyond spawn noise, so it was not kept.
## Real-model edit overhead
On the real 145 MB incumbent (`runs/adopt-plus-r144.gguf`), a one-row zero edit of `blk.0.ffn_down.weight` (1536x576 Q8_0) spent most of its time outside the tensor: the workflow hashed the whole output file into an internal `gguf_digest` that nothing read (300-620 ms under load), and the GGUF reader allocated every skipped metadata string. The digest is removed, and metadata strings and fixed-width arrays are now skipped without allocation (UTF-8 is still checked; short inputs fall back to per-element skipping so truncation errors are unchanged, see `tests/gguf_metadata.rs`). The `anvil edit` command took 374-803 ms before and 190-272 ms after, with byte-identical output files. A parallel copy of the mapped input was also tried; on this loaded host it gave 94-443 ms against 190-272 ms and was not kept.
## Patch-only GGUF writes
The core now returns only the edited tensor bytes and their offset (`gguf::edit_tensor_patch`); the shell writes the unchanged prefix and suffix straight from the mapped model. `edit_tensor` and `edit_tensor_report` still return full files by splicing the patch, so every existing parity test covers the new path. When `--out` names the source file, the shell builds the full file and releases the map before writing, so `full` still replaces its input in place and `edit`/`apply-proposal` can now do the same (`tests/edit_cli.rs`). On `runs/adopt-plus-r144.gguf` (145 MB, 15 alternating runs on a loaded host), `anvil edit` took min 363 / median 744 ms before and min 285 / median 583 ms after, with all 30 output files identical; peak working set fell from 281 MB to 144 MB.
## Rust-first grading

`--rust-grading` evaluates exact, contains, number, choice and oneOf checks in Rust with
Node-matched semantics. Regex, jsSyntax and jsTests are split out and sent to one Node batch.
Exact-only exams therefore start no Node process; mixed exams still start exactly one.
Baseline caches include the grading mode, so switching modes invalidates reuse.

Seven alternating real-exam runs measured 355.84 ms with Node batching versus 271.14 ms with
Rust-first grading (1.31x), with identical outcomes and category counts. In the fully cached
gate, the same change measured 683.10 ms versus 486.76 ms (1.40x). Combining baseline reuse,
the fingerprint sidecar and Rust grading reduces the original 2311.80 ms repeat gate to
486.76 ms (4.75x).

## Model fingerprint sidecar

Baseline reuse validates the model with a 128-bit streaming fingerprint. Hashing the 144 MB
incumbent cost about 723 ms per cached gate, so Anvil now stores a versioned sidecar next to the
model. The sidecar is reused only when size, nanosecond mtime and platform file identity match;
otherwise the model is re-hashed and the sidecar atomically replaced. Corrupt sidecars fall back
to hashing, and a read-only model directory never blocks a gate.

Seven alternating cached-gate runs measured 1119.18 ms with full re-hashing versus 571.65 ms
with the sidecar (1.96x), with identical verdicts and categories.

## Rejected experiment: one giant grader batch

Flattening all 11 exam files into one batch per arm reduced Node processes from 22 to 2, but
the JavaScript-heavy payload erased the startup saving. Seven alternating full-exam runs against
a deterministic loopback mock measured 7633.51 ms with per-file batches versus 8231.91 ms with
one giant batch (0.93x), with identical reports. The change was reverted; a persistent process
using the existing small per-file batches is the next candidate.

## Overlapped persistent-grader startup

Add `--overlap-grading` alongside `--persistent-grading` and `--grader` to start a needed grader before probing the first exam file that needs it. This overlaps interpreter initialization with probing. Use this mode only when the grader can safely start while the probe runs; default persistent grading retains the previous order. Rust-first exams with only supported checks still skip the external grader. The selected mode is part of baseline-cache identity and report JSON.

Four balanced ABBA/BAAB blocks per family on fresh randomized inputs used eight items per arm and the local CPU model. For number/text checks, median gate time was **1271.94 ms before and 1181.12 ms after** (1.08x); for JavaScript checks it was **1145.55 ms and 1097.96 ms** (1.04x). Answers and reports matched within each block. First-to-last times drifted by -11.7% and -11.1% in the number/text modes, and by -14.5% and -1.1% in the JavaScript modes, so the small gains are workload- and host-dependent. Each block reused its fresh input across four balanced runs. The logged per-run evidence and seeds are in `runs/measurements.jsonl` under `overlap_abba_real_block` and `overlap_abba_real_summary`.

## Persistent grader cleanup on Windows

Windows uses a job object to own the persistent grader and its descendants before the grader starts. Terminating the job avoids starting `taskkill` on the normal path; if job creation, assignment or termination fails, the existing `taskkill` fallback is used. Quoted grader paths are supported.

Seven alternating runs on fresh randomized short-answer exams against the local CPU model measured a median gate time of **1113.58 ms before and 1058.35 ms after** (1.05x), with identical model answers and gate reports. Each arm contained eight items across eight exam files. As a drift indicator, first-to-last gate times fell 4.0% in each mode. Two fresh mock-model families also improved, but those results primarily measure orchestration rather than inference. Raw per-run timing, seeds, token rates, hashes and verdicts are recorded in `runs/measurements.jsonl` under `job_cleanup_real_trial` and `job_cleanup_gate_trial`.

## Rejected experiment: parallel gate arms

Running both HTTP arms concurrently sounded theoretically faster, but two four-slot CPU servers
contended badly: 1101.89 ms sequential versus 12735.65 ms parallel (0.09x) on a 10-item gate. The
flag was discarded. Baseline reuse is the preferred repeat-gate optimization on this host.

## Gate early stop on a screen floor

`gate --stop-on-floor <pp>` stops the after arm after the first exam file whose observed family
falls at or below the floor; inside a file that holds several families the floor is evaluated per family, matching the complete gate. The before arm and every file before the stop run exactly as in a
complete gate, so the verdict a screen would have reached is unchanged; only the tail is skipped.

Measured 2026-11-26 on the real incumbent (`runs/adopt-plus-r144.gguf`, `exam/v4-split`, 1239
items, cached 4-job baseline, Rust grading and persistent grading), replaying wave-12 candidates:

| candidate | stop | items probed | candidate wall time | decision |
|---|---|---|---:|---:|
| `l1-rows624-639-zero` | bugfix-repo at -12.381pp | 210 | 63.34 s | Reject |
| `l1-rows880-895-zero` | bugfix-repo at -6.667pp | 210 | 44.74 s | Reject |
| `l1-rows320-335-zero` | none (complete gate) | 1239 | 211.40 s | Advance, 655 -> 667 |
| `l1-rows0-15-zero` | none (complete gate) | 1239 | 187.08 s | Advance, no family at the floor |

The first two rows would have probed all 1239 items and reached the same Reject; the stop cut
~83% of the gate probes and about two thirds of the candidate's wall time. A complete candidate
run with the four-job cached baseline costs ~190-215 s on this host, so the saving is the tail of
the exam directory.

The same replay also measured run-to-run noise at the 5pp floor: `l1-rows0-15-zero` scored context
-5.714pp (58 -> 56 of 105) during wave 12 and -3.810pp (58 -> 54) in the replay, on the same model,
exam and transport. Temperature 0 is not bit-deterministic per item under continuous batching, so
a family within a few items of the floor can flip. The stop threshold is therefore a screen
filter that reaches the same decision as the complete gate on the same run; adoption still needs
fresh OS-seeded confirmation (G-004), and screen evidence is not an adoption verdict.

The replay pipeline and per-run lines are in `runs/measurements.jsonl` (`fast_screen`).

## Serving configuration for screen runs

Screen servers are launched by `runs/wave11/lib.ps1` (`Start-Llama`). Two settings were measured
on 2026-11-26 with the incumbent (`runs/adopt-plus-r144.gguf`, 144 MB) and a 40-item calibrated
bugfix exam at four jobs/slots, ABBA-ordered so host drift cancels:

| setting | median tok/s | median item latency | aggregate throughput |
|---|---:|---:|---:|
| `-t 4` (historical default) | 118.4 | 595 ms | 7.74 items/s |
| `-t 6` | 126.7 | 566 ms | — |
| `-t 8` (adopted) | 131.6 | 548 ms | 7.77 items/s |
| `-t 10` | 131.8 (20-item runs) | 534 ms | — |
| 8 slots at `-t 8` | 88.3 (per request) | 797 ms | 7.77 items/s |

Eight threads raise decode throughput by about 11% and cut item latency by about 8% versus four
threads, and leaving eight of the sixteen logical processors free keeps the grader and the OS
responsive. Eight slots do not raise aggregate throughput at all (7.77 versus 7.74 items/s) while
they nearly double per-item latency, so the server keeps four slots: the 144 MB model is not
bandwidth-bound at this batch size, and extra sequences only queue. Full-gate wall time is
host-load dominated on a shared machine (the same AA gate measured 213.6 s, 298.2 s and 439.3 s
at different times), so only the interleaved 40-item comparisons are used for the decision.

The same six identical 40-item runs score 0, 0, 0, 0, 0 and 5 passed items: temperature 0 with
four-slot continuous batching is not bit-deterministic per item, a 12.5pp swing on one item. That
is why the screen floor is a filter and adoption still requires a fresh OS-seeded confirmation
(`runs/wave11/confirm.ps1`). An AA gate on the full v4 exam scored 654-657 of 655 cached before
passes across three runs, a 0.3pp swing, consistent with per-item noise.

## Deterministic probing and measured noise

Concurrent requests to a multi-slot server change the batch composition from run to run, and that
changes sampled tokens even at temperature 0. Measured 2026-11-27 with the incumbent
(`runs/adopt-plus-r144.gguf`, 10 calibrated bugfix items, fixed seed):

| serving shape | runs | pass counts | wall for 10 items |
|---|---:|---|---:|
| `-np 1`, `-t 1`, jobs 1 | 5 | 0, 0, 0, 0, 0 | ~10.9 s |
| `-np 1`, `-t 8`, jobs 1 | 5 | 0, 0, 0, 0, 0 | ~3.3 s |
| `-np 4`, `-t 8`, jobs 1 | 5 | 0, 0, 0, 0, 0 | ~3.1 s |
| `-np 4`, `-t 8`, jobs 4 | 5 | 0, 0, 0, 0, **4** | ~1.9 s |

Sequential probing was reproducible in 15 of 15 runs at every thread count; concurrent probing
flipped 4 of 10 items once in 5 runs. The same effect flipped a whole 30-item confirmation family:
the generated `bugfix-repo` family measured **-10.0pp** with concurrent arms and **+10.0pp** with
sequential arms on fresh seeds, a 20pp swing in sign.

`probe-exam` and `gate` therefore accept `--deterministic`, which pins one probe at a time, records
`"deterministic": true` and refuses to combine with `--jobs` above 1. The screen keeps concurrent
gates as a cheap filter; every adoption decision uses sequential arms. Baseline caches record the
job count, so a cache recorded concurrently is not silently reused by a deterministic run.

Batch and ubatch size were re-tested with deterministic arms (ADR-115): the default,
`--batch-size 256 --ubatch-size 128` and `--batch-size 512 --ubatch-size 128` scored exactly
14/30, 5/30 and 17/30 on reasoning, context and bugfix in all 270 measurements, so the
configuration does not change quality on this model. Wall time was not conclusive under host
contention, so the default stays; the experiment is worth repeating only on an idle host.

## Instrument degeneracy and calibrated headroom

The calibrated generator used to emit 30 copies of one bugfix prompt. A repeated prompt is one
sample counted 30 times: one lucky sample became 30 passes (a 30/30 baseline) and one flip became
30 failures. `probe-exam` now refuses a selected exam of eight or more items when half or more of
its prompts repeat, and every calibrated item is a distinct prompt.

Distinct items alone were not enough: the first fixed surface put four of five families at a
ceiling or a floor (`context` 30/30, `comprehension` 30/30, `recall` 0/30, `bugfix` 0/30), because
the model echoed the note, or confabulated a fabricated key, or copied the bug back. A family at an
extreme cannot validate a candidate: it either cannot move, or its one-item flips look like huge
deltas. Task shapes were therefore chosen by measured pass rates, with the real scoring semantics
(the number check reads the last number in the reply), and the surface rebuilt as v3:

| family | task | before v3 | v3 (30 items) |
|---|---|---:|---:|
| `cal/reasoning` | multiply two numbers | 14/30 | 14/30 |
| `cal/recall` | two words, ask for the second | 0/30 | 15/30 |
| `cal/context` | two-step small arithmetic | 30/30 | 5/30 |
| `cal/comprehension` | ducks and geese in one passage | 30/30 | 9/30 |
| `cal/bugfix` | index the first array element | 0/30 | 17/30 |
| `cal/coding` | `sumEvens` scored by executing it | 30/30 | 28/30 |

Four of the five families the adoption rules use now sit between 17 and 57 percent, so a candidate
can move them in either direction. `cal/coding` is near its ceiling on this model and is not part
of the adoption surface; the generated `coding`/`public-code` families carry that work. Code checks
are functional where possible (`jsTests` runs the generated function), so any correct
implementation scores rather than only the text used when the task was written.

Reproducibility of the rebuilt surface, sequential arms, same seed: `context` scored 5/30 and 4/30
on a repeat, `recall` 15/30 and 14/30. Sequential probing is therefore reproducible to about one
item in 30 (3pp), not bit-exact, while concurrent arms moved a 10-item family by 4 items. The
adoption rule's 5pp family floor is about 1.5 items at n=30, so it already tolerates a one-item
flip; screens use the 30-item fragility stage and the 105-item gate files, where one item is
1 to 3pp. Historical wave-12 and wave-13 screen lines were recorded against the older calibrated
generator and stand as recorded; new screens use the v3 surface and the regenerated baselines.

## Generated surface headroom

The generated families are the confirmation surface for unseen items. Rebuilt in ADR-120 after the
degenerate-exam guard caught repeated prompts, they measure, with 30 distinct deterministic items
each on the incumbent: reasoning 8/30, recall 15/30, context 8/30, comprehension 4/30, coding 30/30,
code-long 28/30, bugfix 28/30, bugfix-long 16/30, bugfix-repo 11/30, public-code 28/30, code-repo
11/30. Six are in the informative band; the ceilings still detect a regression, and comprehension
sits near its floor. The earlier generated-surface numbers are void: `bugfix` and `bugfix-long` were
one prompt repeated 30 times, and the old `public-code` check accepted almost any code answer.

## Instrument controls and the fixed-v4 exam repair

Three waves of "no gain" verdicts are only meaningful if the instrument can detect a change at all,
so two controls were run on the corrected surface (ADR-121). Every exam file under `exam/v4-split`
was first audited for repeated prompts: `comprehension.json` held 130 items but only 62 distinct
prompts, `reasoning.json` two duplicates, and `coding.json` carried the wrong family label. After
the repair every file is 100% distinct (1244 items, 1244 distinct).

| control | edit | v4 before | v4 after | decision |
|---|---|---:|---:|---|
| null | one row of `blk.1.ffn_up` scaled by 1.0 | 654 | 654 | Reject (tie) |
| negative | 16 rows of `blk.1.ffn_down` zeroed | 654 | 647 | Reject (loss) |

The control rows were measured on the first repaired surface, whose baseline scored 654. The two duplicate reasoning tasks were then rewritten as genuinely distinct tasks (45% of 20 and 35% of 40 rather than an inert variant label), which changed the reasoning baseline from 47 to 45 correct and moved the whole surface to 652. The controls were not re-run on the final surface: a null edit that measures exactly zero and a degraded model that loses seven points on a 1244-item exam are properties of the instrument, not of the two rewritten items.

The null control is the important one: an unchanged model measured exactly zero change, with ten of
eleven families identical, so the instrument invents no gain. The screen rule requires a gain to
advance, so rejecting a tie is correct behaviour rather than a false positive. The negative control
lost 7 points and was rejected, so real harm is detected; the loss spread over four families
(bugfix-long −4.762pp, bugfix-repo −4.762pp, context −3.810pp, smaller drops elsewhere), which is
why the v4 total must stay in the decision alongside the per-family floor. An AA gate on the
corrected exams scores 652 before and 651 after with ten of eleven families flat, so run-to-run noise on the full surface is one item.

## Safety and interpretation

- Default command-probe and per-item grader behavior is unchanged.
- `--batch-grading` validates version, result count, order, ids and per-item totals; malformed
  batches fail closed and increment `failed_probes`.
- Rust HTTP accepts only URLs that resolve exclusively to loopback and enforces one absolute
  deadline with bounded responses.
- `--jobs > 1` is allowed only for Rust HTTP probes. Results are stored by original index, so
  completion order never changes report order.
- `median_item_ms` and legacy `items_per_sec` keep their original latency meaning. Parallel runs
  add `jobs`, probe `wall_elapsed_ms` and `wall_items_per_sec` for honest wall throughput.
- Model decoding and the candidate arm now dominate. The next likely improvement is sparse
  GGUF patching or a persistent batch grader across exam files.

## Confirmation resolution and seed repeatability (ADR-126)

The fresh confirmation runs 30 distinct items per family with one OS-drawn seed per category, reused
by both arms. Two controls bound what that evidence can resolve. The AA null control (identical
weights, same model hardlinked as the candidate) measured exactly 0.000pp in all sixteen families,
so under a matched seed the comparison is deterministic and invents nothing. Across seeds the story
is different: three independent confirmations of the same candidate measured generated comprehension
at 4/30, 5/30 and 6/30 before its arm, and the same family moved -2, +1 and 0 items. On a family
that starts near its floor, two items already read as -6.7pp, so a -5pp floor breach there cannot
distinguish a regression from a different draw of items.

`confirm.ps1` therefore stops early only when the breaching family can resolve the floor twice
over: it has headroom (at least a third of its items passing) and the breach is at least three net
item losses. At n=30 the -5pp floor is 1.5 items, so a two-item dip sits inside what a paired test
cannot distinguish; it is recorded as `floor_limited` with `items_lost` while the run measures on
(ADR-126/-129). A resolvable breach, such as 23/30 -> 6/30, still ends the run. `decide.ps1`
still rejects every floor breach, and records the `floor_limited` rows for the audit trail: a
fresh-surface loss that cannot be reproduced is not evidence of a gain either, so the answer to an
inconsistent candidate stays "no adoption" until a second seed reproduces the gain.

What replicated across the three seeds of the wave-16 candidate: generated recall +10pp,
bugfix-repo and code-repo +16.667pp, and calibrated recall +10pp with calibrated bugfix +6.667pp.
What did not: generated comprehension, context, public-code and reasoning, all within one or two
items of zero. The rejection that stands is the cross-surface one, and it is reproducible in every
seed: generated bugfix-repo gains 16.667pp while the authored v4 bugfix-repo family, which sits at
102 of 105, stays flat or falls by one item.

Generated headroom after ADR-128 changed the item set: the eleven families measure reasoning 7,
recall 15, context 10, comprehension 4, coding 30, code-long 22, bugfix 30, bugfix-long 19,
bugfix-repo 10, public-code 28, code-repo 19 of 30 at the tuning seeds. `comprehension` is still
below the resolution of a family floor, so a single confirmation cannot reject on it; it can only
contribute to a pooled verdict, and the same holds for `context` and `recall` near their bands.

The wave-18 re-confirmation of `l1-down-zero-rows72-95` shows what the resolution rule buys. The
first two seeds stopped on a two-item recall dip and a one-item comprehension dip; the third ran to
`code-long` and found 23/30 -> 6/30, the decisive evidence that the edit costs three-argument code
generation while gaining public-code and recall on the authored exams. Small-dip stops are cheap
but they end the run before a binding family is reached, which is exactly what a resolution-aware
stop prevents.
