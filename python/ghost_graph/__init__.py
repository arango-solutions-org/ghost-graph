"""Keys and edges of an ontology's relationships, walked in memory.

It holds no property values: a walk returns canonical keys, and the caller fetches the
values its answer shows from the sources that own them.

Build classes first, then subclass links, then relationships::

    b = TopologyBuilder(manifest_hash, as_of)
    b.add_class(ACCOUNT, "account", ["a1", "a2"])
    b.add_relationship(PARENT, ACCOUNT, ACCOUNT, [("a1", "a2")])
    t = b.build()
    t.expand(ACCOUNT, ["a1"], [(PARENT, "out", None)], limit=1000)
    t.reachable(ACCOUNT, ["a1"], PARENT, min_hops=1, limit=1000)

``None`` for the start keys walks from every member of the start class. A
step's optional fourth element, and ``reachable``'s ``target_keys``, narrow
where a walk may land to keys a source has already filtered.

``limit`` bounds what a walk returns and holds, its starts included; the
keyword-only ``max_visits`` bounds what it reads (neighbours read by
``expand`` and ``shortest_path``, nodes searched by ``reachable``). Over either, the walk raises
``TopologyLimitExceeded``; it is never truncated.

``page_rank``, ``connected_components`` and ``shortest_paths`` run over a
class's members and the edges of relationships from its key space to itself,
and return keys (with scores, or hop distances and predecessors)::

    ranks, iterations, error = t.page_rank(ACCOUNT, [PARENT], limit=1000)
    t.connected_components(ACCOUNT, [PARENT], limit=1000)
    t.shortest_paths(ACCOUNT, [PARENT], "a1", limit=1000)

``shortest_path`` finds the path to one member, as its keys or ``None``,
searching from both ends at once::

    t.shortest_path(ACCOUNT, [PARENT], "a1", "a3")
"""

from ghost_graph._core import (
    DEBUG_BUILD,
    Topology,
    TopologyBuilder,
    TopologyError,
    TopologyLimitExceeded,
)

__all__ = ["DEBUG_BUILD", "Topology", "TopologyBuilder", "TopologyError", "TopologyLimitExceeded"]
