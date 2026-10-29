//! Building a [`Topology`]: classes first, then subclass links, then
//! relationships, then [`TopologyBuilder::build`].
//!
//! Classes come first because a key space's dictionary holds exactly the keys
//! of its classes' members (ADR-0011 D5: members are read on their own). An edge
//! whose end is not a member of the relationship's domain or range — a foreign
//! key that points at nothing — is dropped and counted, never invented as a node.

use std::collections::{HashMap, HashSet};

use graph_builder::prelude::*;
use roaring::RoaringBitmap;

use crate::error::{Result, TopologyError};
use crate::keyspace::KeySpace;
use crate::topology::{Class, Relationship, RelationshipStats, Topology};

#[derive(Debug)]
struct PendingRelationship {
    domain: String,
    range: String,
    pairs: Vec<(u32, u32)>,
    /// Pairs with a key no class in the end's key space has as a member.
    unknown: u64,
}

#[derive(Debug)]
pub struct TopologyBuilder {
    manifest_hash: String,
    as_of: String,
    key_spaces: HashMap<String, KeySpace>,
    classes: HashMap<String, Class>,
    subclass_of: Vec<(String, String)>,
    relationships: HashMap<String, PendingRelationship>,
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
    /// `manifest_hash` is the manifest's `contentHash`; `as_of` is when the keys
    /// were read. Both travel with every answer the topology serves.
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
        if self.classes.contains_key(iri) {
            return Err(TopologyError::DuplicateClass(iri.to_owned()));
        }
        let space = self.key_spaces.entry(key_space.to_owned()).or_default();
        let mut members = RoaringBitmap::new();
        for key in keys {
            if key.is_empty() {
                return Err(TopologyError::InvalidArgument(format!(
                    "{iri}: a member key must not be empty"
                )));
            }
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

    /// Record `subclass rdfs:subClassOf superclass`. At build, a superclass's
    /// members become the union of its own and all its subclasses'.
    pub fn add_subclass(&mut self, subclass: &str, superclass: &str) -> Result<()> {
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
        self.relationships.insert(
            iri.to_owned(),
            PendingRelationship {
                domain: domain.to_owned(),
                range: range.to_owned(),
                pairs: Vec::new(),
                unknown: 0,
            },
        );
        self.extend_relationship(iri, pairs)
    }

    /// Append (subject key, object key) pairs to a relationship already
    /// registered, so its edges can be read and added in batches without the
    /// caller holding them all. Pairs repeated across batches, and pairs that
    /// dangle, are dropped and counted at build as if added at once.
    pub fn extend_relationship<'a>(
        &mut self,
        iri: &str,
        pairs: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Result<()> {
        let pending = self
            .relationships
            .get_mut(iri)
            .ok_or_else(|| TopologyError::UnknownRelationship(iri.to_owned()))?;
        let domain_space = &self.key_spaces[&self.classes[&pending.domain].key_space];
        let range_space = &self.key_spaces[&self.classes[&pending.range].key_space];
        for (subject, object) in pairs {
            match (domain_space.id(subject), range_space.id(object)) {
                (Some(s), Some(o)) => pending.pairs.push((s, o)),
                _ => pending.unknown += 1,
            }
        }
        Ok(())
    }

    fn class(&self, iri: &str) -> Result<&Class> {
        self.classes
            .get(iri)
            .ok_or_else(|| TopologyError::UnknownClass(iri.to_owned()))
    }

    /// Every class `iri` is a subclass of, directly or not.
    fn ancestors(&self, iri: &str, parents: &HashMap<&str, Vec<&str>>) -> Result<Vec<String>> {
        let mut found = Vec::new();
        let mut on_path = HashSet::from([iri]);
        self.walk_up(iri, parents, &mut on_path, &mut found)?;
        found.sort_unstable();
        found.dedup();
        Ok(found)
    }

    fn walk_up<'a>(
        &self,
        iri: &'a str,
        parents: &HashMap<&'a str, Vec<&'a str>>,
        on_path: &mut HashSet<&'a str>,
        found: &mut Vec<String>,
    ) -> Result<()> {
        for &parent in parents.get(iri).map(Vec::as_slice).unwrap_or_default() {
            if !on_path.insert(parent) {
                return Err(TopologyError::SubclassCycle(parent.to_owned()));
            }
            found.push(parent.to_owned());
            self.walk_up(parent, parents, on_path, found)?;
            on_path.remove(parent);
        }
        Ok(())
    }

    pub fn build(mut self) -> Result<Topology> {
        // 1. Subclass closure: each class's direct members join every ancestor.
        let mut parents: HashMap<&str, Vec<&str>> = HashMap::new();
        for (sub, sup) in &self.subclass_of {
            parents.entry(sub.as_str()).or_default().push(sup.as_str());
        }
        let mut additions: Vec<(String, RoaringBitmap)> = Vec::new();
        for (iri, class) in &self.classes {
            for ancestor in self.ancestors(iri, &parents)? {
                additions.push((ancestor, class.members.clone()));
            }
        }
        for (ancestor, members) in additions {
            if let Some(class) = self.classes.get_mut(&ancestor) {
                class.members |= members;
            }
        }

        // 2. Relationships: drop dangling and repeated pairs, then build the CSR.
        let mut relationships = HashMap::new();
        for (iri, pending) in std::mem::take(&mut self.relationships) {
            let domain = &self.classes[&pending.domain].members;
            let range = &self.classes[&pending.range].members;
            let resolved = pending.pairs.len() as u64;
            // A key can be in the end's key space yet not a member of the end
            // class (it belongs to a sibling class): that edge dangles too.
            let mut pairs: Vec<(u32, u32)> = pending
                .pairs
                .into_iter()
                .filter(|&(s, o)| domain.contains(s) && range.contains(o))
                .collect();
            let kept_before_dedup = pairs.len() as u64;
            let dangling = pending.unknown + (resolved - kept_before_dedup);
            pairs.sort_unstable();
            pairs.dedup();
            let edges = pairs.len() as u64;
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
                        dangling_dropped: dangling,
                        duplicates_dropped: kept_before_dedup - edges,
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
