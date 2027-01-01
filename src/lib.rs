//! Keys and edges of an ontology's relationships, held in compressed sparse
//! rows and walked in memory. `docs/design.md` explains the design.
//!
//! It holds no property values: a walk returns canonical keys, and the caller
//! fetches whatever values its answer shows from the sources that own them.
//! Every class and relationship is registered by its ontology IRI, and a built
//! [`Topology`] carries the manifest hash it was built against.
//!
//! The CSR core is `graph_builder` (neo4j-labs/graph), pinned exactly; this
//! crate owns the API above it, so the core can be replaced without touching a
//! caller. Weakly connected components over a class's members
//! ([`Topology::connected_components`]) are the same project's `graph` crate,
//! pinned the same way; PageRank ([`Topology::page_rank`]) is ghost-graph's
//! own, so its scores repeat exactly and match the usual PageRank, and so are
//! shortest paths by hop count, to every member ([`Topology::shortest_paths`])
//! or to one ([`Topology::shortest_path`]).

mod analytics;
mod builder;
mod error;
mod keyspace;
mod topology;

#[cfg(feature = "python")]
mod pool;
#[cfg(feature = "python")]
mod python;

pub use analytics::{PageRank, PageRankParams, Reached};
pub use builder::TopologyBuilder;
pub use error::{Result, TopologyError};
pub use topology::{Direction, RelationshipStats, Step, Topology};

#[cfg(test)]
mod tests;
