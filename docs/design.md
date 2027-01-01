# Design

ghost-graph answers one kind of question quickly: which entities are connected,
and how. It holds the keys of entities and the edges between them, in memory, and
nothing else. Values such as names, dates and amounts stay in the systems that own
them.

It was built for the Contextual Data Fabric, which answers questions across
several databases without copying them. Each hop of a relationship there costs
another round trip to a database. Holding only the edges in memory makes the hops
cheap, and the values an answer shows are still read from their source. Nothing
in the library depends on that project.

## What a topology holds

| Held | Form |
|---|---|
| Keys | Per key space, a dictionary from each key to a dense `u32` id, and back |
| Class membership | Per class, a bitmap of ids |
| Edges | Per relationship, compressed sparse rows (CSR) in both directions |
| Provenance | The caller's `manifest_hash` and `as_of`, stored as given |

It holds no labels, weights or property values. This keeps a snapshot small, and
means the values in an answer are never stale copies.

A relationship's CSR takes about 8 bytes per edge plus 8 per node, counting both
directions. Each key's text is stored twice. `Topology.approx_bytes` adds these
up. It leaves out the dictionaries' own overhead and the membership bitmaps, so
real use is higher, several times so when keys are short and edges are few.

### Key spaces

One entity has one id, however many classes it belongs to. Classes whose members
share the same keys therefore share a **key space**. `Account` and its subclass
`PremiumAccount` do; `Contact` has its own. A superclass's members include its
subclasses' members.

Ids are only meaningful inside their key space: id 0 may be an account in one and
a contact in another. Two rules follow.

- **Analytics run within one key space.** A single graph over two of them would
  join unrelated entities, so it is refused.
- **An edge from id 0 to id 0 is kept.** Between two key spaces it links two
  different entities. Within one it is a genuine self-loop.

### Provenance

`manifest_hash` identifies the version of the ontology and mapping that the keys
were read with. ghost-graph never interprets it. A caller compares it with the
current version and stops using a snapshot that no longer matches.

## Building

Classes and subclass links come first, then relationships. The first relationship
makes membership final, so every batch of pairs is checked against the same
members whenever it arrives.

- **Members are given, not inferred from edges.** An account with no contacts is
  still an account, and counts and PageRank need it.
- **A pair whose end is not a member is dropped and counted.** It is a foreign key
  that points at nothing. `relationship_stats` reports how many.
- **A repeated pair is dropped and counted**, since an RDF graph holds a triple
  once.

A built topology is immutable. To refresh one, build another and swap it in.

## Walks

The two walks follow the two behaviours SPARQL defines, so an answer can be
compared with a SPARQL engine's over the same edges.

| Walk | SPARQL | Returns |
|---|---|---|
| `expand` | a chain of patterns, `?a :p ?b . ?b :q ?c` | a row per path, duplicates included |
| `reachable` | a property path, `:p+` or `:p*` | each (start, end) pair once |

`expand_columns` is `expand` returned as one list per position, which is much
cheaper in Python for large results.

### Limits

**A walk is refused, never cut short.** A partial answer looks like a complete
one, and a caller that counts or joins it would be silently wrong.

- `limit` bounds what a walk returns and holds, including its starts.
- `max_visits` bounds what it reads: the neighbours `expand` and `shortest_path`
  read, or the nodes `reachable` searches. A narrow filter can make a walk read a great deal and
  return almost nothing, and only `max_visits` stops that.

Neither ever changes an answer. A walk returns exactly what it would without the
bound, or raises `TopologyLimitExceeded`.

## Analytics

PageRank, weakly connected components and shortest paths run over one class's
members and the edges of one or more relationships between them. A member with no
edges is still a node.

Results are repeatable. The same snapshot and arguments give the same keys in the
same order, and PageRank gives the same scores bit for bit. That is why PageRank
runs on one thread and adds in a fixed order. A node with no outgoing edge shares
its score with every node, so scores sum to 1, as in networkx.

Shortest paths come in two forms. `shortest_paths` goes from one member to every
member it reaches. `shortest_path` goes to one, and searches from both ends, each
time reading the next level of whichever end has fewer neighbours to read. From an
ancestor of millions down to one descendant, the first reads all of them and the
second little more than the descendant's own ancestors. Where several paths are
equally short, both return the same one: each key's predecessor is the lowest-id
one.

## Dependencies

The CSR comes from the [`graph_builder`](https://github.com/neo4j-labs/graph)
crate, and connected components from the same project's `graph` crate. Both are
pinned to exact versions, because the layout they build is part of what
ghost-graph's tests check. ghost-graph owns the API above them, so either could be
replaced without changing callers.

`graph_builder` 0.4.2 depends on `fxhash`, which its author no longer maintains
([RUSTSEC-2025-0057](https://rustsec.org/advisories/RUSTSEC-2025-0057)). The
advisory reports no vulnerability, so we accept it for now. A weekly check
reports any new advisory.

## Limits of the design

- A key space holds at most 2³² − 1 keys. More is refused.
- A relationship holds at most 2³² − 1 edges, and so does the graph an analytic
  runs over. More is refused.
- There are no edge weights, so shortest paths count hops.
- There are no incremental updates: a change means a rebuild.
- Everything must fit in one process's memory. There is no on-disk format.
- There is no access control. Whoever holds a topology can read every key in it.
