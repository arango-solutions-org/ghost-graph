//! Building a [`Topology`]: classes first, then subclass links, then
//! relationships, then [`TopologyBuilder::build`].
//!
//! Classes come first because a key space's dictionary holds exactly the keys
//! of its classes' members: members are given on their own, not inferred from
//! edges, so a member with no edge still counts. An edge
//! whose end is not a member of the relationship's domain or range — a foreign
//! key that points at nothing — is dropped and counted, never invented as a node.
//!
//! The order is enforced: the first relationship seals class membership
//! (subclass closure included), and a class or subclass link after it is
//! refused. So each batch of pairs is checked against the members it will be
//! built with, whenever it arrives.

use std::collections::{BTreeMap, HashMap, HashSet};

use graph_builder::prelude::*;
use roaring::RoaringBitmap;

use crate::error::{Result, TopologyError};
use crate::keyspace::KeySpace;
use crate::topology::{Class, Relationship, RelationshipStats, Topology};

/// Pairs held before a relationship's first compaction, and the least it
/// compacts at after that. Compacting sorts every pair held, so it waits until
/// the pairs have doubled: the total cost stays that of one sort.
pub(crate) const COMPACT_AT: usize = 1 << 20;

#[derive(Debug)]
struct PendingRelationship {
    domain: String,
    range: String,
    /// Pairs with both ends members; the first `compacted` are sorted and
    /// distinct, the rest as they arrived.
    pairs: Vec<(u32, u32)>,
    compacted: usize,
    /// Pairs with an end that is not a member of the domain or range.
    dangling: u64,
    /// Pairs already held, dropped by compaction.
    duplicates: u64,
}

impl PendingRelationship {
    fn compact(&mut self) {
        let before = self.pairs.len();
        self.pairs.sort_unstable();
        self.pairs.dedup();
        self.duplicates += (before - self.pairs.len()) as u64;
        self.compacted = self.pairs.len();
    }
}

#[derive(Debug)]
pub struct TopologyBuilder {
    manifest_hash: String,
    as_of: String,
    key_spaces: HashMap<String, KeySpace>,
    classes: HashMap<String, Class>,
    subclass_of: Vec<(String, String)>,
    relationships: HashMap<String, PendingRelationship>,
    /// Set by the first relationship: membership is final from then on.
    sealed: bool,
}

/// Refuse more edges than one CSR can hold. Its offsets are `u32` and count
/// edges; past their range they would wrap, and the build would write outside
/// its arrays. Checked before every CSR is built.
pub(crate) fn check_edge_count(edges: u64) -> Result<()> {
    if edges > u64::from(u32::MAX) {
        return Err(TopologyError::InvalidArgument(format!(
            "a graph holds at most 2^32 - 1 edges, not {edges}"
        )));
    }
    Ok(())
}

fn require(name: &str, value: &str) -> Result<()> {
    if value.is_empty() {
        return Err(TopologyError::InvalidArgument(format!(
            "{name} must not be empty"
        )));
    }
    Ok(())
}

impl TopologyBuilder {
    /// `manifest_hash` identifies the version of the ontology and mapping the
    /// keys were read with; `as_of` is when they were read. Both are stored on
    /// the topology as given, and never interpreted.
    pub fn new(manifest_hash: &str, as_of: &str) -> Result<Self> {
        require("manifest_hash", manifest_hash)?;
        require("as_of", as_of)?;
        Ok(Self {
            manifest_hash: manifest_hash.to_owned(),
            as_of: as_of.to_owned(),
            key_spaces: HashMap::new(),
            classes: HashMap::new(),
            subclass_of: Vec::new(),
            relationships: HashMap::new(),
            sealed: false,
        })
    }

    /// Register a class by IRI with the canonical keys of its direct members.
    /// Classes whose members share canonical keys name the same `key_space`.
    pub fn add_class<'a>(
        &mut self,
        iri: &str,
        key_space: &str,
        keys: impl IntoIterator<Item = &'a str>,
    ) -> Result<()> {
        require("class IRI", iri)?;
        require("key space", key_space)?;
        self.require_unsealed("a class")?;
        if self.classes.contains_key(iri) {
            return Err(TopologyError::DuplicateClass(iri.to_owned()));
        }
        // Every key is checked before any is stored, so a refused class leaves
        // nothing in its key space.
        let keys: Vec<&str> = keys.into_iter().collect();
        if keys.iter().any(|key| key.is_empty()) {
            return Err(TopologyError::InvalidArgument(format!(
                "{iri}: a member key must not be empty"
            )));
        }
        let space = self.key_spaces.entry(key_space.to_owned()).or_default();
        let mut members = RoaringBitmap::new();
        for key in keys {
            members.insert(space.intern(key)?);
        }
        self.classes.insert(
            iri.to_owned(),
            Class {
                key_space: key_space.to_owned(),
                members,
            },
        );
        Ok(())
    }

    /// Record `subclass rdfs:subClassOf superclass`. When membership is sealed
    /// (at the first relationship, or at build), a superclass's members become
    /// the union of its own and all its subclasses', and a cycle is refused.
    pub fn add_subclass(&mut self, subclass: &str, superclass: &str) -> Result<()> {
        self.require_unsealed("a subclass link")?;
        let sub = self.class(subclass)?;
        let sup = self.class(superclass)?;
        if sub.key_space != sup.key_space {
            return Err(TopologyError::SubclassKeySpace {
                subclass: subclass.to_owned(),
                subclass_space: sub.key_space.clone(),
                superclass: superclass.to_owned(),
                superclass_space: sup.key_space.clone(),
            });
        }
        self.subclass_of
            .push((subclass.to_owned(), superclass.to_owned()));
        Ok(())
    }

    /// Register a relationship by its object-property IRI, with its domain and
    /// range class IRIs and its (subject key, object key) pairs.
    pub fn add_relationship<'a>(
        &mut self,
        iri: &str,
        domain: &str,
        range: &str,
        pairs: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Result<()> {
        require("relationship IRI", iri)?;
        if self.relationships.contains_key(iri) {
            return Err(TopologyError::DuplicateRelationship(iri.to_owned()));
        }
        self.class(domain)?;
        self.class(range)?;
        self.seal()?;
        self.relationships.insert(
            iri.to_owned(),
            PendingRelationship {
                domain: domain.to_owned(),
                range: range.to_owned(),
                pairs: Vec::new(),
                compacted: 0,
                dangling: 0,
                duplicates: 0,
            },
        );
        self.extend_relationship(iri, pairs)
    }

    /// Append (subject key, object key) pairs to a relationship already
    /// registered, so its edges can be read and added in batches without the
    /// caller holding them all. Pairs repeated across batches, and pairs that
    /// dangle, are dropped and counted exactly as if added at once; the
    /// builder holds about the distinct pairs, not every pair streamed.
    pub fn extend_relationship<'a>(
        &mut self,
        iri: &str,
        pairs: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Result<()> {
        let pending = self
            .relationships
            .get_mut(iri)
            .ok_or_else(|| TopologyError::UnknownRelationship(iri.to_owned()))?;
        let domain = &self.classes[&pending.domain];
        let range = &self.classes[&pending.range];
        let domain_space = &self.key_spaces[&domain.key_space];
        let range_space = &self.key_spaces[&range.key_space];
        for (subject, object) in pairs {
            // A key can be in the end's key space yet not a member of the end
            // class (it belongs to a sibling class): that edge dangles too.
            match (domain_space.id(subject), range_space.id(object)) {
                (Some(s), Some(o)) if domain.members.contains(s) && range.members.contains(o) => {
                    pending.pairs.push((s, o));
                }
                _ => pending.dangling += 1,
            }
        }
        if pending.pairs.len() >= COMPACT_AT.max(2 * pending.compacted) {
            pending.compact();
        }
        Ok(())
    }

    fn require_unsealed(&self, what: &str) -> Result<()> {
        if self.sealed {
            return Err(TopologyError::InvalidArgument(format!(
                "{what} must be added before the first relationship"
            )));
        }
        Ok(())
    }

    /// Make membership final: each class's direct members join every
    /// ancestor's. Runs once, at the first relationship or at build.
    fn seal(&mut self) -> Result<()> {
        if self.sealed {
            return Ok(());
        }
        for link in self.closure_order()? {
            let (sub, sup) = &self.subclass_of[link];
            let members = self.classes[sub].members.clone();
            if let Some(class) = self.classes.get_mut(sup) {
                class.members |= members;
            }
        }
        self.sealed = true;
        Ok(())
    }

    fn class(&self, iri: &str) -> Result<&Class> {
        self.classes
            .get(iri)
            .ok_or_else(|| TopologyError::UnknownClass(iri.to_owned()))
    }

    /// The subclass links, as indices into `subclass_of`, in an order where a
    /// class's members are complete before they join its superclass's. Each
    /// link is followed once, by a loop: a call per level or a visit per path
    /// would let a deep or tangled hierarchy overflow the stack or never end.
    fn closure_order(&self) -> Result<Vec<usize>> {
        let mut links_up: HashMap<&str, Vec<usize>> = HashMap::new();
        // Per class, its subclass links not yet in the order.
        let mut waiting: HashMap<&str, usize> =
            self.classes.keys().map(|iri| (iri.as_str(), 0)).collect();
        for (link, (sub, sup)) in self.subclass_of.iter().enumerate() {
            links_up.entry(sub).or_default().push(link);
            *waiting.entry(sup).or_default() += 1;
        }
        let mut complete: Vec<&str> = waiting
            .iter()
            .filter_map(|(&iri, &links)| (links == 0).then_some(iri))
            .collect();
        let mut order = Vec::with_capacity(self.subclass_of.len());
        while let Some(iri) = complete.pop() {
            for &link in links_up.get(iri).map(Vec::as_slice).unwrap_or_default() {
                order.push(link);
                let sup = self.subclass_of[link].1.as_str();
                let links = waiting.entry(sup).or_default();
                *links -= 1;
                if *links == 0 {
                    complete.push(sup);
                }
            }
        }
        if order.len() == self.subclass_of.len() {
            return Ok(order);
        }

        // A class still waiting is on a cycle or above one, and has a subclass
        // that is waiting too. Going down through those comes round to a class
        // on the cycle. Taking the first by name repeats the same answer.
        let mut below: BTreeMap<&str, &str> = BTreeMap::new();
        for (sub, sup) in &self.subclass_of {
            if waiting[sub.as_str()] > 0 {
                let first = below.entry(sup).or_insert(sub);
                *first = (*first).min(sub);
            }
        }
        let mut seen = HashSet::new();
        let mut at = *below.keys().next().expect("a link is left over");
        while seen.insert(at) {
            at = below[at];
        }
        Err(TopologyError::SubclassCycle(at.to_owned()))
    }

    pub fn build(mut self) -> Result<Topology> {
        // 1. Subclass closure, if no relationship has sealed membership yet.
        self.seal()?;

        // 2. Relationships: the last repeated pairs go, then the CSR is built.
        let mut relationships = HashMap::new();
        for (iri, mut pending) in std::mem::take(&mut self.relationships) {
            pending.compact();
            let pairs = pending.pairs;
            let edges = pairs.len() as u64;
            check_edge_count(edges)?;
            // `Sorted`, never `Deduplicated`: that layout also removes (u, u),
            // which between two key spaces joins two different entities.
            let graph: Option<DirectedCsrGraph<u32>> = if pairs.is_empty() {
                None
            } else {
                Some(
                    GraphBuilder::new()
                        .csr_layout(CsrLayout::Sorted)
                        .edges(pairs)
                        .build(),
                )
            };
            let nodes = graph.as_ref().map_or(0, |g| u64::from(g.node_count()));
            relationships.insert(
                iri,
                Relationship {
                    domain: pending.domain,
                    range: pending.range,
                    graph,
                    stats: RelationshipStats {
                        edges,
                        dangling_dropped: pending.dangling,
                        duplicates_dropped: pending.duplicates,
                        // offsets (n + 1) and targets (m), out and in, u32 each.
                        approx_bytes: 2 * 4 * (nodes + 1 + edges),
                    },
                },
            );
        }

        Ok(Topology {
            manifest_hash: self.manifest_hash,
            as_of: self.as_of,
            key_spaces: self.key_spaces,
            classes: self.classes,
            relationships,
        })
    }
}
