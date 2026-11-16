//! Topology analytics (CDF M13 FR-8): PageRank and weakly connected components
//! over the edges of one or more relationships held in a [`Topology`].
//!
//! The algorithms are neo4j-labs/graph's (`graph`, pinned exactly beside
//! `graph_builder`, ADR-0011 D3). This module chooses the graph they run over
//! and turns their ids back into keys; it changes nothing in how they compute.
//!
//! **The graph.** An analytic names a class and the relationships to run over.
//! Its nodes are the class's members, every one of them, including members no
//! edge touches: a PageRank's node total, and a component of one, must count
//! them (ADR-0011 D5). Its edges are the relationships' pairs with both ends
//! members of the class, so a subclass gets the subgraph its members induce.
//! A pair held by more than one of the relationships is one edge, and a pair
//! `(u, u)` is a self-loop the graph keeps. Every relationship must run from
//! the class's key space to itself: between two key spaces, id 0 is two
//! different entities (a contact and an account), and one graph over both
//! would join them.
//!
//! The graph is built for the call and dropped after it; at its peak, while it
//! is built, it takes up to about 24 bytes per edge. No property value is read
//! or returned: results are keys, and for PageRank a score per key.
//!
//! **Admission.** An analytic returns one row per member of its class, so a
//! class with more members than `limit` is refused before anything is built,
//! never truncated.
//!
//! **Determinism.** Keys come back in the class's id order (the order its key
//! space first saw them), and components in the order of their first member,
//! so the same snapshot gives the same keys in the same order. Component
//! membership is exact. PageRank scores are exactly repeatable for a class of
//! at most 16,384 members; above that, `graph` 0.3.2 updates scores in place
//! from several threads at once, so two runs can differ slightly in their
//! scores, each as close to convergence as its tolerance and iterations allow.

use graph::prelude::{
    page_rank, wcc_afforest_dss, Components, CsrLayout, DirectedCsrGraph, DirectedNeighbors, Graph,
    GraphBuilder, PageRankConfig, WccConfig,
};

use crate::error::{Result, TopologyError};
use crate::topology::{Class, Direction, Relationship, Topology};

/// PageRank's parameters. The defaults are `graph`'s own, which are also
/// Neo4j Graph Data Science's damping and iteration count.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageRankParams {
    /// The probability a random surfer follows an edge rather than jumps to
    /// any node: in `[0, 1)`. Default 0.85.
    pub damping: f32,
    /// The most iterations to run: at least 1. Default 20.
    pub max_iterations: usize,
    /// Stop once an iteration changes the scores by less than this in total
    /// (the sum of absolute changes): finite and at least 0. Default 1e-4.
    pub tolerance: f64,
}

impl Default for PageRankParams {
    fn default() -> Self {
        Self {
            damping: PageRankConfig::DEFAULT_DAMPING_FACTOR,
            max_iterations: PageRankConfig::DEFAULT_MAX_ITERATIONS,
            tolerance: PageRankConfig::DEFAULT_TOLERANCE,
        }
    }
}

impl PageRankParams {
    fn check(&self) -> Result<()> {
        if !(0.0..1.0).contains(&self.damping) {
            return Err(TopologyError::InvalidArgument(format!(
                "damping must be at least 0 and less than 1, not {}",
                self.damping
            )));
        }
        if self.max_iterations == 0 {
            return Err(TopologyError::InvalidArgument(
                "max_iterations must be at least 1".into(),
            ));
        }
        if !self.tolerance.is_finite() || self.tolerance < 0.0 {
            return Err(TopologyError::InvalidArgument(format!(
                "tolerance must be finite and at least 0, not {}",
                self.tolerance
            )));
        }
        Ok(())
    }
}

/// A PageRank: a score per member of the class, in the class's id order, and
/// how the iteration ended.
#[derive(Clone, Debug, PartialEq)]
pub struct PageRank<'a> {
    pub ranks: Vec<(&'a str, f32)>,
    /// Iterations run. Equal to `max_iterations` with `error` at or above the
    /// tolerance means the scores had not converged; that is reported, not
    /// refused, since the iterations asked for were all run.
    pub iterations: usize,
    /// The total absolute change in scores made by the last iteration.
    pub error: f64,
}

impl Topology {
    /// PageRank over `class_iri`'s members and the edges of `relationships`
    /// between them. Each relationship is followed `Out` (domain to range: an
    /// edge's subject passes rank to its object) or `In` (the reverse).
    ///
    /// Scores are `graph` 0.3.2's: each node starts at `1/N` and gets
    /// `(1 - damping)/N` plus `damping` times its in-neighbours' scores, each
    /// divided by that neighbour's out-degree. A node with no out-edge passes
    /// its score to nobody, so where there is one the scores sum to less than
    /// 1; where every node has an out-edge they converge to the usual
    /// PageRank (networkx's, for one). More than `limit` members is refused.
    pub fn page_rank(
        &self,
        class_iri: &str,
        relationships: &[(&str, Direction)],
        params: PageRankParams,
        limit: usize,
    ) -> Result<PageRank<'_>> {
        let class = self.class(class_iri)?;
        let relationships = self.analysed(class, relationships)?;
        params.check()?;
        let members = admit(class, limit)?;
        let ranks = |scores: &[f32]| -> Vec<(&str, f32)> {
            let space = self.space(&class.key_space);
            class
                .members
                .iter()
                .zip(scores)
                .map(|(id, &score)| (space.key(id), score))
                .collect()
        };
        let Some(graph) = induced(class, members, &relationships) else {
            return Ok(PageRank {
                ranks: Vec::new(),
                iterations: 0,
                error: 0.0,
            });
        };
        let config = PageRankConfig::new(params.max_iterations, params.tolerance, params.damping);
        let (scores, iterations, error) = page_rank(&graph, config);
        Ok(PageRank {
            ranks: ranks(&scores),
            iterations,
            error,
        })
    }

    /// The weakly connected components of `class_iri`'s members over the
    /// edges of `relationships` between them: two members are in one
    /// component when a path joins them, edges followed either way. Each
    /// component is its members' keys in id order, and components come in the
    /// order of their first member, so a member no edge touches is a
    /// component of its own. More than `limit` members is refused.
    pub fn connected_components(
        &self,
        class_iri: &str,
        relationships: &[&str],
        limit: usize,
    ) -> Result<Vec<Vec<&str>>> {
        let class = self.class(class_iri)?;
        // Weak components ignore direction; `Out` keeps the pairs as held.
        let directed: Vec<(&str, Direction)> = relationships
            .iter()
            .map(|&iri| (iri, Direction::Out))
            .collect();
        let relationships = self.analysed(class, &directed)?;
        let members = admit(class, limit)?;
        let Some(graph) = induced(class, members, &relationships) else {
            return Ok(Vec::new());
        };
        let found = wcc_afforest_dss(&graph, WccConfig::default());

        // Number the components by their first member, whatever id the
        // algorithm gave each, so the order depends only on the snapshot.
        let space = self.space(&class.key_space);
        let mut number = vec![u32::MAX; members as usize];
        let mut components: Vec<Vec<&str>> = Vec::new();
        for (node, id) in class.members.iter().enumerate() {
            let root = found.component(node as u32) as usize;
            if number[root] == u32::MAX {
                number[root] = components.len() as u32;
                components.push(Vec::new());
            }
            components[number[root] as usize].push(space.key(id));
        }
        Ok(components)
    }

    /// The relationships an analytic over `class` runs on, each known and
    /// running from the class's key space to itself.
    fn analysed<'a>(
        &'a self,
        class: &Class,
        relationships: &[(&str, Direction)],
    ) -> Result<Vec<(&'a Relationship, Direction)>> {
        if relationships.is_empty() {
            return Err(TopologyError::InvalidArgument(
                "an analytic runs over at least one relationship".into(),
            ));
        }
        relationships
            .iter()
            .map(|&(iri, direction)| {
                let relationship = self.relationship(iri)?;
                let domain_space = &self.class(&relationship.domain)?.key_space;
                let range_space = &self.class(&relationship.range)?.key_space;
                if domain_space != &class.key_space || range_space != &class.key_space {
                    return Err(TopologyError::NotWithinKeySpace {
                        relationship: iri.to_owned(),
                        domain_space: domain_space.clone(),
                        range_space: range_space.clone(),
                        key_space: class.key_space.clone(),
                    });
                }
                Ok((relationship, direction))
            })
            .collect()
    }
}

/// The class's member count, if it is within `limit`.
fn admit(class: &Class, limit: usize) -> Result<u32> {
    let members = class.members.len();
    if members > limit as u64 {
        return Err(TopologyError::LimitExceeded { limit });
    }
    // A key space's ids are u32, so a class has at most 2^32 members; one
    // with exactly that many has no u32 node count.
    u32::try_from(members).map_err(|_| {
        TopologyError::InvalidArgument("an analytic runs over at most 2^32 - 1 members".into())
    })
}

/// The graph `class`'s members induce over `relationships`: node `i` is the
/// class's `i`-th member in id order, and an edge is a pair with both ends
/// members, turned round for `In`, held once however many relationships hold
/// it. `None` when the class has no members.
fn induced(
    class: &Class,
    members: u32,
    relationships: &[(&Relationship, Direction)],
) -> Option<DirectedCsrGraph<u32>> {
    if members == 0 {
        return None;
    }
    let node = |id: u32| -> Option<u32> {
        // `rank` counts the members up to and including `id`.
        class
            .members
            .contains(id)
            .then(|| class.members.rank(id) as u32 - 1)
    };
    let mut pairs: Vec<(u32, u32)> = Vec::new();
    for &(relationship, direction) in relationships {
        let Some(graph) = &relationship.graph else {
            continue;
        };
        for (from, id) in class.members.iter().enumerate() {
            if id >= graph.node_count() {
                break;
            }
            let from = from as u32;
            for &neighbor in graph.out_neighbors(id).as_slice() {
                if let Some(to) = node(neighbor) {
                    pairs.push(match direction {
                        Direction::Out => (from, to),
                        Direction::In => (to, from),
                    });
                }
            }
        }
    }
    pairs.sort_unstable();
    pairs.dedup();
    // `Sorted`, never `Deduplicated`: that layout also drops (u, u), a real
    // self-loop here. Node values of `()` set the node count to the member
    // count, so members past the last edge are nodes too.
    Some(
        GraphBuilder::new()
            .csr_layout(CsrLayout::Sorted)
            .edges(pairs)
            .node_values(vec![(); members as usize])
            .build(),
    )
}
