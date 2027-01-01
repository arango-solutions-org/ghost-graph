"""The Python surface of ghost_graph, end to end through the extension.

The Rust unit tests (src/tests.rs) cover walk semantics in depth; these check
that the bindings carry them faithfully: arguments, return shapes, refusals.
"""

from __future__ import annotations

import pickle
import threading

import pytest

from ghost_graph import Topology, TopologyBuilder, TopologyError, TopologyLimitExceeded

ACCOUNT = "urn:c#Account"
PREMIUM = "urn:c#PremiumAccount"
CONTACT = "urn:c#Contact"
CONTACTS = "urn:c#contactsToAccounts"
PARENT = "urn:c#parentAccount"


@pytest.fixture
def crm() -> Topology:
    b = TopologyBuilder("sha256:test", "2026-10-22T00:00:00Z")
    b.add_class(ACCOUNT, "account", ["a1", "a2"])
    b.add_class(PREMIUM, "account", ["a3"])
    b.add_subclass(PREMIUM, ACCOUNT)
    b.add_class(CONTACT, "contact", ["c1", "c2", "c3"])
    b.add_relationship(
        CONTACTS, CONTACT, ACCOUNT,
        [("c1", "a1"), ("c1", "a1"), ("c2", "a1"), ("c3", "a3"), ("c3", "a9")],
    )
    b.add_relationship(PARENT, ACCOUNT, ACCOUNT, [("a1", "a2"), ("a2", "a3"), ("a3", "a1")])
    return b.build()


def test_snapshot_metadata(crm):
    assert crm.manifest_hash == "sha256:test"
    assert crm.as_of == "2026-10-22T00:00:00Z"
    assert crm.relationships() == [CONTACTS, PARENT]
    assert crm.approx_bytes > 0
    assert "sha256:test" in repr(crm)


def test_class_and_key_space_sizes(crm):
    assert crm.class_size(ACCOUNT) == 3
    assert crm.key_space_size("account") == 3


def test_expand_returns_one_row_per_path(crm):
    got = crm.expand(
        CONTACT, ["c1", "c2", "c3"], [(CONTACTS, "out", None), (PARENT, "out", None)], 100
    )
    assert got == [["c1", "a1", "a2"], ["c2", "a1", "a2"], ["c3", "a3", "a1"]]


def test_expand_inverse_and_target_class(crm):
    assert crm.expand(ACCOUNT, ["a1"], [(CONTACTS, "in", None)], 100) == [["a1", "c1"], ["a1", "c2"]]
    assert crm.expand(CONTACT, ["c1", "c3"], [(CONTACTS, "out", PREMIUM)], 100) == [["c3", "a3"]]


def test_reachable_plus_and_star(crm):
    assert crm.reachable(ACCOUNT, ["a1"], PARENT, limit=100) == [
        ("a1", "a2"), ("a1", "a3"), ("a1", "a1"),
    ]
    assert crm.reachable(ACCOUNT, ["a1"], PARENT, min_hops=0, limit=100)[0] == ("a1", "a1")
    assert crm.reachable(
        ACCOUNT, ["a1"], PARENT, direction="in", target_class=PREMIUM, limit=100
    ) == [("a1", "a3")]


def test_none_starts_from_every_member(crm):
    assert crm.expand(ACCOUNT, None, [], 100) == [["a1"], ["a2"], ["a3"]]
    assert crm.expand(CONTACT, [], [(CONTACTS, "out", None)], 100) == []
    assert crm.reachable(PREMIUM, None, PARENT, limit=100) == [
        ("a3", "a1"), ("a3", "a2"), ("a3", "a3"),
    ]


def test_target_keys_narrow_where_a_walk_lands(crm):
    assert crm.expand(CONTACT, None, [(CONTACTS, "out", None, ["a3"])], 100) == [["c3", "a3"]]
    # A four-tuple with None is the same as a three-tuple; both mix in one walk.
    assert crm.expand(
        CONTACT, ["c1"], [(CONTACTS, "out", None, None), (PARENT, "out", None)], 100
    ) == [["c1", "a1", "a2"]]
    assert crm.reachable(ACCOUNT, ["a1"], PARENT, target_keys=["a3"], limit=100) == [("a1", "a3")]


def test_a_bare_string_is_not_a_list_of_keys(crm):
    with pytest.raises(TypeError):
        crm.expand(ACCOUNT, "a1", [], 100)
    with pytest.raises(TypeError):
        crm.expand(CONTACT, None, [(CONTACTS, "out", None, "a3")], 100)
    with pytest.raises(TypeError):
        crm.reachable(ACCOUNT, ["a1"], PARENT, target_keys="a3", limit=100)


def test_stats_count_dangling_and_duplicates(crm):
    stats = crm.relationship_stats(CONTACTS)
    assert stats["edges"] == 3
    assert stats["dangling_dropped"] == 1
    assert stats["duplicates_dropped"] == 1


def test_over_the_limit_raises_the_limit_subclass(crm):
    with pytest.raises(TopologyLimitExceeded, match="refused, not truncated"):
        crm.expand(CONTACT, ["c1", "c2", "c3"], [(CONTACTS, "out", None)], 2)
    assert issubclass(TopologyLimitExceeded, TopologyError)
    assert issubclass(TopologyError, ValueError)


@pytest.mark.parametrize(
    "call, message",
    [
        (lambda t: t.class_size("urn:c#Nope"), "is not registered"),
        (lambda t: t.expand(CONTACT, ["c1"], [(CONTACTS, "sideways", None)], 10), "direction"),
        (lambda t: t.expand(ACCOUNT, ["a1"], [(CONTACTS, "out", None)], 10), "key space"),
        (lambda t: t.reachable(CONTACT, ["c1"], CONTACTS, limit=10), "transitive"),
        (lambda t: t.reachable(ACCOUNT, ["a1"], PARENT, min_hops=2, limit=10), "min_hops"),
    ],
)
def test_refusals_raise_topology_error(crm, call, message):
    with pytest.raises(TopologyError, match=message):
        call(crm)


def test_a_builder_builds_once():
    b = TopologyBuilder("h", "t")
    b.add_class(ACCOUNT, "account", ["a1"])
    b.build()
    with pytest.raises(TopologyError, match="already been built"):
        b.build()
    with pytest.raises(TopologyError, match="already been built"):
        b.add_class(PREMIUM, "account", ["a2"])


def test_builder_refuses_bad_input():
    with pytest.raises(TopologyError, match="must not be empty"):
        TopologyBuilder("", "t")
    b = TopologyBuilder("h", "t")
    with pytest.raises(TopologyError, match="is not registered"):
        b.add_relationship(PARENT, ACCOUNT, ACCOUNT, [])
    with pytest.raises(TypeError):
        b.add_class(ACCOUNT, "account", "a1")  # a str is not a list of keys


def test_walks_run_concurrently_from_threads(crm):
    results: list[list[list[str]]] = []
    lock = threading.Lock()

    def walk() -> None:
        got = crm.expand(CONTACT, ["c1", "c2", "c3"], [(CONTACTS, "out", None)], 100)
        with lock:
            results.append(got)

    threads = [threading.Thread(target=walk) for _ in range(8)]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    assert len(results) == 8
    assert all(r == results[0] for r in results)


def test_a_relationship_can_be_added_in_batches():
    b = TopologyBuilder("sha256:abc", "2026-10-29T00:00:00Z")
    b.add_class(ACCOUNT, "account", ["a1", "a2", "a3"])
    b.add_relationship(PARENT, ACCOUNT, ACCOUNT, [("a1", "a2")])
    b.extend_relationship(PARENT, [("a1", "a2"), ("a2", "a3"), ("a3", "gone")])
    t = b.build()
    stats = t.relationship_stats(PARENT)
    assert (stats["edges"], stats["dangling_dropped"], stats["duplicates_dropped"]) == (2, 1, 1)
    assert t.expand(ACCOUNT, None, [(PARENT, "out", None)], limit=10) == [
        ["a1", "a2"],
        ["a2", "a3"],
    ]


def test_extending_a_relationship_never_added_raises():
    b = TopologyBuilder("sha256:abc", "2026-10-29T00:00:00Z")
    b.add_class(ACCOUNT, "account", ["a1"])
    with pytest.raises(TopologyError, match="not registered"):
        b.extend_relationship(PARENT, [("a1", "a1")])


def test_the_build_profile_is_visible():
    import ghost_graph

    assert isinstance(ghost_graph.DEBUG_BUILD, bool)


def test_expand_columns_is_expand_transposed(crm):
    steps = [(CONTACTS, "out", None), (PARENT, "out", None)]
    rows = crm.expand(CONTACT, None, steps, limit=100)
    columns = crm.expand_columns(CONTACT, None, steps, limit=100)
    assert len(columns) == 3
    assert [list(row) for row in zip(*columns)] == rows
    assert crm.expand_columns(CONTACT, [], steps, limit=100) == [[], [], []]
    with pytest.raises(TopologyLimitExceeded):
        crm.expand_columns(CONTACT, None, steps[:1], limit=1)


def test_a_key_repeated_by_fan_out_is_one_string(crm):
    # a1 has two contacts, so a1 heads two paths: one str, not one per path.
    columns = crm.expand_columns(ACCOUNT, ["a1"], [(CONTACTS, "in", None)], limit=10)
    assert columns == [["a1", "a1"], ["c1", "c2"]]
    assert columns[0][0] is columns[0][1]


def test_a_class_after_the_first_relationship_raises():
    b = TopologyBuilder("h", "t")
    b.add_class(ACCOUNT, "account", ["a1"])
    b.add_relationship(PARENT, ACCOUNT, ACCOUNT, [])
    with pytest.raises(TopologyError, match="before the first relationship"):
        b.add_class(CONTACT, "contact", ["c1"])


def test_streaming_pairs_lets_other_threads_run():
    # extend_relationship releases the GIL: a Python thread keeps counting
    # while a large batch is resolved and compacted.
    keys = [f"a{i}" for i in range(1500)]
    pairs = [(s, o) for s in keys for o in keys[:1000]]
    b = TopologyBuilder("h", "t")
    b.add_class(ACCOUNT, "account", keys)
    b.add_relationship(PARENT, ACCOUNT, ACCOUNT, [])
    ticks = 0
    done = threading.Event()

    def count():
        nonlocal ticks
        while not done.is_set():
            ticks += 1

    counter = threading.Thread(target=count)
    counter.start()
    before = ticks
    b.extend_relationship(PARENT, pairs)
    during = ticks - before
    done.set()
    counter.join()
    assert during > 0
    assert b.build().relationship_stats(PARENT)["edges"] == len(pairs)


def test_max_visits_boundary_on_expand(crm):
    # Six neighbours read over two hops: a budget of six walks, five refuses.
    steps = [(CONTACTS, "out", None), (PARENT, "out", None)]
    rows = crm.expand(CONTACT, None, steps, 100)
    assert crm.expand(CONTACT, None, steps, 100, max_visits=6) == rows
    assert crm.expand(CONTACT, None, steps, 100, max_visits=None) == rows
    with pytest.raises(TopologyLimitExceeded, match="max_visits"):
        crm.expand(CONTACT, None, steps, 100, max_visits=5)
    assert crm.expand_columns(CONTACT, None, steps, 100, max_visits=6) == [
        list(column) for column in zip(*rows)
    ]
    with pytest.raises(TopologyLimitExceeded, match="refused, not truncated"):
        crm.expand_columns(CONTACT, None, steps, 100, max_visits=5)


def test_max_visits_boundary_on_reachable(crm):
    # `+` from a1 round the three-cycle visits a1, a2, a3, then a1 again.
    pairs = crm.reachable(ACCOUNT, ["a1"], PARENT, limit=100)
    assert crm.reachable(ACCOUNT, ["a1"], PARENT, limit=100, max_visits=4) == pairs
    with pytest.raises(TopologyLimitExceeded, match="max_visits"):
        crm.reachable(ACCOUNT, ["a1"], PARENT, limit=100, max_visits=3)


def test_max_visits_is_keyword_only(crm):
    with pytest.raises(TypeError):
        crm.expand(CONTACT, None, [(CONTACTS, "out", None)], 100, 6)
    with pytest.raises(TypeError):
        crm.expand_columns(CONTACT, None, [(CONTACTS, "out", None)], 100, 6)
    with pytest.raises(OverflowError):
        crm.expand(CONTACT, None, [(CONTACTS, "out", None)], 100, max_visits=-1)


def _chain(length: int) -> Topology:
    keys = [f"a{i}" for i in range(length)]
    b = TopologyBuilder("h", "t")
    b.add_class(ACCOUNT, "account", keys)
    b.add_relationship(PARENT, ACCOUNT, ACCOUNT, list(zip(keys, keys[1:])))
    return b.build()


def _ticks_during(walk) -> int:
    """How often a Python thread ran while `walk` did: more than none only
    if the walk released the GIL."""
    ticks = 0
    done = threading.Event()

    def count():
        nonlocal ticks
        while not done.is_set():
            ticks += 1

    counter = threading.Thread(target=count)
    counter.start()
    try:
        before = ticks
        walk()
        return ticks - before
    finally:
        done.set()
        counter.join()


def test_a_walk_with_a_budget_still_releases_the_gil():
    # Searches from the first 200 links of a 100,000-link chain, landing only
    # on its end: millions of visits for 200 pairs.
    length = 100_000
    chain = _chain(length)
    starts = [f"a{i}" for i in range(200)]
    end = [f"a{length - 1}"]
    visits = sum(length - i for i in range(200))
    got: list = []

    def walk():
        got.extend(chain.reachable(
            ACCOUNT, starts, PARENT, target_keys=end, limit=1000, max_visits=visits
        ))

    assert _ticks_during(walk) > 0
    assert len(got) == 200

    def refused():
        with pytest.raises(TopologyLimitExceeded):
            chain.reachable(
                ACCOUNT, starts, PARENT, target_keys=end, limit=1000, max_visits=visits - 1
            )

    assert _ticks_during(refused) > 0


# Analytics: PageRank and weakly connected components (src/analytics.rs).


def _accounts(n: int, edges: list[tuple[int, int]]) -> Topology:
    """One class of n accounts, a{i} with id i, and parentAccount over them."""
    keys = [f"a{i}" for i in range(n)]
    b = TopologyBuilder("h", "t")
    b.add_class(ACCOUNT, "account", keys)
    b.add_relationship(PARENT, ACCOUNT, ACCOUNT, [(keys[s], keys[o]) for s, o in edges])
    return b.build()


def _reference_page_rank(n: int, edges: list[tuple[int, int]], damping: float = 0.85) -> list[float]:
    """The usual PageRank (networkx's) by power iteration to convergence: a
    node with no out-edge shares its score with every node."""
    edges = sorted(set(edges))
    out = [0] * n
    for u, _ in edges:
        out[u] += 1
    x = [1.0 / n] * n
    for _ in range(2000):
        dangling = sum(x[u] for u in range(n) if out[u] == 0)
        nxt = [(1.0 - damping) / n + damping * dangling / n] * n
        for u, v in edges:
            nxt[v] += damping * x[u] / out[u]
        x = nxt
    return x


# Every node has an out-edge, a1 a self-loop.
WEB = [(0, 1), (0, 2), (1, 1), (1, 2), (2, 0), (3, 2), (3, 4), (4, 3)]
CONVERGED = {"max_iterations": 500, "tolerance": 0.0}


def test_page_rank_matches_the_reference(crm):
    t = _accounts(5, WEB)
    ranks, iterations, error = t.page_rank(ACCOUNT, [PARENT], **CONVERGED, limit=10)
    assert [key for key, _ in ranks] == ["a0", "a1", "a2", "a3", "a4"]
    assert [score for _, score in ranks] == pytest.approx(_reference_page_rank(5, WEB), rel=1e-4)
    assert sum(score for _, score in ranks) == pytest.approx(1.0, abs=1e-4)
    assert iterations == 500
    assert error >= 0.0
    # The three-cycle in the CRM fixture is uniform.
    ranks, _, _ = crm.page_rank(ACCOUNT, [(PARENT, "out")], **CONVERGED, limit=10)
    assert [score for _, score in ranks] == pytest.approx([1 / 3] * 3, rel=1e-5)


# networkx 3.6.1's PageRank of WEB (alpha 0.85, tol 1e-14), computed once:
# ghost-graph does not depend on networkx, or on the numpy and scipy it needs.
NETWORKX_WEB = [
    0.28443677687368285,
    0.26240979160228733,
    0.29933738455728476,
    0.08688845401174783,
    0.06692759295499745,
]


# a2, a4 and a5 have no out-edge (a5 no edge at all), so their rank is shared
# with every node; networkx 3.6.1's PageRank (alpha 0.85, tol 1e-14).
DANGLING = [(0, 1), (0, 2), (1, 2), (3, 0), (3, 4), (1, 3)]
NETWORKX_DANGLING = [
    0.16666666666666666,
    0.16666666666666666,
    0.2375,
    0.16666666666666666,
    0.16666666666666666,
    0.09583333333333333,
]


def test_page_rank_agrees_with_networkx():
    ranks, _, _ = _accounts(5, WEB).page_rank(ACCOUNT, [PARENT], **CONVERGED, limit=10)
    assert [score for _, score in ranks] == pytest.approx(NETWORKX_WEB, rel=1e-9)
    assert _reference_page_rank(5, WEB) == pytest.approx(NETWORKX_WEB, rel=1e-9)


def test_page_rank_agrees_with_networkx_where_a_node_has_no_out_edge():
    ranks, _, _ = _accounts(6, DANGLING).page_rank(ACCOUNT, [PARENT], **CONVERGED, limit=10)
    assert [score for _, score in ranks] == pytest.approx(NETWORKX_DANGLING, rel=1e-9)
    assert sum(score for _, score in ranks) == pytest.approx(1.0, abs=1e-12)
    assert _reference_page_rank(6, DANGLING) == pytest.approx(NETWORKX_DANGLING, rel=1e-9)


def test_page_rank_repeats_exactly():
    # Large enough that a parallel implementation would split the work and
    # could change its scores run to run.
    n = 20_000
    edges = [(i, (i * 7919 + 1) % n) for i in range(0, n, 2)] + [(i, (i + 1) % n) for i in range(n // 3)]
    t = _accounts(n, edges)
    runs = [t.page_rank(ACCOUNT, [PARENT], max_iterations=50, limit=n) for _ in range(3)]
    assert runs[0] == runs[1] == runs[2]
    top = sorted(runs[0][0], key=lambda r: (-r[1], r[0]))[:10]
    assert top == sorted(runs[2][0], key=lambda r: (-r[1], r[0]))[:10]


def test_page_rank_parameters_and_direction():
    t = _accounts(2, [(0, 1)])
    # a0 -> a1, and a1, with no out-edge, shares its rank with both:
    # x0 = 0.075 + 0.425 x1 and x0 + x1 = 1 (networkx agrees).
    x0 = 0.5 / 1.425
    ranks, _, _ = t.page_rank(ACCOUNT, [PARENT], **CONVERGED, limit=10)
    assert ranks == [("a0", pytest.approx(x0, rel=1e-12)), ("a1", pytest.approx(1 - x0, rel=1e-12))]
    assert x0 == pytest.approx(0.3508771929824535, rel=1e-12)
    ranks, _, _ = t.page_rank(ACCOUNT, [(PARENT, "in")], **CONVERGED, limit=10)
    assert [s for _, s in ranks] == pytest.approx([1 - x0, x0], rel=1e-12)
    # damping 0.5: x0 = 0.25 + 0.25 x1, so x0 = 0.4.
    ranks, _, _ = t.page_rank(ACCOUNT, [PARENT], damping=0.5, **CONVERGED, limit=10)
    assert [s for _, s in ranks] == pytest.approx([0.4, 0.6], rel=1e-12)
    _, iterations, error = t.page_rank(ACCOUNT, [PARENT], max_iterations=1, limit=10)
    assert iterations == 1 and error > 1e-4
    _, iterations, error = t.page_rank(ACCOUNT, [PARENT], limit=10)
    assert iterations < 20 and error < 1e-4


def test_connected_components_on_a_disconnected_graph():
    # a0 -> a1 -> a2 -> a0; a4 -> a3; a5 alone; a6 -> a6.
    t = _accounts(7, [(0, 1), (1, 2), (2, 0), (4, 3), (6, 6)])
    assert t.connected_components(ACCOUNT, [PARENT], limit=7) == [
        ["a0", "a1", "a2"], ["a3", "a4"], ["a5"], ["a6"],
    ]


def test_analytics_over_an_empty_class_and_a_self_loop():
    b = TopologyBuilder("h", "t")
    b.add_class(ACCOUNT, "account", ["a1"])
    b.add_class(PREMIUM, "account", [])
    b.add_relationship(PARENT, ACCOUNT, ACCOUNT, [("a1", "a1")])
    t = b.build()
    assert t.page_rank(PREMIUM, [PARENT], limit=0) == ([], 0, 0.0)
    assert t.connected_components(PREMIUM, [PARENT], limit=0) == []
    # One member with a self-loop keeps it: x = 0.15 + 0.85 x.
    ranks, _, _ = t.page_rank(ACCOUNT, [PARENT], **CONVERGED, limit=1)
    assert ranks == [("a1", pytest.approx(1.0, rel=1e-4))]
    assert t.connected_components(ACCOUNT, [PARENT], limit=1) == [["a1"]]


def test_shortest_paths_count_hops_and_name_a_predecessor(crm):
    # a0 -> a2 and a0 -> a1 both reach a3; a3 -> a4; a5 is not reached.
    t = _accounts(6, [(0, 2), (0, 1), (2, 3), (1, 3), (3, 4), (4, 0)])
    assert t.shortest_paths(ACCOUNT, [PARENT], "a0", limit=10) == [
        ("a0", 0, None),
        ("a1", 1, "a0"),
        ("a2", 1, "a0"),
        ("a3", 2, "a1"),
        ("a4", 3, "a3"),
    ]
    assert t.shortest_paths(ACCOUNT, [(PARENT, "in")], "a4", limit=10)[0] == ("a0", 3, "a1")
    assert t.shortest_paths(ACCOUNT, [PARENT], "nope", limit=10) == []
    with pytest.raises(TopologyLimitExceeded):
        t.shortest_paths(ACCOUNT, [PARENT], "a0", limit=4)
    with pytest.raises(TopologyError, match="key space"):
        crm.shortest_paths(CONTACT, [CONTACTS], "c1", limit=10)
    with pytest.raises(TypeError):
        t.shortest_paths(ACCOUNT, [PARENT], "a0", 10)  # limit is keyword-only


def test_a_shortest_path_is_its_keys_or_none(crm):
    t = _accounts(6, [(0, 2), (0, 1), (2, 3), (1, 3), (3, 4), (4, 0)])
    assert t.shortest_path(ACCOUNT, [PARENT], "a0", "a4") == ["a0", "a1", "a3", "a4"]
    assert t.shortest_path(ACCOUNT, [(PARENT, "in")], "a4", "a0") == ["a4", "a3", "a1", "a0"]
    assert t.shortest_path(ACCOUNT, [PARENT], "a0", "a0") == ["a0"]
    assert t.shortest_path(ACCOUNT, [PARENT], "a0", "a5") is None
    assert t.shortest_path(ACCOUNT, [PARENT], "a0", "nope") is None
    with pytest.raises(TopologyLimitExceeded, match="max_visits"):
        t.shortest_path(ACCOUNT, [PARENT], "a0", "a4", max_visits=1)
    with pytest.raises(TopologyError, match="key space"):
        crm.shortest_path(CONTACT, [CONTACTS], "c1", "c2")
    with pytest.raises(TypeError):
        t.shortest_path(ACCOUNT, [PARENT], "a0", "a4", 10)  # max_visits is keyword-only


def test_analytics_refuse_over_the_limit(crm):
    with pytest.raises(TopologyLimitExceeded, match="refused, not truncated"):
        crm.page_rank(ACCOUNT, [PARENT], limit=2)
    with pytest.raises(TopologyLimitExceeded):
        crm.connected_components(ACCOUNT, [PARENT], limit=2)
    assert len(crm.connected_components(ACCOUNT, [PARENT], limit=3)) == 1


@pytest.mark.parametrize(
    "call, message",
    [
        (lambda t: t.page_rank(CONTACT, [CONTACTS], limit=10), "key space"),
        (lambda t: t.connected_components(ACCOUNT, [PARENT, CONTACTS], limit=10), "key space"),
        (lambda t: t.page_rank(ACCOUNT, [], limit=10), "at least one relationship"),
        (lambda t: t.page_rank(ACCOUNT, [(PARENT, "both")], limit=10), "direction"),
        (lambda t: t.page_rank(ACCOUNT, [PARENT], damping=1.0, limit=10), "damping"),
        (lambda t: t.page_rank(ACCOUNT, [PARENT], max_iterations=0, limit=10), "max_iterations"),
        (lambda t: t.page_rank(ACCOUNT, [PARENT], tolerance=float("nan"), limit=10), "tolerance"),
        (lambda t: t.connected_components(ACCOUNT, ["urn:c#nope"], limit=10), "is not registered"),
    ],
)
def test_malformed_analytics_raise_topology_error(crm, call, message):
    with pytest.raises(TopologyError, match=message) as raised:
        call(crm)
    assert not isinstance(raised.value, TopologyLimitExceeded)


def test_analytics_arguments_are_checked(crm):
    with pytest.raises(TypeError):
        crm.page_rank(ACCOUNT, PARENT, limit=10)  # a str is not a list of relationships
    with pytest.raises(TypeError):
        crm.connected_components(ACCOUNT, [(PARENT, "out")], limit=10)
    with pytest.raises(TypeError):
        crm.page_rank(ACCOUNT, [PARENT], 0.85, limit=10)  # parameters are keyword-only


def _ticks_during(work) -> int:
    """How often a Python thread ran while `work` did: more than none only if
    `work` released the GIL."""
    ticks = 0
    done = threading.Event()

    def count():
        nonlocal ticks
        while not done.is_set():
            ticks += 1

    counter = threading.Thread(target=count)
    counter.start()
    try:
        before = ticks
        work()
        return ticks - before
    finally:
        done.set()
        counter.join()


def test_analytics_release_the_gil():
    n = 200_000
    t = _accounts(n, [(i, (i * 7 + 1) % n) for i in range(n)] + [(i, (i + 1) % n) for i in range(n)])
    got: dict = {}

    def rank():
        got["ranks"] = t.page_rank(ACCOUNT, [PARENT], max_iterations=50, tolerance=0.0, limit=n)

    def components():
        got["components"] = t.connected_components(ACCOUNT, [PARENT], limit=n)

    assert _ticks_during(rank) > 0
    assert _ticks_during(components) > 0
    assert len(got["ranks"][0]) == n
    assert got["components"] == [[f"a{i}" for i in range(n)]]


@pytest.mark.parametrize("error", [TopologyError, TopologyLimitExceeded])
def test_exceptions_pickle(error):
    """A process pool sends a worker's exception back pickled."""
    back = pickle.loads(pickle.dumps(error("why")))
    assert type(back) is error
    assert back.args == ("why",)
