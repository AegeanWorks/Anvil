# Decisions

Why this project is built the way it is, oldest first. One entry per decision that changes a
contract, a dependency, a data format or the architecture; IDs are consecutive and never reused.

<!-- Entry format:
### ADR-NNN: <decision in one line>
- **Date**: YYYY-MM-DD
- **Status**: Accepted
- **Context**: <what forced the decision>
- **Decision**: <what was decided>
- **Consequences**: <what follows, including what it costs>
-->

### ADR-001: Rust core with no external crates, carrying crucible's edit and verdict rules
- **Date**: 2026-11-22
- **Status**: Accepted
- **Context**: Crucible was archived after a completed host-reviewed Reforge run. Its useful output was a set of rules (explicit edit axes, ≤16-cell cap, fail-closed identity, multiplicative speed metric, matched-random win rule), not its Python/torch loop, which made each edit→test cycle slow. The new project must iterate fast enough to try many manual edits.
- **Decision**: Build anvil as a dependency-free Rust crate. The first increment pins `Edit`/`EditSpec`/`Axis`/`Value`/`Tensor`, `Metrics::quality_per_sec = pass_rate × median_tok_s`, and `judge()` with crucible's ≥10pp / >5pp / ≤2pp sanity / no-speed-regression rule in `src/lib.rs`, with four failing-first tests in `tests/core.rs`. On this Windows host the toolchain is `cargo +stable-x86_64-pc-windows-gnu` because the MSVC linker is absent.
- **Consequences**: `cargo test` runs in 0.2s, so the inner loop is cheap. No crates means no supply-chain or lock drift, but GGUF IO and JSON specs still need to be written (or added deliberately in a later ADR). `wsp_edit`'s historical column default is not copied blindly: anvil makes the axis explicit and tests that row and column edits differ.

