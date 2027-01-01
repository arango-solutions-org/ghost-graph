//! Python bindings: `ghost_graph._core`, re-exported by `ghost_graph`.
//!
//! Walks release the GIL, so several engine threads can walk one topology at
//! once. Every refusal raises `TopologyError` (a `ValueError`); a walk over its
//! `limit` or its `max_visits` raises the subclass `TopologyLimitExceeded`, so
//! a caller can tell "too big to answer here" from "asked wrongly".

use std::collections::HashMap;

use pyo3::create_exception;
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyList, PyString};

use crate::keyspace::KeySpace;
use crate::pool::pool;
use crate::{Direction, PageRankParams, Step, Topology, TopologyBuilder};

// Named by the package that exports them: pickle imports an exception by its
// module's name, and `_core` alone is not importable.
create_exception!(ghost_graph, TopologyError, PyValueError);
create_exception!(ghost_graph, TopologyLimitExceeded, TopologyError);

fn raise(err: crate::TopologyError) -> PyErr {
    match err {
        crate::TopologyError::LimitExceeded { .. }
        | crate::TopologyError::VisitsExceeded { .. } => {
            TopologyLimitExceeded::new_err(err.to_string())
        }
        _ => TopologyError::new_err(err.to_string()),
    }
}

/// Run `work` with the GIL released, its parallel steps on this process's own
/// threads. Everything that builds a graph runs through here: Rayon's global
/// pool hangs in a forked child.
fn in_parallel<T: Send>(
    py: Python<'_>,
    work: impl FnOnce() -> crate::Result<T> + Send,
) -> PyResult<T> {
    py.detach(|| pool().map(|pool| pool.install(work)))
        .map_err(|err| PyRuntimeError::new_err(format!("cannot start worker threads: {err}")))?
        .map_err(raise)
}

/// Build a topology: `add_class` for every class first, then `add_subclass`,
/// then `add_relationship` (and `extend_relationship` for later batches of its
/// pairs), then `build()` once. A class or subclass link after the first
/// relationship is refused. Each call releases the GIL while it interns,
/// resolves or sorts.
#[pyclass(name = "TopologyBuilder", module = "ghost_graph._core")]
struct PyTopologyBuilder {
    inner: Option<TopologyBuilder>,
}

impl PyTopologyBuilder {
    fn builder(&mut self) -> PyResult<&mut TopologyBuilder> {
        self.inner
            .as_mut()
            .ok_or_else(|| TopologyError::new_err("this builder has already been built"))
    }
}

#[pymethods]
impl PyTopologyBuilder {
    #[new]
    fn new(manifest_hash: &str, as_of: &str) -> PyResult<Self> {
        Ok(Self {
            inner: Some(TopologyBuilder::new(manifest_hash, as_of).map_err(raise)?),
        })
    }

    fn add_class(
        &mut self,
        py: Python<'_>,
        iri: &str,
        key_space: &str,
        keys: Vec<String>,
    ) -> PyResult<()> {
        let builder = self.builder()?;
        py.detach(|| builder.add_class(iri, key_space, keys.iter().map(String::as_str)))
            .map_err(raise)
    }

    fn add_subclass(&mut self, subclass: &str, superclass: &str) -> PyResult<()> {
        self.builder()?
            .add_subclass(subclass, superclass)
            .map_err(raise)
    }

    fn add_relationship(
        &mut self,
        py: Python<'_>,
        iri: &str,
        domain: &str,
        range: &str,
        pairs: Vec<(String, String)>,
    ) -> PyResult<()> {
        let builder = self.builder()?;
        py.detach(|| {
            builder.add_relationship(
                iri,
                domain,
                range,
                pairs.iter().map(|(s, o)| (s.as_str(), o.as_str())),
            )
        })
        .map_err(raise)
    }

    fn extend_relationship(
        &mut self,
        py: Python<'_>,
        iri: &str,
        pairs: Vec<(String, String)>,
    ) -> PyResult<()> {
        let builder = self.builder()?;
        py.detach(|| {
            builder.extend_relationship(iri, pairs.iter().map(|(s, o)| (s.as_str(), o.as_str())))
        })
        .map_err(raise)
    }

    fn build(&mut self, py: Python<'_>) -> PyResult<PyTopology> {
        let builder = self
            .inner
            .take()
            .ok_or_else(|| TopologyError::new_err("this builder has already been built"))?;
        let topology = in_parallel(py, move || builder.build())?;
        Ok(PyTopology { inner: topology })
    }
}

/// One hop as Python spells it: `(relationship, direction, target_class)`,
/// with the keys the hop may land on as an optional fourth element.
#[derive(FromPyObject)]
enum PyStep {
    Narrowed(String, String, Option<String>, Option<Vec<String>>),
    Plain(String, String, Option<String>),
}

impl PyStep {
    fn into_step(self) -> crate::Result<Step> {
        let (relationship, direction, target_class, target_keys) = match self {
            Self::Narrowed(r, d, c, k) => (r, d, c, k),
            Self::Plain(r, d, c) => (r, d, c, None),
        };
        Ok(Step {
            relationship,
            direction: Direction::parse(&direction)?,
            target_class,
            target_keys,
        })
    }
}

fn into_steps(steps: Vec<PyStep>) -> PyResult<Vec<Step>> {
    steps
        .into_iter()
        .map(PyStep::into_step)
        .collect::<crate::Result<Vec<Step>>>()
        .map_err(raise)
}

/// A relationship an analytic runs over, as Python spells it: its IRI (followed
/// `"out"`), or `(iri, "out" | "in")`.
#[derive(FromPyObject)]
enum PyAnalysed {
    Plain(String),
    Directed(String, String),
}

/// Each relationship an analytic runs over with its direction, `out` where
/// Python gave the IRI alone.
fn directed(relationships: Vec<PyAnalysed>) -> crate::Result<Vec<(String, Direction)>> {
    relationships
        .into_iter()
        .map(|r| match r {
            PyAnalysed::Plain(iri) => Ok((iri, Direction::Out)),
            PyAnalysed::Directed(iri, direction) => Ok((iri, Direction::parse(&direction)?)),
        })
        .collect()
}

/// A PageRank as Python receives it: `(ranks, iterations, error)`.
type PyPageRank = (Vec<(String, f64)>, usize, f64);

/// A column of ids as a Python list of their keys. Paths that share a prefix
/// are adjacent, so a key repeated by fan-out comes in runs; a run shares one
/// string. The column's keys are gathered first, in one tight loop, which is
/// faster than looking each up between string allocations; only one column's
/// are held at a time.
fn key_list<'py>(
    py: Python<'py>,
    column: &[u32],
    space: &KeySpace,
) -> PyResult<Bound<'py, PyList>> {
    let keys: Vec<&str> = column.iter().map(|&id| space.key(id)).collect();
    let mut items: Vec<Bound<'py, PyString>> = Vec::with_capacity(column.len());
    for (index, key) in keys.into_iter().enumerate() {
        let item = match items.last() {
            Some(previous) if column[index - 1] == column[index] => previous.clone(),
            _ => PyString::new(py, key),
        };
        items.push(item);
    }
    PyList::new(py, items)
}

/// A built topology. Immutable: rebuild to change it.
#[pyclass(name = "Topology", module = "ghost_graph._core", frozen)]
struct PyTopology {
    inner: Topology,
}

#[pymethods]
impl PyTopology {
    #[getter]
    fn manifest_hash(&self) -> &str {
        self.inner.manifest_hash()
    }

    #[getter]
    fn as_of(&self) -> &str {
        self.inner.as_of()
    }

    #[getter]
    fn approx_bytes(&self) -> u64 {
        self.inner.approx_bytes()
    }

    fn relationships(&self) -> Vec<String> {
        self.inner
            .relationships()
            .into_iter()
            .map(str::to_owned)
            .collect()
    }

    fn class_size(&self, class_iri: &str) -> PyResult<u64> {
        self.inner.class_size(class_iri).map_err(raise)
    }

    fn key_space_size(&self, key_space: &str) -> PyResult<usize> {
        self.inner.key_space_size(key_space).map_err(raise)
    }

    /// `{"edges", "dangling_dropped", "duplicates_dropped", "approx_bytes"}`.
    fn relationship_stats(&self, relationship_iri: &str) -> PyResult<HashMap<&'static str, u64>> {
        let s = self
            .inner
            .relationship_stats(relationship_iri)
            .map_err(raise)?;
        Ok(HashMap::from([
            ("edges", s.edges),
            ("dangling_dropped", s.dangling_dropped),
            ("duplicates_dropped", s.duplicates_dropped),
            ("approx_bytes", s.approx_bytes),
        ]))
    }

    /// A chain of fixed hops from `start_keys` (`None`: every member of
    /// `start_class`). `steps` is a list of
    /// `(relationship_iri, "out" | "in", target_class_iri | None)`, each
    /// optionally with a fourth element, the keys the hop may land on. Returns
    /// one list per path: the start key, then the key reached at each hop.
    /// `limit` bounds the paths held; `max_visits` (keyword-only, `None` for
    /// no budget) bounds the neighbours read across all hops.
    #[pyo3(signature = (start_class, start_keys, steps, limit, *, max_visits = None))]
    fn expand(
        &self,
        py: Python<'_>,
        start_class: &str,
        start_keys: Option<Vec<String>>,
        steps: Vec<PyStep>,
        limit: usize,
        max_visits: Option<usize>,
    ) -> PyResult<Vec<Vec<String>>> {
        let steps = into_steps(steps)?;
        let topology = &self.inner;
        py.detach(|| {
            topology.expand(
                start_class,
                start_keys.as_deref(),
                &steps,
                limit,
                max_visits,
            )
        })
        .map_err(raise)
    }

    /// `expand` as columns: one list of keys per position in the path, start
    /// first, every list in path order. No list per path, which is most of
    /// what a wide result costs in Python, and a key repeated down a column by
    /// fan-out is one string, not one per path. `limit` and `max_visits` as
    /// for `expand`.
    #[pyo3(signature = (start_class, start_keys, steps, limit, *, max_visits = None))]
    fn expand_columns<'py>(
        &self,
        py: Python<'py>,
        start_class: &str,
        start_keys: Option<Vec<String>>,
        steps: Vec<PyStep>,
        limit: usize,
        max_visits: Option<usize>,
    ) -> PyResult<Bound<'py, PyList>> {
        let steps = into_steps(steps)?;
        let topology = &self.inner;
        let (columns, spaces) = py
            .detach(|| {
                topology.walk(
                    start_class,
                    start_keys.as_deref(),
                    &steps,
                    limit,
                    max_visits,
                )
            })
            .map_err(raise)?;
        let lists = columns
            .iter()
            .zip(&spaces)
            .map(|(column, space)| key_list(py, column, topology.space(space)))
            .collect::<PyResult<Vec<_>>>()?;
        PyList::new(py, lists)
    }

    /// The property path `relationship+` (`min_hops=1`) or `relationship*`
    /// (`min_hops=0`) from `start_keys` (`None`: every member of
    /// `start_class`), as distinct `(start, end)` pairs. `target_class` and
    /// `target_keys` narrow which ends are returned. More than `limit` pairs,
    /// or more than `limit` starts, raises `TopologyLimitExceeded`, as does a
    /// search that would visit more than `max_visits` nodes across all starts
    /// (`None`: no budget).
    #[pyo3(signature = (start_class, start_keys, relationship, *, direction = "out", min_hops = 1, target_class = None, target_keys = None, limit, max_visits = None))]
    #[allow(clippy::too_many_arguments)]
    fn reachable(
        &self,
        py: Python<'_>,
        start_class: &str,
        start_keys: Option<Vec<String>>,
        relationship: &str,
        direction: &str,
        min_hops: u8,
        target_class: Option<&str>,
        target_keys: Option<Vec<String>>,
        limit: usize,
        max_visits: Option<usize>,
    ) -> PyResult<Vec<(String, String)>> {
        let direction = Direction::parse(direction).map_err(raise)?;
        let topology = &self.inner;
        py.detach(|| {
            topology.reachable(
                start_class,
                start_keys.as_deref(),
                relationship,
                direction,
                min_hops,
                target_class,
                target_keys.as_deref(),
                limit,
                max_visits,
            )
        })
        .map_err(raise)
    }

    /// PageRank over `class_iri`'s members and the edges of `relationships`
    /// between them, each a relationship IRI (followed from domain to range)
    /// or `(iri, "out" | "in")`. Returns `(ranks, iterations, error)`: a
    /// `(key, score)` per member in the class's id order, the iterations run,
    /// and the last iteration's total change in scores. The scores are the
    /// usual PageRank (networkx's): a node with no out-edge shares its score
    /// with every node, so they sum to 1. The same snapshot and parameters
    /// give the same scores on every run. More than `limit` members raises
    /// `TopologyLimitExceeded`.
    #[pyo3(signature = (class_iri, relationships, *, damping = PageRankParams::default().damping, max_iterations = PageRankParams::default().max_iterations, tolerance = PageRankParams::default().tolerance, limit))]
    #[allow(clippy::too_many_arguments)]
    fn page_rank(
        &self,
        py: Python<'_>,
        class_iri: &str,
        relationships: Vec<PyAnalysed>,
        damping: f64,
        max_iterations: usize,
        tolerance: f64,
        limit: usize,
    ) -> PyResult<PyPageRank> {
        let relationships = directed(relationships).map_err(raise)?;
        let params = PageRankParams {
            damping,
            max_iterations,
            tolerance,
        };
        let topology = &self.inner;
        in_parallel(py, || {
            let relationships: Vec<(&str, Direction)> = relationships
                .iter()
                .map(|(iri, direction)| (iri.as_str(), *direction))
                .collect();
            let rank = topology.page_rank(class_iri, &relationships, params, limit)?;
            let ranks = rank
                .ranks
                .into_iter()
                .map(|(key, score)| (key.to_owned(), score))
                .collect();
            Ok((ranks, rank.iterations, rank.error))
        })
    }

    /// Shortest paths by hop count from `source` to every member of
    /// `class_iri` it reaches over the edges of `relationships` between the
    /// class's members, each a relationship IRI (followed from domain to
    /// range) or `(iri, "out" | "in")`. Edges carry no weight. Returns a
    /// `(key, distance, parent)` per member reached, in the class's id order:
    /// `parent` is the member before it on a shortest path, the lowest-id one
    /// among equals, and `None` for the source. A source that is not a member
    /// reaches nothing. More than `limit` members reached raises
    /// `TopologyLimitExceeded`.
    #[pyo3(signature = (class_iri, relationships, source, *, limit))]
    fn shortest_paths(
        &self,
        py: Python<'_>,
        class_iri: &str,
        relationships: Vec<PyAnalysed>,
        source: &str,
        limit: usize,
    ) -> PyResult<Vec<(String, u32, Option<String>)>> {
        let relationships = directed(relationships).map_err(raise)?;
        let topology = &self.inner;
        py.detach(|| {
            let relationships: Vec<(&str, Direction)> = relationships
                .iter()
                .map(|(iri, direction)| (iri.as_str(), *direction))
                .collect();
            let reached = topology.shortest_paths(class_iri, &relationships, source, limit)?;
            Ok(reached
                .into_iter()
                .map(|r| (r.key.to_owned(), r.distance, r.parent.map(str::to_owned)))
                .collect())
        })
        .map_err(raise)
    }

    /// One shortest path by hop count from `source` to `target`, over the
    /// members and edges `shortest_paths` runs over: the keys along it, both
    /// ends included, or `None` when there is no path or either end is not a
    /// member. Among equal paths it is the one `shortest_paths` gives. It
    /// searches from both ends at once, so it usually reads far less than
    /// `shortest_paths`. A search that would read more than `max_visits`
    /// neighbours raises `TopologyLimitExceeded` (`None`: no budget).
    #[pyo3(signature = (class_iri, relationships, source, target, *, max_visits = None))]
    fn shortest_path(
        &self,
        py: Python<'_>,
        class_iri: &str,
        relationships: Vec<PyAnalysed>,
        source: &str,
        target: &str,
        max_visits: Option<usize>,
    ) -> PyResult<Option<Vec<String>>> {
        let relationships = directed(relationships).map_err(raise)?;
        let topology = &self.inner;
        py.detach(|| {
            let relationships: Vec<(&str, Direction)> = relationships
                .iter()
                .map(|(iri, direction)| (iri.as_str(), *direction))
                .collect();
            let path =
                topology.shortest_path(class_iri, &relationships, source, target, max_visits)?;
            Ok(path.map(|keys| keys.into_iter().map(str::to_owned).collect()))
        })
        .map_err(raise)
    }

    /// The weakly connected components of `class_iri`'s members over the
    /// edges of `relationships` (IRIs; direction does not matter) between
    /// them. Returns each component as its keys in id order, components in
    /// the order of their first member; a member no edge touches is a
    /// component of its own. More than `limit` members raises
    /// `TopologyLimitExceeded`.
    #[pyo3(signature = (class_iri, relationships, *, limit))]
    fn connected_components(
        &self,
        py: Python<'_>,
        class_iri: &str,
        relationships: Vec<String>,
        limit: usize,
    ) -> PyResult<Vec<Vec<String>>> {
        let topology = &self.inner;
        in_parallel(py, || {
            let relationships: Vec<&str> = relationships.iter().map(String::as_str).collect();
            topology
                .connected_components(class_iri, &relationships, limit)
                .map(|components| {
                    components
                        .into_iter()
                        .map(|keys| keys.into_iter().map(str::to_owned).collect())
                        .collect()
                })
        })
    }

    fn __repr__(&self) -> String {
        format!(
            "Topology(manifest_hash={:?}, as_of={:?}, relationships={})",
            self.inner.manifest_hash(),
            self.inner.as_of(),
            self.inner.relationships().len()
        )
    }
}

#[pymodule]
fn _core(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<PyTopologyBuilder>()?;
    m.add_class::<PyTopology>()?;
    // A debug build walks many times slower: a benchmark must be able to tell.
    m.add("DEBUG_BUILD", cfg!(debug_assertions))?;
    m.add("TopologyError", m.py().get_type::<TopologyError>())?;
    m.add(
        "TopologyLimitExceeded",
        m.py().get_type::<TopologyLimitExceeded>(),
    )?;
    Ok(())
}
