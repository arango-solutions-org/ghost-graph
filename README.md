# ghost-graph

Walk the relationships in your data in memory, while the data itself stays where
it is.

ghost-graph is a Rust library with Python bindings. You give it the keys of your
entities and the links between them, from any number of databases. It answers
questions about how they connect: multi-hop walks, reachability, shortest paths,
PageRank and connected components. It returns keys, and you fetch the names, dates
and amounts you need from the systems that own them.

> The name is a nod to *The Ghost Map* (Steven Johnson, 2006): in 1854 John
> Snow mapped the Broad Street cholera deaths and found the pump nobody could
> see. A ghost graph holds the shape of the connections, not the data.

**Use it when** relationships span several systems, or a question takes many hops,
and copying all the data into a graph database isn't an option.

**Look elsewhere if** you need to filter on properties during a walk, weighted
paths, incremental updates, or a graph larger than memory.

**Status:** before 1.0 and maintained on a best-effort basis. The API may change
between minor versions.

## Install

```sh
pip install ghost-graph
```

There are wheels for Linux (x86_64, aarch64) and macOS (x86_64, arm64), for Python
3.11 and later. Elsewhere pip builds from source, which needs Rust 1.90 or later.

## Quick start

Classes and relationships are named by IRI, as in an ontology. Any unique string
works.

```pycon
>>> from ghost_graph import TopologyBuilder
>>> ACCOUNT, CONTACT = "urn:c#Account", "urn:c#Contact"
>>> WORKS_FOR, PARENT = "urn:c#worksFor", "urn:c#parentAccount"

>>> b = TopologyBuilder("mapping-v1", "2026-01-01T00:00:00Z")
>>> b.add_class(ACCOUNT, "account", ["a1", "a2", "a3", "a4"])
>>> b.add_class(CONTACT, "contact", ["c1", "c2"])
>>> b.add_relationship(WORKS_FOR, CONTACT, ACCOUNT, [("c1", "a1"), ("c2", "a2")])
>>> b.add_relationship(PARENT, ACCOUNT, ACCOUNT, [("a1", "a2"), ("a2", "a3")])
>>> t = b.build()

```

The builder's two arguments are labels that travel with the snapshot: the version
of the mapping the keys were read with, and when they were read.

Which account does contact `c1` work for, and what is that account's parent?

```pycon
>>> t.expand(CONTACT, ["c1"], [(WORKS_FOR, "out", None), (PARENT, "out", None)], limit=1000)
[['c1', 'a1', 'a2']]

```

Which accounts are above `a1`, at any distance?

```pycon
>>> t.reachable(ACCOUNT, ["a1"], PARENT, limit=1000)
[('a1', 'a2'), ('a1', 'a3')]

```

## Building

- **Key spaces.** `add_class`'s second argument names the key space. Classes whose
  members share the same keys, such as a class and its subclass, share one.
- **Subclasses.** `add_subclass(subclass, superclass)` makes a superclass include
  its subclasses' members.
- **Order.** Add classes and subclass links before the first relationship. One
  added later is refused.
- **Batches.** `extend_relationship(iri, pairs)` adds pairs to a relationship
  already registered, with the same result as adding them all at once.
- **Bad pairs.** A pair whose key isn't a member of the class is dropped and
  counted, and so is a repeated pair. `relationship_stats` reports both.

## Walks

| Method | Returns | In SPARQL |
|---|---|---|
| `expand` | One row per path over a fixed chain of hops | `?a :p ?b . ?b :q ?c` |
| `expand_columns` | The same, as one list per position; faster for large results | |
| `reachable` | Each (start, end) pair once, over any number of hops | `:p+`, or `:p*` with `min_hops=0` |

Each step is `(relationship, direction, target_class)`. The direction is `"out"`
or `"in"`, and a `target_class` of `None` accepts any member the relationship can
reach. An optional fourth item limits where the hop may land. `reachable` takes
the same as `target_keys`.

Passing `None` for the start keys starts from every member of the class; an empty
list matches nothing. Here, from every contact, landing only on `a1`:

```pycon
>>> t.expand(CONTACT, None, [(WORKS_FOR, "out", None, ["a1"])], limit=1000)
[['c1', 'a1']]

```

### Limits

A walk over its limit raises `TopologyLimitExceeded`. It never returns a partial
answer.

- **`limit`** bounds what a walk returns and holds. Its starts count too, so
  starting from a whole class larger than the limit is refused.
- **`max_visits`** bounds what a walk reads: every neighbour `expand` reads, or
  every node `reachable` searches. The default, `None`, sets no bound. Set it when
  a filter might make a walk read a lot and return little.

```pycon
>>> t.reachable(ACCOUNT, None, PARENT, target_keys=["a3"], limit=1000, max_visits=1_000_000)
[('a1', 'a3'), ('a2', 'a3')]

>>> t.reachable(ACCOUNT, None, PARENT, limit=2)
Traceback (most recent call last):
    ...
ghost_graph.TopologyLimitExceeded: the walk would return more than 2 rows — refused, not truncated

```

## Analytics

These run over one class's members and the relationships between them. Members
with no edges are included.

```pycon
>>> ranks, iterations, error = t.page_rank(ACCOUNT, [PARENT], limit=1000)
>>> [(key, round(score, 3)) for key, score in ranks]
[('a1', 0.156), ('a2', 0.288), ('a3', 0.401), ('a4', 0.156)]

>>> t.connected_components(ACCOUNT, [PARENT], limit=1000)
[['a1', 'a2', 'a3'], ['a4']]

>>> t.shortest_paths(ACCOUNT, [PARENT], "a1", limit=1000)
[('a1', 0, None), ('a2', 1, 'a1'), ('a3', 2, 'a2')]

>>> t.shortest_path(ACCOUNT, [PARENT], "a1", "a3")
['a1', 'a2', 'a3']

```

- **PageRank** follows each relationship from its domain to its range; give
  `(iri, "in")` to reverse it. Defaults are `damping=0.85`, `max_iterations=20` and
  `tolerance=1e-4`. It also returns the iterations run and the last iteration's
  total change, so you can tell whether it converged. Scores sum to 1.
- **Connected components** ignore edge direction.
- **Shortest paths** count hops from one source, and take directions as PageRank
  does. Each row is a key, its distance, and the key before it on a shortest path.
- **Shortest path** is the one between two members, or `None`. It searches from both
  ends at once, so use it rather than `shortest_paths` when you know the target.
  Where several paths are equally short, both give the same one. It takes
  `max_visits`, the neighbours it may read, rather than a `limit`.
- **Limits.** PageRank and components refuse a class with more members than
  `limit`. Shortest paths refuse once more than `limit` members are reached.

Every relationship must run from the class's key space to itself. The same snapshot
and arguments always give the same results in the same order, PageRank scores
included.

Walks and analytics release the GIL, so they can run in parallel threads. A
topology built before a `fork` can be used in the child.

## Learn more

- [Design](https://github.com/arango-solutions-org/ghost-graph/blob/main/docs/design.md):
  what is held, and why it behaves this way
- [Changelog](https://github.com/arango-solutions-org/ghost-graph/blob/main/CHANGELOG.md)
- [Contributing](https://github.com/arango-solutions-org/ghost-graph/blob/main/CONTRIBUTING.md)
  and [releasing](https://github.com/arango-solutions-org/ghost-graph/blob/main/RELEASE.md)
- [Reporting a security problem](https://github.com/arango-solutions-org/ghost-graph/blob/main/SECURITY.md)

ghost-graph was built for the Contextual Data Fabric, a project for answering
questions across databases without copying them, and works on its own.

## Licence

MIT; see [LICENSE](https://github.com/arango-solutions-org/ghost-graph/blob/main/LICENSE).
The compressed sparse rows and connected components come from the
[`graph_builder` and `graph`](https://github.com/neo4j-labs/graph) crates. The
notices of every crate in the wheels are in
[THIRD-PARTY-LICENSES.txt](https://github.com/arango-solutions-org/ghost-graph/blob/main/THIRD-PARTY-LICENSES.txt).
