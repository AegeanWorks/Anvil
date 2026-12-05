# Anvil

<!-- aegean:media:start -->
<p align="center"><img src="assets/social-preview.svg" alt="Anvil social preview" width="100%"></p>
<p align="center"><a href="LICENSE"><img src="https://img.shields.io/badge/license-AL--1.1-2f9e44" alt="License"></a> <a href="https://github.com/AegeanWorks/AIKit"><img src="https://img.shields.io/badge/AIKit-integrated-6f42c1" alt="AIKit Integrated"></a></p>
<!-- aegean:media:end -->

Fast AI-guided manual weight editing in Rust: propose exact tensor edits, apply them directly, and test the result as fast as possible.

> **Archived**: Abandoned: the single-neuron steering edit space is exhausted (ADR-197..201); the remaining paths (causal attribution, learned multi-weight methods) are a different project (archived 2026-12-05). This project is read-only; its GitHub repository is archived.

## ⚡ 30-Second Cold-Start Quick Reference

- **Runtime Prerequisites**: Rust >= 1.70; on this Windows host use the GNU toolchain (`cargo +stable-x86_64-pc-windows-gnu`) because the MSVC linker is absent. The core has no external crates.
- **Canonical Regression Shield Gate**:
  ```bash
  cargo +stable-x86_64-pc-windows-gnu test
  ```
- **Design**: [docs/DESIGN.md](docs/DESIGN.md) records the rules carried over from the archived crucible project.
- **Try the shell** (core never reads a file; the shell does):
  ```bash
  cargo +stable-x86_64-pc-windows-gnu run -- plan --spec examples/spec.json
  cargo +stable-x86_64-pc-windows-gnu run -- judge --base examples/metrics_base.json --candidate examples/metrics_win.json --control examples/metrics_control.json
  cargo +stable-x86_64-pc-windows-gnu run -- full --spec examples/spec-small.json --gguf model.gguf --tensor <name> --out edited.gguf --probe '<your test command>' --base examples/metrics_base.json --candidate examples/metrics_win.json
  cargo +stable-x86_64-pc-windows-gnu run -- harness freeze --items examples/items.json --pin demo --out runs/manifest.json
  cargo +stable-x86_64-pc-windows-gnu run -- harness regrade --items examples/items.json --manifest runs/manifest.json --gens examples/gens.json --speed 10
  ```
- **Measurement log (G-001)**: every judged cycle appends to `runs/measurements.jsonl`; article claims cite those lines.
- **Matrix channel**: an edit's `matrix` must match the tensor, and the tensor name decides the channel: `*.ffn_down.weight` wants `down_proj`, `*.ffn_up.weight` wants `up_proj`, `*.ffn_gate.weight` wants `gate_proj` and `*.attn_output.weight` wants `o_proj`; an unrecognized name keeps the historical `down_proj` channel so older specs and synthetic fixtures still work. A spec whose matrix does not match the tensor is refused with an error that names the tensor's matrix (ADR-110).
- **Analyst gate (G-002)**: `anvil propose --signals examples/signals.json` always dry-prints; writing or applying needs `ANVIL_APPROVER=human` (e.g. `apply-proposal --signals examples/signals-small.json --gguf model.gguf --tensor <name> --out edited.gguf`).
- **Bounded probes**: `full` accepts `--timeout-ms <n>` (default 30000); the shell kills a late probe. A probe that prints `{"passed":N,"total":N,"median_tok_s":F}` feeds `full` and `harness score-probe --probe-out <file>` directly. The localhost adapter accepts `ANVIL_HTTP_TIMEOUT_S` (default 120); keep it below the shell timeout so a late HTTP request fails cleanly inside the probe budget.
- **Batch grading**: `probe-exam` and `gate` accept `--batch-grading` with `--grader`. The grader receives one versioned JSON batch on stdin per exam file/arm and must return ordered `{id,passed,total}` results. Default per-item grading is unchanged; malformed or incomplete batches fail closed.
- **Persistent grading**: `--persistent-grading --grader "node probes/grade_checks.mjs"` sends one version-1 JSON batch per line to a reusable child for each gate arm. It implies batch grading; malformed or timed-out responses fail closed, and cache identity records the mode. On Windows, an owned process job speeds up child-tree cleanup, with a `taskkill` fallback.
- **Overlapped grader startup**: add `--overlap-grading` with `--persistent-grading` to start a needed external grader while probes run. Use it when the grader and probe can safely run concurrently; without it the grader starts after probing. Baseline caches record the mode.
- **Rust-first grading**: add `--rust-grading` to evaluate exact/contains/number/choice/oneOf checks in Rust and invoke the Node grader only for regex/JavaScript items. Supported-only exams skip Node entirely; real-exam benchmark: **1.31× faster** with identical outcomes.
- **Calibrated exams**: `probe-exam --generate --calibrated` builds fixed, distinct items whose difficulty was measured against the then-incumbent when the exam was built (reasoning 14/30, recall 15/30, context 5/30, comprehension 9/30, bugfix 17/30, coding 28/30; the frozen provenance is [docs/EXAM_DESIGN.md](docs/EXAM_DESIGN.md), and current pass rates are the `runs/wave11/tuning/inc-cal-*.json` baselines, re-recorded on every adoption), so a family can move in either direction. A selected exam of eight or more items whose prompts mostly repeat is refused by both probe-exam and gate, and code checks are functional where possible (`jsTests` executes the generated function). Deterministic arms reproduce to about one item in 30; concurrent arms can flip several.
- **Rust HTTP probe**: `probe-exam --probe-http <loopback-url>` and `gate --before-http/--after-http` use a std-only Rust client instead of spawning Python. The URL must resolve only to loopback; `--model`, `--max-tokens` and `--max-response-bytes` configure the request.
- **Parallel HTTP probing**: `--jobs N` is supported for Rust HTTP probes only. Use `--jobs auto` to read llama.cpp’s configured slot count from `/props` (capped at 64 workers and the item count); differing gate arms use the smaller count. Reports add `jobs`, `wall_elapsed_ms` and `wall_items_per_sec` while preserving item order and the legacy latency metric.
- **Measured loop speed**: the combined Rust HTTP + batch grading + four-job path is **9.04× faster** than the original serial Python/Node loop on identical real exam items. With baseline reuse, fingerprint sidecar and Rust grading, the 10-item repeat gate is **2311.80 ms → 486.76 ms (4.75×)**. See [docs/PERFORMANCE.md](docs/PERFORMANCE.md).
- **Baseline reuse**: `gate --save-baseline <f> --baseline-model <gguf>` records a validated before arm; `--reuse-before <f>` skips all incumbent probes when model fingerprint, exam identity, endpoint, grader, timeout and jobs match. A metadata-validated fingerprint sidecar makes repeat gates **1.96× faster** with identical verdicts.
- **Weight formats**: `edit` accepts F32 (0), F16 (1), BF16 (32) and quantized Q4_0 (2), Q5_0 (4), Q5_1 (5), Q8_0 (6) 2-D tensors; the core is byte-in/byte-out and preserves the header.
- **Backend selection**: `ANVIL_BACKEND=auto|cpu|vulkan` (default auto) starts the Vulkan llama.cpp build when it exists, otherwise CPU. On this host Vulkan measured **250-268 -> 554-607 tok/s** with the full 1,244-item gate tied at 663 vs 663 (no significant family change), so it is the default. CPU and Vulkan use different default ports (8270/8271 vs 8290/8291), so a baseline cache never crosses backends. `anvil-backend --cpu <url> --gpu <url>` measures any two live endpoints and prints the winner.
- **Model store**: every GGUF the pipeline reads or writes — the incumbent, each wave's `keep-*.gguf`, and the screen's scratch chains — lives outside the repository in `E:\CodingWorkspace\AI-Models\Anvil-Models`, mirroring the old `runs/<wave>/` layout. `scripts/lib.ps1` resolves it through one `ANVIL_MODELS_DIR` variable, so relocating the store is an environment change rather than a code change; `ANVIL_INCUMBENT` still overrides one specific incumbent. The live incumbent is `adopt-current.gguf`, replaced by a plain copy whenever a candidate is adopted, with a versioned sibling (`adopt-r144-l1down50-r72-87.gguf`) kept as provenance; adoption also re-records the tuning baselines and the v4 baseline cache (ADR-149). Reports and `runs/measurements.jsonl` stay under the git-ignored `runs/` (ADR-119/-138).
- **Evidence loop**: `feedback --signals <f> --log runs/measurements.jsonl [--wall runs/wall.json]` reweights signals from verdicts (and the wall: Unconfirmed ×0.5, Confirm ×1.1); `retire --log runs/measurements.jsonl --threshold 3` lists families with repeated rejects and no adopts; `feedback --signals <f> --bench runs/bench-delta.json` reweights the next proposal directly from a bench verdict (Adopt ×1.1, Tradeoff ×0.9, Reject ×0.5); `article --log runs/measurements.jsonl --out runs/claims.md` produces a citable claim table; `article --log ... --claims runs/claims.md --adr .aikit/decisions.md` rejects any digest or ADR that does not resolve.
- **Precision**: quantized edits print `precision loss: dtype N max_abs_error F` and the judged measurement log carries `precision_max_abs_error` for article-writer to cite.
- **Real exam probe**: `probe-exam --exam exam/frozen-full-v1.json --probe '<cmd>' --out runs/real-probe.json` runs every item through a bounded child process (`ANVIL_PROMPT` carries the prompt) and writes `checks_passed`/`checks_total`, `median_tok_s`, **shell-measured** `median_item_ms`/`items_per_sec`, and per-category counts. A real probe command must print `{"text":"...","tok_s":N}` (plain text is accepted with unknown speed); the shell-measured speed is independent of what the probe claims. Add `--grader "node probes/grade_checks.mjs"` to score `jsTests`/`regex`/`oneOf`/`jsSyntax` checks too — this makes all 286 frozen-exam checks gradable at the shell edge.
- **Fresh confirmation items**: `probe-exam --generate --category <c> --random-seed` draws the seed from OS entropy at run time and records it in the report — the seed is not chosen by the analyst (ADR-053). Every generated family now draws its task from a seeded stream and rejects a prompt the family already used (words, names, operands, graded arrays, buggy index), so a new seed asks genuinely new questions rather than replaying or reordering an index-derived template set, and each family can serve a 120-item confirmation (ADR-128/-132/-137); `tests/suite/instrument.rs` pins 60 and 120 distinct prompts per family and at most 20 percent cross-seed overlap. Still keep claims narrow and confirm across independent surfaces, since the task shapes themselves are fixed. `--calibrated` switches to short-answer items graded with `number`/`contains` (ADR-032).
- **Significance gate**: `stats compare --before runs/before.json --after runs/after.json` pairs the `outcomes` array of two `probe-exam` reports by item id and emits per-category 95% Wilson intervals, exact McNemar p, Holm-adjusted p, and a `pass_gate`. Use `stats sweep` for one combined verdict across all categories (`Adopt` / `Tradeoff` / `Reject`) with underpowered categories reported as skipped and `complete:false`. Add `--require-complete` to make a partial sweep exit non-zero, so it cannot be used as an adoption gate (ADR-039/041). `--speed-ratio <f>` applies G-003 in one output: quality decides first, speed only breaks an equal-quality tie, and a tiebreak needs at least a 5% speedup so measurement noise cannot trigger adoption (ADR-043/051). Categories with fewer than 30 paired items, mismatched ids or duplicate ids are refused — no verdict from an underpowered smoke run.
- **Single-command gate**: `gate --exams exam/v4-split --before <probe> --after <probe> --grader "node probes/grade_checks.mjs"` runs both arms, refuses failed probes, and emits the pooled verdict plus a `categories` array with `n`, before/after pass counts and `delta_pp` for every observed family. Underpowered rows are explanatory only: they remain visible but never influence the significance verdict.
- **Probe/grading overlap**: with no early-stop floor, exam N+1 probes while exam N is graded; serial requests, per-exam batches, cache identity and `--stop-on-floor` are unchanged. Measured 18,878 -> 18,269 ms with the real grader and 42,022 -> 33,210 ms with a CPU-bound grader, identical outcomes (ADR-168).
- **Gate early stop (screening)**: add `--stop-on-floor <pp>` (a negative percentage such as `-5`) to skip the remaining exam files once one observed family falls at or below the floor (the floor is evaluated per family inside each file). The after arm stops after that file; the report says `"verdict":"Incomplete"`, `"stopped_early":true`, `stop_category`/`stop_delta_pp`/`skipped_exams`, and `pooled_p` is `null`. The before arm and the files before the stop are probed exactly as in a complete gate, and a complete gate rejects exactly when an observed family is at or below the floor, so a stop reaches the same screen decision on the same items while skipping the tail (ADR-107). Real wave-12 replay: a gate that would probe 1239 items stopped after 210 and kept its Reject verdict. A non-negative or malformed floor is refused.
- **Before/after benchmark (G-003)**: `bench run --exam exam/frozen-v1.json --probe '<cmd>' --tag before|after --repeats 3` then `bench compare --before ... --after ...`. Quality decides first; speed is logged (before/after `median_ms`, `tok/s`, `speed_ratio`) and only decides when quality is equal. `exam/frozen-full-v1.json` is the 282-item frozen exam (coding, comprehension, recall, reasoning; hash `6304c69e67aa2727`) derived from ModelDuck's suites.
- **Confirmation + delivery**: `wall --log runs/measurements.jsonl --min-families 2` requires clean independent families; `delivery-check --log <f> --adr <f> --min-families 2` runs the evidence gate and wall. It is registered as an `aikit check` gate.
- **Gate-first candidate testing**: `scripts/gate-sweep.ps1` builds each spec from the declared edge and runs the full gate with a cached baseline and early stop, keeping survivors and deleting rejects; a rejected candidate costs one file (~20-30 s). Subset screens are diagnostics only (ADR-174).
- **Canonical gate benchmark**: `scripts/gate-benchmark.ps1` reuses a cached baseline, warms up, pins affinity and runs ABBA blocks, recording wall/probe/grade and verdict. Use it for headline gate-speed claims instead of microbenchmarks.
- **Current state**: [docs/STATE.md](docs/STATE.md) snapshots the live incumbent, declared edge, open candidates and the latest verified infrastructure.
- **Shotgun screening**: `shotgun plan` writes 16-row band specs and `shotgun rank` sorts small `probe-exam` reports from the declared edge. A screen is a filter, never adoption evidence; the winner is rebuilt with `edge_chain child` and takes the full serial gate. See [docs/SCREENING.md](docs/SCREENING.md) and ADR-169.
- **Measurement pipeline (`scripts/`)**: `screen.ps1` stages candidate screens (Q0 all-fail, Q1 quick fragility, Q2 a 30-item generated code-long collapse probe at a -20pp threshold that rejects only at six net losses (p=0.031; a smaller dip is recorded as floor_limited and the full gate decides; ADR-146), S1, then the cached-baseline v4 gate; Q2 exists because the authored code-long family is blind to a three-argument code-generation collapse, and it caught the full-zero positive control at -60pp in under 30 seconds; ADR-130). S1 rejects only on a paired McNemar p<0.05 with headroom: at n=30 a four-item dip is p=0.125, so it is recorded as `floor_limited` with `items_lost`/`items_gained` and the full gate (105-139 items per family) decides instead (ADR-144). `confirm.ps1` records fresh-seed confirmation with deterministic arms and stops a candidate as soon as one family reaches the -5pp floor that `decide.ps1` rejects on, but only when that family can resolve the floor (at least a third of its items passing and at least three net item losses; a smaller dip is recorded as `floor_limited` and the run continues, because one or two items cannot resolve the floor; a more aggressive `-StopOnFloor` is refused; `-NoEarlyStop` measures everything; ADR-122/-126/-129). A run deletes derived sweeps first and refuses to start over leftover arms without `-Resume` or `-Fresh`; `-Resume` reuses a pair only when it matches this run's seed, item count, generator and determinism mode, and reports `resumed_categories` (ADR-142). `decide.ps1` applies the adoption rules and refuses non-deterministic evidence (`-ScreenWave` points a re-confirmation at the wave that screened the candidate), annotating any floor reason with the candidate's latest high-n resolution; `rebuild.ps1` recreates a candidate model bit-for-bit from its spec chain, and `promote.ps1` performs an adoption as one audited sequence: a versioned copy, the live `adopt-current.gguf` alias, an `adopt-current.json` identity si... (line truncated to 2000 chars)
- **Log-scan speed**: `article`, `wall`, `delivery-check`, `feedback` and `retire` read measurement-log lines through a strict borrowed flat-object scanner and fall back to the full JSON parser for anything non-trivial. On a 5,000-line log: `article_claims` **1.70-1.95x**, `confirm_wall` **2.30-2.88x**, `feedback_factor` **2.67-2.90x**, `retire_unconfirmed` **2.49-2.61x**, and `verify_claims` **1.83x** on 2,000 lines, all with byte-identical output and errors; baseline-cache validation is **2.19x** faster without its per-item tuple vector, the JSON string writer is **1.44x** faster on the exam plus **1.26x** on escaped strings and grader batches, HTTP response bodies are borrowed instead of copied, and completion responses are extracted without a full Json tree (**1.39-1.82x** on a 3.7 KB body) (SCI-039 to SCI-050).
- **Article-writer boundary**: anvil only produces logs/data (`runs/measurements.jsonl`, `runs/claims.md`, wall verdict). The article itself is written by the article-writer project.

### 🛠️ AIKit Commands (run from the AIKit folder)
| Role | Command |
|---|---|
| Status, task and gates | `aikit status anvil` |
| Phase 4: every gate | `aikit check anvil` |
| Repair memory and map, then check | `aikit fix anvil` |
| Resume an interrupted task | `aikit resume anvil` |

## 📦 What's Inside

```text
anvil/
├── .gitattributes            <- LF line endings on every platform
├── .gitignore                <- transient AIKit state excluded
├── LICENSE                   <- Aegean License 1.1 (AL-1.1): free personal use
├── COMMERCIAL.md             <- Commercial licensing terms
├── LICENSES/                 <- REUSE license texts
├── REUSE.toml                <- Machine-readable SPDX metadata
├── README.md
├── MODEL_CARD.md            <- publishable card for the adopted weights
├── Cargo.toml                <- dependency-free Rust crate
├── Cargo.lock                <- pinned dependency graph (currently empty)
├── src/                      <- lib.rs (edits, tensors, metrics, verdict) + main.rs + bin/ (Rust log, chain, backend and shotgun tools)
├── tests/                    <- failing-first core tests
├── examples/                 <- spec and metrics JSON used by the CLI examples
├── assets/                   <- project media generated by `aikit fix` (logo, social preview)
├── exam/                     <- frozen coding/comprehension/recall exam + provenance
├── docs/                     <- DESIGN.md: crucible ideas carried forward
├── probes/                   <- localhost llama.cpp adapter + startup and baseline docs
├── scripts/                  <- measurement pipeline
│   ├── lib.ps1              <- model store, server lifecycle, measurement log
│   ├── screen.ps1           <- staged candidate screen (Q0/Q1/Q2/S1/F)
│   ├── confirm.ps1          <- fresh-seed confirmation with deterministic arms
│   ├── decide.ps1           <- adoption rules over the sweeps
│   ├── resolve.ps1          <- high-n adjudication of one family
│   ├── rebuild.ps1          <- recreate a kept model from its spec chain
│   ├── baselines.ps1        <- re-record the tuning baselines
│   ├── baseline-v4.ps1      <- re-record the v4 baseline cache
│   ├── promote.ps1          <- adoption: versioned copy, live alias, both baselines
│   ├── compare-incumbents.ps1 <- authored-surface check of a new incumbent against the old
│   ├── verify-adopted.py     <- byte-level proof that only the declared rows changed
│   ├── check-parallel-jobs.ps1 <- proves why evidence stays serial (jobs=4 flips items)
│   ├── attribute-family.ps1 <- attribute a family regression to one step of the adoption chain
│   ├── gate-fast.ps1        <- fast cached-baseline gate path (jobs=1, persistent grading)
│   ├── gate-sweep.ps1       <- gate-first candidate testing (ADR-174)
│   ├── gate-benchmark.ps1   <- canonical end-to-end gate benchmark (ABBA, ADR-174)
│   ├── composite-builder.ps1 <- stack N single-tensor edits into one GGUF, chained (ADR-194)
│   ├── shotgun.ps1          <- shotgun screening runner (ADR-169)
│   └── tests/               <- script-rule fixtures and the combined test runner
└── .aikit/                   <- this project's memory: record, ledger, decisions
```

## Adopted model: what the search actually produced

The live incumbent is `adopt-current.gguf` in the model store: SmolLM2-135M-Instruct-Q8_0 with three
edits, each adopted on fresh-seed evidence against the model it replaced (ADR-033, -048, -149).
[MODEL_CARD.md](MODEL_CARD.md) is the publishable artifact: base repository, Apache-2.0 attribution,
the exact edits, a byte-level provenance check (`scripts/verify-adopted.py`), and both comparison tables.

| edit | tensor | measured gain when adopted |
|---|---|---|
| zero rows 72-95 | `blk.0.ffn_down.weight` | comprehension +38.5pp (ADR-033) |
| zero rows 144-159 | `blk.0.ffn_down.weight` | small, replicated on a fresh seed (ADR-048) |
| scale 0.5 rows 72-87 | `blk.1.ffn_down.weight` | generated code-long +24.167pp at n=240, Holm p=0.000002 (ADR-149) |

Measured against the unedited Q8_0 base on all 1244 authored v4 items, both arms fresh and
deterministic (ADR-156):

| | base | adopted |
|---|---|---|
| comprehension | 36/135 | **77/135** (+30.4pp) |
| bugfix-repo | 85/105 | **102/105** (+16.2pp) |
| public-code | 32/105 | 36/105 (+3.8) |
| context | 54/105 | 55/105 (+1.0) |
| coding | 54/105 | 54/105 |
| bugfix | 80/105 | 77/105 (-2.9) |
| reasoning | 45/139 | 41/139 (-2.9) |
| recall | 102/130 | 98/130 (-3.1) |
| code-long | 31/105 | 26/105 (-4.8) |
| code-repo | 70/105 | 60/105 (-9.5) |
| bugfix-long | 48/105 | 37/105 (-10.5) |
| **total** | **637** | **663** (+26, Tradeoff, pooled p=0.0946) |

That is the honest summary of the search: a real comprehension and repository-bugfix gain bought at a
real long-form-bugfix and repo-code cost, not a uniform improvement. Every other tensor, band, dose
(0.25-2.0), layer, stack and intervention shape screened around these three edits failed (ADR-143 to
-155), so the records above are the whole of what this mechanism yields.

## 🔬 Real model probe
[probes/README.md](probes/README.md) has the full setup: start the local llama.cpp server, capture a 30-item arm with `probe-exam --generate --probe "python probes/llama_cpp_probe.py"`, and confirm changes with `stats compare`. Baselines for all 11 categories are recorded there. The probe is localhost-only; no API keys or network calls.

## 🧪 Tests
Full inventory and architecture invariants: [docs/TESTS.md](docs/TESTS.md). Run `cargo +stable-x86_64-pc-windows-gnu test` (96 unit + 207 integration; the two timing-sensitive grader-order tests are `#[ignore]` under load and run with `--ignored`) or `powershell -File scripts/tests/run.ps1`, which runs cargo and the adoption-rule fixtures together as the project gate does (ADR-148).

## 📜 License

Free for personal use under the Aegean License 1.1 (AL-1.1); see [LICENSE](LICENSE). Any commercial use needs the Aegean Commercial License 1.0 (ACL-1.0); see [COMMERCIAL.md](COMMERCIAL.md).


## Work logs and scientific record (read first when resuming)

Every completed, rejected or blocked wave is written to an append-only log, so a later session
can resume from evidence rather than from conversation memory:

- `runs/WORK_LOG.md` — generated from `runs/work_log.jsonl` by the Rust binary `record_work`.
- `runs/science/EXPERIMENTS.md` — generated from `runs/science/experiments.jsonl` by
  Rust binary `record_experiment`. Each experiment records hypothesis, prediction, design,
  protocol with git/tool/model SHA-256 provenance, raw measurements, statistical analysis,
  conclusion and limitations. This is the source for scientific claims; cite experiment ids
  and their raw artifacts, not chat summaries. `runs/science/CLAIM_INDEX.md` (generated by
  Rust binary `render_claims`) maps every candidate claim to an experiment id, evidence
  strength, statistic and caveats; blocked or reverted records are marked NOT CITABLE.
- `runs/SPEED_WAVES_REPORT.md` and `runs/modelwaves/` hold the before/after benchmarks and
  the real-model probe/gate reports. Rejected experiments are kept with their measured reason.

Record a new wave with:

```bash
Get-Content runs\modelwaves\work_seed.json -Raw | cargo +stable-x86_64-pc-windows-gnu run --release --bin record_work
Get-Content runs\science\experiment_seed.json -Raw | cargo +stable-x86_64-pc-windows-gnu run --release --bin record_experiment
cargo +stable-x86_64-pc-windows-gnu run --release --bin render_claims
```

Enforcement is in code, not only in G-009: `edge_chain status` shows the declared edge, `edge_chain set --model <gguf> --experiment <id>` declares it, and `edge_chain child --parent <gguf> --spec <file> --tensor <name> --out <gguf> --wave <id> --title <text>` refuses a child from any other parent and emits a parent-tagged work-log record. `anvil edit`, `anvil full` and `anvil apply-proposal` also refuse to edit a store model that is not the declared edge; the loggers reject a model_candidate entry without parent pointers.

Both scripts are idempotent by wave/experiment id and regenerate the Markdown index, so the
summary cannot drift from the structured records.

Cumulative edge chaining (G-009, ADR-160) is the default working method: once a candidate shows
an edge on a powered fresh-surface gate, every later candidate is a single delta from that exact
parent and names its parent model and parent experiment in both logs. Unrelated screens are queued
behind the chain; one noisy probe does not abandon an edge. The claim index renders the parent
chain and token speed beside each experiment so this order is checkable.

Full evidence gates use scripts/gate-fast.ps1: save the baseline once, then reuse it for later candidates; jobs stays 1 and per-family p-values are preserved.

Edge decisions use the full 11-family v4-split benchmark with per-family p-values: a significant quality gain is an edge and may trade away token speed or size; a significant token-speed gain is next; size reduction is last; a size increase never disqualifies; a speed loss with no quality gain stops that edit. classify refuses incomplete evidence. Aegean TGE probe adapter lives in
`probes/tge_probe.ps1`; its Anvil-path validation is currently recorded as BLOCKED in
`SCI-006` and its numbers must not be cited as model evidence.
