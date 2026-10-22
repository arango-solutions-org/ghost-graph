//! Python bindings: `arango_topology._core`, re-exported by `arango_topology`.
//!
//! Walks release the GIL, so several engine threads can walk one topology at
//! once. Every refusal raises `TopologyError` (a `ValueError`); a walk over its
//! limit raises the subclass `TopologyLimitExceeded`, so a caller can tell "too
//! big to answer here" from "asked wrongly".

use std::collections::HashMap;

use pyo3::create_exception;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;

use crate::{Direction, Step, Topology, TopologyBuilder};

create_exception!(_core, TopologyError, PyValueError);
create_exception!(_core, TopologyLimitExceeded, TopologyError);

fn raise(err: crate::TopologyError) -> PyErr {
    match err {
        crate::TopologyError::LimitExceeded { .. } => {
            TopologyLimitExceeded::new_err(err.to_string())
        }
        _ => TopologyError::new_err(err.to_string()),
    }
}

/// Build a topology: `add_class` for every class first, then `add_subclass`,
/// then `add_relationship`, then `build()` once.
#[pyclass(name = "TopologyBuilder", module = "arango_topology._core")]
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

    fn add_class(&mut self, iri: &str, key_space: &str, keys: Vec<String>) -> PyResult<()> {
        self.builder()?
            .add_class(iri, key_space, keys.iter().map(String::as_str))
            .map_err(raise)
    }

    fn add_subclass(&mut self, subclass: &str, superclass: &str) -> PyResult<()> {
        self.builder()?
            .add_subclass(subclass, superclass)
            .map_err(raise)
    }

    fn add_relationship(
        &mut self,
        iri: &str,
        domain: &str,
        range: &str,
        pairs: Vec<(String, String)>,
    ) -> PyResult<()> {
        self.builder()?
            .add_relationship(
                iri,
                domain,
                range,
                pairs.iter().map(|(s, o)| (s.as_str(), o.as_str())),
            )
            .map_err(raise)
    }

    fn build(&mut self, py: Python<'_>) -> PyResult<PyTopology> {
        let builder = self
            .inner
            .take()
            .ok_or_else(|| TopologyError::new_err("this builder has already been built"))?;
        let topology = py.detach(move || builder.build()).map_err(raise)?;
        Ok(PyTopology { inner: topology })
    }
}

/// A built topology. Immutable: rebuild to change it.
#[pyclass(name = "Topology", module = "arango_topology._core", frozen)]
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

    /// A chain of fixed hops. `steps` is a list of
    /// `(relationship_iri, "out" | "in", target_class_iri | None)`. Returns one
    /// tuple per path: the start key, then the key reached at each hop.
    fn expand(
        &self,
        py: Python<'_>,
        start_class: &str,
        start_keys: Vec<String>,
        steps: Vec<(String, String, Option<String>)>,
        limit: usize,
    ) -> PyResult<Vec<Vec<String>>> {
        let steps = steps
            .into_iter()
            .map(|(relationship, direction, target_class)| {
                Ok(Step {
                    relationship,
                    direction: Direction::parse(&direction)?,
                    target_class,
                })
            })
            .collect::<crate::Result<Vec<Step>>>()
            .map_err(raise)?;
        let topology = &self.inner;
        py.detach(|| topology.expand(start_class, &start_keys, &steps, limit))
            .map_err(raise)
    }

    /// The property path `relationship+` (`min_hops=1`) or `relationship*`
    /// (`min_hops=0`), as distinct `(start, end)` pairs.
    #[pyo3(signature = (start_class, start_keys, relationship, *, direction = "out", min_hops = 1, target_class = None, limit))]
    #[allow(clippy::too_many_arguments)]
    fn reachable(
        &self,
        py: Python<'_>,
        start_class: &str,
        start_keys: Vec<String>,
        relationship: &str,
        direction: &str,
        min_hops: u8,
        target_class: Option<&str>,
        limit: usize,
    ) -> PyResult<Vec<(String, String)>> {
        let direction = Direction::parse(direction).map_err(raise)?;
        let topology = &self.inner;
        py.detach(|| {
            topology.reachable(
                start_class,
                &start_keys,
                relationship,
                direction,
                min_hops,
                target_class,
                limit,
            )
        })
        .map_err(raise)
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
    m.add("TopologyError", m.py().get_type::<TopologyError>())?;
    m.add(
        "TopologyLimitExceeded",
        m.py().get_type::<TopologyLimitExceeded>(),
    )?;
    Ok(())
}
