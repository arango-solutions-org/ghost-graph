"""Type stubs for the Rust extension (src/python.rs)."""

from collections.abc import Sequence

DEBUG_BUILD: bool

class TopologyError(ValueError): ...
class TopologyLimitExceeded(TopologyError): ...

class TopologyBuilder:
    def __init__(self, manifest_hash: str, as_of: str) -> None: ...
    def add_class(self, iri: str, key_space: str, keys: Sequence[str]) -> None: ...
    def add_subclass(self, subclass: str, superclass: str) -> None: ...
    def add_relationship(
        self, iri: str, domain: str, range: str, pairs: Sequence[tuple[str, str]]
    ) -> None: ...
    def extend_relationship(self, iri: str, pairs: Sequence[tuple[str, str]]) -> None: ...
    def build(self) -> Topology: ...

class Topology:
    @property
    def manifest_hash(self) -> str: ...
    @property
    def as_of(self) -> str: ...
    @property
    def approx_bytes(self) -> int: ...
    def relationships(self) -> list[str]: ...
    def class_size(self, class_iri: str) -> int: ...
    def key_space_size(self, key_space: str) -> int: ...
    def relationship_stats(self, relationship_iri: str) -> dict[str, int]: ...
    def expand(
        self,
        start_class: str,
        start_keys: Sequence[str] | None,
        steps: Sequence[
            tuple[str, str, str | None] | tuple[str, str, str | None, Sequence[str] | None]
        ],
        limit: int,
        *,
        max_visits: int | None = None,
    ) -> list[list[str]]: ...
    def expand_columns(
        self,
        start_class: str,
        start_keys: Sequence[str] | None,
        steps: Sequence[
            tuple[str, str, str | None] | tuple[str, str, str | None, Sequence[str] | None]
        ],
        limit: int,
        *,
        max_visits: int | None = None,
    ) -> list[list[str]]: ...
    def reachable(
        self,
        start_class: str,
        start_keys: Sequence[str] | None,
        relationship: str,
        *,
        direction: str = "out",
        min_hops: int = 1,
        target_class: str | None = None,
        target_keys: Sequence[str] | None = None,
        limit: int,
        max_visits: int | None = None,
    ) -> list[tuple[str, str]]: ...
    def page_rank(
        self,
        class_iri: str,
        relationships: Sequence[str | tuple[str, str]],
        *,
        damping: float = 0.85,
        max_iterations: int = 20,
        tolerance: float = 1e-4,
        limit: int,
    ) -> tuple[list[tuple[str, float]], int, float]: ...
    def shortest_paths(
        self,
        class_iri: str,
        relationships: Sequence[str | tuple[str, str]],
        source: str,
        *,
        limit: int,
    ) -> list[tuple[str, int, str | None]]: ...
    def shortest_path(
        self,
        class_iri: str,
        relationships: Sequence[str | tuple[str, str]],
        source: str,
        target: str,
        *,
        max_visits: int | None = None,
    ) -> list[str] | None: ...
    def connected_components(
        self, class_iri: str, relationships: Sequence[str], *, limit: int
    ) -> list[list[str]]: ...
