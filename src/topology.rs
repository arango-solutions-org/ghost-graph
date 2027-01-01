//! A built topology and the two walks it answers.
//!
//! The two walks carry SPARQL's two semantics, so an answer from here can equal
//! the answer a SPARQL engine gives over the same edges:
//!
//! - [`Topology::expand`] is a chain of fixed hops — `?a :p ?b . ?b :q ?c` —
//!   with bag semantics: one row per path, every hop's key in the row.
//! - [`Topology::reachable`] is a property path `:p+` or `:p*`, with set
//!   semantics: each (start, end) pair once, however many paths join them.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};

use graph_builder::prelude::*;
use roaring::RoaringBitmap;

use crate::error::{Result, TopologyError};
use crate::keyspace::KeySpace;

/// The members of one ontology class, as ids in its key space. A superclass's
/// members include its subclasses'.
#[derive(Debug)]
pub(crate) struct Class {
    pub(crate) key_space: String,
    pub(crate) members: RoaringBitmap,
}

/// What a build kept and dropped for one relationship.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RelationshipStats {
    /// Distinct (subject, object) pairs held.
    pub edges: u64,
    /// Pairs dropped because an end is not a member of the relationship's
    /// domain or range class — a foreign key that points at nothing.
    pub dangling_dropped: u64,
    /// Repeated pairs dropped: a triple is in an RDF graph once.
    pub duplicates_dropped: u64,
    /// Approximate bytes of the CSR, both directions.
    pub approx_bytes: u64,
}

pub(crate) struct Relationship {
    pub(crate) domain: String,
    pub(crate) range: String,
    /// `None` when no edge survived the build.
    pub(crate) graph: Option<DirectedCsrGraph<u32>>,
    pub(crate) stats: RelationshipStats,
}

/// Which way a hop follows a relationship: `Out` from its domain to its range,
/// `In` (SPARQL's `^:p`) from its range back to its domain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Out,
    In,
}

impl Direction {
    pub fn parse(text: &str) -> Result<Self> {
        match text {
            "out" => Ok(Self::Out),
            "in" => Ok(Self::In),
            other => Err(TopologyError::InvalidArgument(format!(
                "direction must be \"out\" or \"in\", not {other:?}"
            ))),
        }
    }

    pub(crate) fn reversed(self) -> Self {
        match self {
            Self::Out => Self::In,
            Self::In => Self::Out,
        }
    }
}

/// One hop of [`Topology::expand`]. `target_class` narrows where the hop may
/// land (a subclass of the relationship's end class); `None` means the end
/// class itself. `target_keys` narrows it further to those keys — a filter
/// resolved at the source that owns the data; `None` means no such filter.
#[derive(Clone, Debug)]
pub struct Step {
    pub relationship: String,
    pub direction: Direction,
    pub target_class: Option<String>,
    pub target_keys: Option<Vec<String>>,
}

/// A walk's work, counted against its `max_visits` budget when it has one.
/// Over the budget the walk is refused, never cut short with what it has.
pub(crate) struct Visits {
    made: usize,
    max: Option<usize>,
}

impl Visits {
    pub(crate) fn new(max: Option<usize>) -> Self {
        Self { made: 0, max }
    }

    /// Count `count` more visits, refusing the walk if that passes the budget.
    /// Called before the work is done, so a refused walk does not do it.
    pub(crate) fn make(&mut self, count: usize) -> Result<()> {
        self.made = self.made.saturating_add(count);
        match self.max {
            Some(max_visits) if self.made > max_visits => {
                Err(TopologyError::VisitsExceeded { max_visits })
            }
            _ => Ok(()),
        }
    }
}

/// The ids of `keys` in `space`. A key the space does not hold matches nothing.
fn ids(space: &KeySpace, keys: &[String]) -> RoaringBitmap {
    keys.iter().filter_map(|key| space.id(key)).collect()
}

// `DirectedCsrGraph` has no `Debug`; show what was built instead.
impl std::fmt::Debug for Relationship {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Relationship")
            .field("domain", &self.domain)
            .field("range", &self.range)
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

impl Relationship {
    fn start_class(&self, direction: Direction) -> &str {
        match direction {
            Direction::Out => &self.domain,
            Direction::In => &self.range,
        }
    }

    fn end_class(&self, direction: Direction) -> &str {
        match direction {
            Direction::Out => &self.range,
            Direction::In => &self.domain,
        }
    }

    /// The ids one hop away. A relationship between two key spaces shares one
    /// CSR whose node count covers the larger of the two, so an id past it
    /// simply has no edges.
    pub(crate) fn neighbors(&self, id: u32, direction: Direction) -> &[u32] {
        let Some(graph) = &self.graph else {
            return &[];
        };
        if id >= graph.node_count() {
            return &[];
        }
        match direction {
            Direction::Out => graph.out_neighbors(id).as_slice(),
            Direction::In => graph.in_neighbors(id).as_slice(),
        }
    }
}

/// Keys and edges for an ontology's relationships, tied to the manifest they
/// were built from.
#[derive(Debug)]
pub struct Topology {
    pub(crate) manifest_hash: String,
    pub(crate) as_of: String,
    pub(crate) key_spaces: HashMap<String, KeySpace>,
    pub(crate) classes: HashMap<String, Class>,
    pub(crate) relationships: HashMap<String, Relationship>,
}

impl Topology {
    /// The version of the ontology and mapping this snapshot was built against,
    /// as the builder was told. A caller whose current version differs must not
    /// walk it.
    pub fn manifest_hash(&self) -> &str {
        &self.manifest_hash
    }

    /// When the keys were read, as the builder was told.
    pub fn as_of(&self) -> &str {
        &self.as_of
    }

    /// How many members a class has, its subclasses' included.
    pub fn class_size(&self, class_iri: &str) -> Result<u64> {
        Ok(self.class(class_iri)?.members.len())
    }

    pub fn relationship_stats(&self, relationship_iri: &str) -> Result<&RelationshipStats> {
        Ok(&self.relationship(relationship_iri)?.stats)
    }

    /// How many distinct keys a key space holds: every member of every class
    /// in it, each once.
    pub fn key_space_size(&self, key_space: &str) -> Result<usize> {
        self.key_spaces
            .get(key_space)
            .map(KeySpace::len)
            .ok_or_else(|| TopologyError::InvalidArgument(format!("no key space {key_space:?}")))
    }

    /// Every relationship IRI held, sorted.
    pub fn relationships(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self.relationships.keys().map(String::as_str).collect();
        names.sort_unstable();
        names
    }

    /// Approximate bytes of every CSR and every key's text and id. The
    /// dictionaries' own overhead and the class bitmaps are not counted, so
    /// real use is higher.
    pub fn approx_bytes(&self) -> u64 {
        let graphs: u64 = self
            .relationships
            .values()
            .map(|r| r.stats.approx_bytes)
            .sum();
        let dictionaries: usize = self.key_spaces.values().map(KeySpace::approx_bytes).sum();
        graphs + dictionaries as u64
    }

    pub(crate) fn class(&self, iri: &str) -> Result<&Class> {
        self.classes
            .get(iri)
            .ok_or_else(|| TopologyError::UnknownClass(iri.to_owned()))
    }

    pub(crate) fn relationship(&self, iri: &str) -> Result<&Relationship> {
        self.relationships
            .get(iri)
            .ok_or_else(|| TopologyError::UnknownRelationship(iri.to_owned()))
    }

    pub(crate) fn space(&self, name: &str) -> &KeySpace {
        // Every class names a key space the builder created with it.
        &self.key_spaces[name]
    }

    /// The ids of `keys` that are members of `class_iri`, in the order given,
    /// each once. A key that is not a member matches nothing, as in SPARQL.
    /// `None` is every member of the class, in id order. More than `limit`
    /// starts is refused before any is collected, so a whole-class walk on a
    /// large class costs nothing to refuse. Called once the rest of the walk
    /// is known to be well formed, so a malformed walk is refused for what is
    /// wrong with it, not for its size.
    fn resolve_start(
        &self,
        class: &Class,
        keys: Option<&[String]>,
        limit: usize,
    ) -> Result<Vec<u32>> {
        let Some(keys) = keys else {
            if class.members.len() > limit as u64 {
                return Err(TopologyError::LimitExceeded { limit });
            }
            return Ok(class.members.iter().collect());
        };
        let space = self.space(&class.key_space);
        let mut seen = HashSet::new();
        let ids: Vec<u32> = keys
            .iter()
            .filter_map(|key| space.id(key))
            .filter(|&id| class.members.contains(id) && seen.insert(id))
            .collect();
        if ids.len() > limit {
            return Err(TopologyError::LimitExceeded { limit });
        }
        Ok(ids)
    }

    /// Where a hop may land: `class`'s members, narrowed to `keys` when given.
    fn landing<'a>(&self, class: &'a Class, keys: Option<&[String]>) -> Cow<'a, RoaringBitmap> {
        match keys {
            None => Cow::Borrowed(&class.members),
            Some(keys) => Cow::Owned(ids(self.space(&class.key_space), keys) & &class.members),
        }
    }

    /// A chain of fixed hops from `start_keys` of `start_class` (`None`: every
    /// member). Returns one row per path: the start key, then the key reached
    /// at each hop. More than `limit` rows at any hop, the start included, is
    /// refused, never truncated.
    ///
    /// The limit bounds the paths a walk holds, not what it reads: a hop reads
    /// every neighbour of the paths it extends, landing or not. `max_visits`
    /// bounds that work: every neighbour a hop reads is a visit, counted over
    /// all hops (a path at a node of degree d costs d, whatever lands), and a
    /// walk that would make more is refused with
    /// [`TopologyError::VisitsExceeded`] before it reads them. `None` sets no
    /// budget. The budget never changes an answer: a walk returns exactly what
    /// it would without one, or is refused.
    pub fn expand(
        &self,
        start_class: &str,
        start_keys: Option<&[String]>,
        steps: &[Step],
        limit: usize,
        max_visits: Option<usize>,
    ) -> Result<Vec<Vec<String>>> {
        let (columns, spaces) = self.walk(start_class, start_keys, steps, limit, max_visits)?;
        let spaces: Vec<&KeySpace> = spaces.iter().map(|space| self.space(space)).collect();
        let rows = columns.first().map_or(0, Vec::len);
        Ok((0..rows)
            .map(|row| {
                columns
                    .iter()
                    .zip(&spaces)
                    .map(|(column, space)| space.key(column[row]).to_owned())
                    .collect()
            })
            .collect())
    }

    /// [`Topology::expand`] as columns: one per position in the path, start
    /// first, each holding that position's key for every path in the same
    /// order. Keys are borrowed from the topology rather than copied, and
    /// there is no container per path. `limit` and `max_visits` bound it as
    /// they bound `expand`.
    pub fn expand_columns(
        &self,
        start_class: &str,
        start_keys: Option<&[String]>,
        steps: &[Step],
        limit: usize,
        max_visits: Option<usize>,
    ) -> Result<Vec<Vec<&str>>> {
        let (columns, spaces) = self.walk(start_class, start_keys, steps, limit, max_visits)?;
        Ok(columns
            .into_iter()
            .zip(&spaces)
            .map(|(column, space)| {
                let space = self.space(space);
                column.into_iter().map(|id| space.key(id)).collect()
            })
            .collect())
    }

    /// The walk behind [`Topology::expand`]: a column of ids per position in
    /// the path, and the key space of each.
    pub(crate) fn walk(
        &self,
        start_class: &str,
        start_keys: Option<&[String]>,
        steps: &[Step],
        limit: usize,
        max_visits: Option<usize>,
    ) -> Result<(Vec<Vec<u32>>, Vec<&str>)> {
        let class = self.class(start_class)?;
        let mut spaces: Vec<&str> = vec![&class.key_space];
        let mut hops_to_take = Vec::with_capacity(steps.len());
        for (index, step) in steps.iter().enumerate() {
            let relationship = self.relationship(&step.relationship)?;
            let at = spaces[spaces.len() - 1];
            let start_space = &self
                .class(relationship.start_class(step.direction))?
                .key_space;
            if start_space != at {
                return Err(TopologyError::StepKeySpace {
                    step: index,
                    relationship: step.relationship.clone(),
                    expected: start_space.clone(),
                    actual: at.to_owned(),
                });
            }
            let end = self.landing_class(relationship, step)?;
            hops_to_take.push((
                relationship,
                step.direction,
                self.landing(end, step.target_keys.as_deref()),
            ));
            spaces.push(&end.key_space);
        }
        let starts = self.resolve_start(class, start_keys, limit)?;
        let mut visits = Visits::new(max_visits);

        // Per hop: the ids reached, and for each the path it extends (an index
        // into the previous hop's ids). Columns are built once, at the end.
        let mut hops: Vec<(Vec<usize>, Vec<u32>)> = Vec::with_capacity(steps.len());
        for (relationship, direction, lands) in &hops_to_take {
            let last = hops.last().map_or(&starts, |(_, reached)| reached);
            let mut origin: Vec<usize> = Vec::new();
            let mut next: Vec<u32> = Vec::new();
            for (path, &at) in last.iter().enumerate() {
                let neighbors = relationship.neighbors(at, *direction);
                visits.make(neighbors.len())?;
                for &neighbor in neighbors {
                    if lands.contains(neighbor) {
                        if next.len() == limit {
                            return Err(TopologyError::LimitExceeded { limit });
                        }
                        origin.push(path);
                        next.push(neighbor);
                    }
                }
            }
            hops.push((origin, next));
        }

        // Follow each path back from its last hop to its start.
        let paths = hops
            .last()
            .map_or(starts.len(), |(_, reached)| reached.len());
        let mut index: Vec<usize> = (0..paths).collect();
        let mut columns: Vec<Vec<u32>> = Vec::with_capacity(hops.len() + 1);
        for (origin, reached) in hops.iter().rev() {
            columns.push(index.iter().map(|&i| reached[i]).collect());
            for i in &mut index {
                *i = origin[*i];
            }
        }
        columns.push(index.iter().map(|&i| starts[i]).collect());
        columns.reverse();
        Ok((columns, spaces))
    }

    /// The class a hop lands in: the step's target class, which must share the
    /// relationship's end key space, or the end class itself.
    fn landing_class(&self, relationship: &Relationship, step: &Step) -> Result<&Class> {
        let end_iri = relationship.end_class(step.direction);
        let end = self.class(end_iri)?;
        let Some(target_iri) = step.target_class.as_deref() else {
            return Ok(end);
        };
        let target = self.class(target_iri)?;
        if target.key_space != end.key_space {
            return Err(TopologyError::InvalidArgument(format!(
                "{target_iri} (key space {}) cannot narrow a hop that lands in \
                 {end_iri} (key space {})",
                target.key_space, end.key_space
            )));
        }
        Ok(target)
    }

    /// The property path `relationship+` (`min_hops` 1) or `relationship*`
    /// (`min_hops` 0) from each of `start_keys` (`None`: every member of
    /// `start_class`). Returns each (start, end) pair once, nearest first per
    /// start. `target_class` and `target_keys` narrow which ends are returned,
    /// not which nodes the path may pass through. More than `limit` pairs, or
    /// more than `limit` starts, is refused, as `expand` counts its starts.
    ///
    /// Each start is a search of its own over what it reaches, so the limit
    /// caps the number of searches, not the nodes each one visits.
    /// `max_visits` caps those: every node a search visits — its start, then
    /// each node it reaches for the first time, landing or not — is a visit,
    /// counted across all starts, and a search that would make more is refused
    /// with [`TopologyError::VisitsExceeded`] before it reads that node's
    /// neighbours. A `+` path whose start lies on a cycle visits its start
    /// twice: once to begin, once when the cycle reaches it. `None` sets no
    /// budget. The budget never changes an answer: the pairs are exactly those
    /// returned without one, or the walk is refused.
    #[allow(clippy::too_many_arguments)]
    pub fn reachable(
        &self,
        start_class: &str,
        start_keys: Option<&[String]>,
        relationship_iri: &str,
        direction: Direction,
        min_hops: u8,
        target_class: Option<&str>,
        target_keys: Option<&[String]>,
        limit: usize,
        max_visits: Option<usize>,
    ) -> Result<Vec<(String, String)>> {
        if min_hops > 1 {
            return Err(TopologyError::InvalidArgument(
                "min_hops is 0 (for `*`) or 1 (for `+`)".into(),
            ));
        }
        let relationship = self.relationship(relationship_iri)?;
        let domain_space = &self.class(&relationship.domain)?.key_space;
        let range_space = &self.class(&relationship.range)?.key_space;
        if domain_space != range_space {
            return Err(TopologyError::NotTransitive {
                relationship: relationship_iri.to_owned(),
                domain_space: domain_space.clone(),
                range_space: range_space.clone(),
            });
        }
        let class = self.class(start_class)?;
        if &class.key_space != domain_space {
            return Err(TopologyError::StepKeySpace {
                step: 0,
                relationship: relationship_iri.to_owned(),
                expected: domain_space.clone(),
                actual: class.key_space.clone(),
            });
        }
        let target = match target_class {
            Some(iri) => {
                let target = self.class(iri)?;
                if &target.key_space != domain_space {
                    return Err(TopologyError::InvalidArgument(format!(
                        "{iri} is not in key space {domain_space}"
                    )));
                }
                Some(target)
            }
            None => None,
        };
        let starts = self.resolve_start(class, start_keys, limit)?;
        let space = self.space(domain_space);
        let landing = match (target, target_keys) {
            (Some(target), keys) => Some(self.landing(target, keys)),
            // No class to narrow by: the start of a `*` path need not be a
            // member of the relationship's end class.
            (None, Some(keys)) => Some(Cow::Owned(ids(space, keys))),
            (None, None) => None,
        };
        let lands = |id: u32| landing.as_ref().is_none_or(|l| l.contains(id));

        let mut pairs = Vec::new();
        let mut emit = |start: u32, end: u32| -> Result<()> {
            if !lands(end) {
                return Ok(());
            }
            if pairs.len() == limit {
                return Err(TopologyError::LimitExceeded { limit });
            }
            pairs.push((space.key(start).to_owned(), space.key(end).to_owned()));
            Ok(())
        };

        let mut visits = Visits::new(max_visits);
        for start in starts {
            let mut visited = RoaringBitmap::new();
            if min_hops == 0 {
                visited.insert(start);
                emit(start, start)?;
            }
            let mut queue = VecDeque::from([start]);
            while let Some(node) = queue.pop_front() {
                visits.make(1)?;
                for &neighbor in relationship.neighbors(node, direction) {
                    if visited.insert(neighbor) {
                        emit(start, neighbor)?;
                        queue.push_back(neighbor);
                    }
                }
            }
        }
        Ok(pairs)
    }
}
