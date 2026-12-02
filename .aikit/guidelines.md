# Project Guidelines

Project-only rules; they add to AIKit's principles and rank below them (PRINCIPLE-000 R6,
PRINCIPLE-001 R4). Add via `aikit guideline`; IDs are never reused.

## Rules
- **G-001** (user): Every edit/probe/judge cycle appends a measurement line to runs/measurements.jsonl (spec digest, manifest hash, metrics, verdict, host); claims cite them.
- **G-002** (user): No analyst proposal written or applied without ANVIL_APPROVER=human (dry prints always allowed); applications are followed by a judged log.
- **G-003** (user): Quality decides first: a regression rejects, a gain adopts even if slower; speed decides only at equal quality; comparisons log before/after median_ms, tok/s, speed_ratio.
- **G-004** (user): Confirm on freshly generated items with an analyst-unchosen seed (prefer --random-seed); fixed exams are tuning only; seeds alone do not stop overfitting — confirm across independent surfaces; claims stay within measured families (ADR-053).
- **G-005** (user): Every GGUF lives in the model store (ANVIL_MODELS_DIR, default E:\CodingWorkspace\AI-Models\Anvil-Models); write only via Get-ModelPath (scripts/lib.ps1), never under runs/.
- **G-006** (user): A candidate is one delta from the current incumbent; never re-apply an edit the incumbent carries — scale multiplies in place (ADR-151).
- **G-007** (user): Tooling is Rust (cargo +stable-x86_64-pc-windows-gnu); no new Python scripts; work/science logs come from src/bin/ Rust binaries (JSON stdin → JSONL + Markdown index).
- **G-008** (user): Every probe/gate entry records tok/s with engine and method; cross-engine/adapter throughput is flagged not comparable; the claim index shows tok/s beside each claim.
- **G-009** (user): Edge chaining is cumulative: an edge passes G-003 on a fresh surface (G-004); each candidate is one delta from the edge, naming parent model + experiment; unrelated screens queue behind the chain until adopted, rejected on two independent surfaces, or retired; a noisy probe never abandons an edge.
- **G-010** (user): Edge decisions need all v4-split families benchmarked (classify refuses missing ones). A significant category regression (delta_pp<0, p<0.05) disqualifies even under a pooled gain; a significant gain is an edge even if tok/s or size worsens; a tok/s loss with no quality gain is NO_EDGE_SPEED_LOSS; pooled rule: ADR-171.
- **G-011** (user): Evidence gates keep jobs=1, validated baseline reuse, persistent grading via scripts/gate-fast.ps1; no speed change may alter outcomes or p-values.
- **G-012** (user): In a wave: smallest filtered test, then a quick microbenchmark, before the full A/B; full suite and benchmark only for quick-pass candidates; a full-suite pass is still required to keep a change.
- **G-013** (self): Never reuse a lib.ps1-defined variable name in scripts that dot-source it (case-insensitive) — it breaks later iterations (ADR-175).
- **G-014** (self): Null/unchanged results are evidence only after proving the build differs from its parent (SHA256); sweeps refuse no-ops (ADR-177).
- **G-015** (self): A K-sweep survivor adopts only with pooled p<0.05/K or replication on non-selection data (ADR-176).
- **G-016** (self): Family claims use Holm-adjusted p-values; raw p<0.05 across eleven families is insufficient (ADR-180).
- **G-017** (self): Select on exam/v4-a, confirm direction on disjoint v4-b before adoption; full-set-only evidence is biased (ADR-181).
- **G-018** (self): Sweeps keep a per-candidate ceiling; a Timeout row is not quality evidence; the wave continues past it (ADR-183).
- **G-019** (self): Confirm a v4-split selection on a fresh generated exam (e.g. gen-exam v5-fresh) before edge_chain set; selection subsets are not replication (ADR-184).
- **G-020** (self): Select on v5-fresh, confirm on v5-cal; v4-split is a smoke check, never selection evidence (ADR-186).
- **G-021** (self): Use col-gguf (alias input) for true GGUF input coordinates; plain col is exact only on square matrices (ADR-188).
