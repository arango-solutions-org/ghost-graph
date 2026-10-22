# AGENTS.md — arango-topology

Canonical instructions for AI coding agents. `CLAUDE.md` is a symlink to this file.

## Identity
- PROJECT_ID: arango-topology
- PROJECT_TYPE: library (Rust, with PyO3 bindings published as a wheel)
- DESIGN: contextual-data-fabric `docs/architecture/module-05-federated-query-engine/adr/ADR-0011-topology-tier-in-memory-csr.md`; requirements in CDF's M13 spec (`M13 FR-n`)

## Rules that are easy to break
- **No property values, ever.** The tier holds keys, edges and class membership.
- **Refuse, never truncate.** Over a limit is `TopologyError::LimitExceeded`.
- **`CsrLayout::Sorted`, never `Deduplicated`.** That layout also removes
  `(u, u)`, which between two key spaces joins two different entities. Dedupe
  pairs before building.
- **`graph_builder` is pinned exactly** (`=0.4.2`) and not forked. Changes we
  need go upstream to neo4j-labs/graph first (ADR-0011 D3).
- **Walk semantics match SPARQL**: `expand` is bag (a row per path),
  `reachable` is set (a pair once). The fabric's equivalence goldens depend on it.

## Verify before done
`cargo test`, `cargo clippy --all-targets --features python`, `cargo fmt --check`,
then `maturin develop` into this repo's `.venv` (set `VIRTUAL_ENV`) and `pytest tests`.
