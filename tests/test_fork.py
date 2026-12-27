"""Building and analytics work in a process forked after the parent used them.

Their worker threads do not exist in a forked child, so a child that waited on
the parent's would wait for ever.
"""

from __future__ import annotations

import multiprocessing

import pytest

from ghost_graph import TopologyBuilder

if "fork" not in multiprocessing.get_all_start_methods():
    pytest.skip("this platform cannot fork", allow_module_level=True)

FORK = multiprocessing.get_context("fork")
A, P = "urn:t#A", "urn:t#p"


def build():
    b = TopologyBuilder("m", "t")
    b.add_class(A, "a", [f"a{i}" for i in range(100)])
    b.add_relationship(P, A, A, [(f"a{i}", f"a{i + 1}") for i in range(0, 98, 2)])
    return b.build()


INHERITED = build()
WORK = {
    "build": lambda: build().relationship_stats(P),
    "page_rank": lambda: INHERITED.page_rank(A, [P], limit=100),
    "connected_components": lambda: INHERITED.connected_components(A, [P], limit=100),
}


def answer_from_child(work, depth):
    """`work`'s answer from a process `depth` forks below this one."""
    receive, send = FORK.Pipe(duplex=False)

    def run():
        answer = work()
        # A child that has used its own threads can fork in turn.
        send.send(answer if depth == 1 else answer_from_child(work, depth - 1))

    child = FORK.Process(target=run)
    child.start()
    try:
        assert receive.poll(20 * depth), "the forked child hung"
        return receive.recv()
    finally:
        child.kill()
        child.join()


@pytest.mark.parametrize("depth", [1, 2])
@pytest.mark.parametrize("name", WORK)
def test_a_forked_child_gets_the_parents_answer(name, depth):
    here = WORK[name]()
    assert answer_from_child(WORK[name], depth) == here
    # The parent's threads still work after the fork.
    assert WORK[name]() == here
