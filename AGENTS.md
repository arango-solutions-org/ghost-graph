# AGENTS.md — ghost-graph

Canonical instructions for AI coding agents. `CLAUDE.md` is a symlink to this file.

## Identity
- PROJECT_ID: ghost-graph
- PROJECT_TYPE: library (Rust, with PyO3 bindings published as a wheel)
- DESIGN: `docs/design.md`

## Rules that are easy to break
- **No property values, ever.** A topology holds keys, edges and class membership.
- **Refuse, never truncate.** Over `limit` is `TopologyError::LimitExceeded`;
  over `max_visits` is `TopologyError::VisitsExceeded`.
- **`CsrLayout::Sorted`, never `Deduplicated`.** That layout also removes
  `(u, u)`, which between two key spaces joins two different entities. Dedupe
  pairs before building.
- **`graph_builder` and `graph` are pinned exactly** (`=0.4.2`, `=0.3.2`) and
  not forked. Where ghost-graph needs something different, it goes in
  ghost-graph's own code.
- **Analytics run within one key space.** A relationship between two key spaces
  is refused, for the same reason `(u, u)` matters: one id is two entities.
- **Walk semantics match SPARQL**: `expand` is bag (a row per path),
  `reachable` is set (a pair once). Callers compare these answers with a SPARQL
  engine's.
- **The repository is public.** Code, commits, issues and PRs describe the
  mechanism only: no customer names, credentials or links to private documents.

## Verify before done
`cargo test`, `cargo clippy --all-targets --features python -- -D warnings`,
`cargo fmt --check`, then `maturin develop` into this repo's `.venv` (set `VIRTUAL_ENV`) and `pytest tests`.
After changing `Cargo.lock`, `python3 scripts/third_party_licenses.py`.
