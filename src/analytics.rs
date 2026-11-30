//! Topology analytics (CDF M13 FR-8): PageRank, weakly connected components and
//! single-source shortest paths over the edges of one or more relationships
//! held in a [`Topology`].
//!
//! Connected components are neo4j-labs/graph's (`graph`, pinned exactly beside
//! `graph_builder`, ADR-0011 D3). PageRank is ghost-graph's own (CDF #398):
//! `graph` 0.3.2's PageRank is not repeatable run to run above 16,384 nodes and
//! loses the rank of a node with no out-edge, and we work around the crates in
//! our own code rather than change them. This module chooses the graph both
//! run over and turns their ids back into keys. Shortest paths are a
//! breadth-first search of ghost-graph's own over the same graph, read from
//! the relationships directly rather than built.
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
//! **Admission.** PageRank and components return one row per member of their
//! class, so a class with more members than `limit` is refused before anything
//! is built, never truncated. Shortest paths return a row per member reached,
//! and more than `limit` of those is refused.
//!
//! **Determinism.** Keys come back in the class's id order (the order its key
//! space first saw them), and components in the order of their first member,
//! so the same snapshot gives the same keys in the same order. Component
//! membership is exact. A shortest path's predecessor is the lowest-id one
//! among equals. PageRank runs on one thread and adds in a fixed order,
//! so the same snapshot and parameters give bit-for-bit the same scores, and a
//! caller that sorts by score gets the same order every run.

use graph::prelude::{
    wcc_afforest_dss, Components, CsrLayout, DirectedCsrGraph, DirectedDegrees, DirectedNeighbors,
    Graph, GraphBuilder, WccConfig,
};

use std::collections::BTreeMap;

use crate::error::{Result, TopologyError};
use crate::topology::{Class, Direction, Relationship, Topology};

/// PageRank's parameters. The defaults are Neo4j Graph Data Science's damping
/// and iteration count, and the tolerance `graph` used.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageRankParams {
    /// The probability a random surfer follows an edge rather than jumps to
    /// any node: in `[0, 1)`. Default 0.85.
    pub damping: f64,
    /// The most iterations to run: at least 1. Default 20.
    pub max_iterations: usize,
    /// Stop once an iteration changes the scores by less than this in total
    /// (the sum of absolute changes): finite and at least 0. Default 1e-4.
    pub tolerance: f64,
}

impl Default for PageRankParams {
    fn default() -> Self {
        Self {
            damping: 0.85,
            max_iterations: 20,
            tolerance: 1e-4,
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
    pub ranks: Vec<(&'a str, f64)>,
    /// Iterations run. Equal to `max_iterations` with `error` at or above the
    /// tolerance means the scores had not converged; that is reported, not
    /// refused, since the iterations asked for were all run.
    pub iterations: usize,
    /// The total absolute change in scores made by the last iteration.
    pub error: f64,
}

/// A member a shortest-path search reached: its key, its distance in hops
/// from the source, and the member before it on a shortest path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reached<'a> {
    pub key: &'a str,
    pub distance: u32,
    /// `None` for the source itself.
    pub parent: Option<&'a str>,
}

impl Topology {
    /// PageRank over `class_iri`'s members and the edges of `relationships`
    /// between them. Each relationship is followed `Out` (domain to range: an
    /// edge's subject passes rank to its object) or `In` (the reverse).
    ///
    /// The usual PageRank (networkx's, for one): each node starts at `1/N` and
    /// gets `(1 - damping)/N`, plus `damping` times its in-neighbours' scores
    /// each divided by that neighbour's out-degree, plus `damping/N` times the
    /// total score of the nodes with no out-edge, which share theirs with
    /// every node. The scores sum to 1. It runs on one thread in f64 and adds
    /// in a fixed order, so the same snapshot and parameters give the same
    /// scores bit for bit. More than `limit` members is refused.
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
        let ranks = |scores: &[f64]| -> Vec<(&str, f64)> {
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
        let (scores, iterations, error) = power_iteration(&graph, params);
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

    /// Shortest paths by hop count from `source` to every member of
    /// `class_iri` it reaches over the edges of `relationships` between the
    /// class's members, each followed `Out` or `In` as for PageRank. Edges
    /// carry no weight: the tier holds no property values (M13 FR-8; a
    /// weighted path stays on `assembled`).
    ///
    /// Each member reached is a [`Reached`] row: its key, its distance in
    /// hops, and the member before it on a shortest path (`None` for the
    /// source, at distance 0). Where several members at the distance before
    /// could precede it, the predecessor is the one with the lowest id, so
    /// the same snapshot gives the same paths. Rows come in the class's id
    /// order. A `source` that is not a member of the class reaches nothing,
    /// as a walk from it would. More than `limit` members reached is refused.
    pub fn shortest_paths(
        &self,
        class_iri: &str,
        relationships: &[(&str, Direction)],
        source: &str,
        limit: usize,
    ) -> Result<Vec<Reached<'_>>> {
        let class = self.class(class_iri)?;
        let relationships = self.analysed(class, relationships)?;
        let space = self.space(&class.key_space);
        let Some(start) = space.id(source).filter(|&id| class.members.contains(id)) else {
            return Ok(Vec::new());
        };
        // Distance and predecessor by id, for the members reached; one more
        // than `limit` is refused before it is added.
        let mut reached: BTreeMap<u32, (u32, Option<u32>)> = BTreeMap::new();
        let admit = |reached: &BTreeMap<u32, (u32, Option<u32>)>| {
            if reached.len() < limit {
                Ok(())
            } else {
                Err(TopologyError::LimitExceeded { limit })
            }
        };
        admit(&reached)?;
        reached.insert(start, (0, None));
        // Level by level, each level in id order: the first member of a level
        // to reach a node is its lowest-id predecessor at that distance.
        let mut level = vec![start];
        let mut distance = 0;
        while !level.is_empty() {
            distance += 1;
            let mut next = Vec::new();
            for &node in &level {
                for &(relationship, direction) in &relationships {
                    for &neighbor in relationship.neighbors(node, direction) {
                        if class.members.contains(neighbor) && !reached.contains_key(&neighbor) {
                            admit(&reached)?;
                            reached.insert(neighbor, (distance, Some(node)));
                            next.push(neighbor);
                        }
                    }
                }
            }
            next.sort_unstable();
            level = next;
        }
        Ok(reached
            .into_iter()
            .map(|(id, (distance, parent))| Reached {
                key: space.key(id),
                distance,
                parent: parent.map(|p| space.key(p)),
            })
            .collect())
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

/// PageRank by power iteration over `graph`, from `1/N` everywhere, until an
/// iteration changes the scores by less than the tolerance in total or the
/// iterations run out. Returns the scores, the iterations run and the last
/// iteration's total change.
///
/// Each node pulls from its in-neighbours in their sorted order, and the rank
/// of the nodes with no out-edge is summed in node order, so every addition
/// happens in the same order on every run.
fn power_iteration(
    graph: &DirectedCsrGraph<u32>,
    params: PageRankParams,
) -> (Vec<f64>, usize, f64) {
    let n = graph.node_count() as usize;
    let damping = params.damping;
    let base = (1.0 - damping) / n as f64;
    let out_degree: Vec<u32> = (0..n as u32).map(|v| graph.out_degree(v)).collect();
    let mut scores = vec![1.0 / n as f64; n];
    let mut next = vec![0.0; n];
    // A node's score over its out-degree, what each out-edge carries.
    let mut share = vec![0.0; n];
    let (mut iterations, mut error) = (0, 0.0);
    while iterations < params.max_iterations {
        let mut dangling = 0.0;
        for v in 0..n {
            if out_degree[v] == 0 {
                share[v] = 0.0;
                dangling += scores[v];
            } else {
                share[v] = scores[v] / f64::from(out_degree[v]);
            }
        }
        let teleport = base + damping * dangling / n as f64;
        for (v, slot) in next.iter_mut().enumerate() {
            let pulled: f64 = graph
                .in_neighbors(v as u32)
                .as_slice()
                .iter()
                .map(|&u| share[u as usize])
                .sum();
            *slot = teleport + damping * pulled;
        }
        error = scores.iter().zip(&next).map(|(a, b)| (a - b).abs()).sum();
        std::mem::swap(&mut scores, &mut next);
        iterations += 1;
        if error < params.tolerance {
            break;
        }
    }
    (scores, iterations, error)
}
