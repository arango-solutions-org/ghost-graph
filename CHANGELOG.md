# Changelog

Notable changes to ghost-graph. The project is before 1.0, so a minor version
may change the API.

## Unreleased

## 0.1.5 — 2027-01-01

- Added `shortest_path`, the shortest path between two members. It searches from
  both ends at once, so it usually reads far less than `shortest_paths`, and
  returns the same path. `max_visits` bounds what it reads.

## 0.1.4 — 2026-12-28

- A key space holds at most 2³² − 1 keys, one fewer than before. An edge to the
  2³²-th key could not be built correctly.
- `TopologyError` and `TopologyLimitExceeded` can be pickled, so a process pool
  can send one back. Tracebacks name them `ghost_graph.TopologyError`, not
  `_core.TopologyError`.
- `build`, `page_rank` and `connected_components` no longer hang in a process
  forked after its parent had used one of them.

## 0.1.3 — 2026-12-27

- Fixed a crash on a very deep subclass hierarchy, and a build that could take
  exponentially long where classes have several superclasses.
- A refused subclass cycle always names the same class, one on the cycle.
- A relationship, or an analytic's graph, of more than 2³² − 1 edges is refused
  rather than built wrongly.
- A class refused for an empty key no longer leaves its other keys in the key
  space.

## 0.1.2 — 2026-12-26

No change to behaviour or the API.

- Corrected the Rust version a source build needs: 1.90, which the locked
  `roaring` requires, not 1.86.

## 0.1.1 — 2026-12-26

No change to behaviour or the API.

- The README's examples run as written, and a test checks them.
- Added a design document, `docs/design.md`.
- The wheels and source distribution include the notices of the Rust crates
  compiled into them (`THIRD-PARTY-LICENSES.txt`).

## 0.1.0 — 2026-12-01

First release.

- `TopologyBuilder`: classes, subclass links and relationships, with
  relationships added at once or in batches.
- Walks: `expand` and `expand_columns` (fixed hops, one row per path) and
  `reachable` (`+` and `*`, each pair once), bounded by `limit` and `max_visits`.
- Analytics over one class: `page_rank`, `connected_components` and
  `shortest_paths`.
- Wheels for Linux (x86_64, aarch64) and macOS (x86_64, arm64), Python 3.11 and
  later.
