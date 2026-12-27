"""The type stubs describe the extension as built: names, arguments, defaults."""

from __future__ import annotations

import ast
import inspect
from pathlib import Path

import pytest

import ghost_graph
from ghost_graph import TopologyBuilder, _core

STUB = Path(__file__).resolve().parent.parent / "python" / "ghost_graph" / "_core.pyi"
TREE = ast.parse(STUB.read_text("utf-8"))
CLASSES = {node.name: node for node in TREE.body if isinstance(node, ast.ClassDef)}
CONSTANTS = {node.target.id for node in TREE.body if isinstance(node, ast.AnnAssign)}


def methods(name: str) -> dict[str, ast.FunctionDef]:
    return {node.name: node for node in CLASSES[name].body if isinstance(node, ast.FunctionDef)}


def arguments(function: ast.FunctionDef) -> list[tuple[str, bool, object]]:
    """(name, keyword-only, default) of each argument but `self`."""
    a = function.args
    assert not (a.vararg or a.kwarg or a.posonlyargs), function.name
    absent = [inspect.Parameter.empty] * (len(a.args) - len(a.defaults))
    positional = zip(a.args, absent + a.defaults, strict=True)
    keyword = zip(a.kwonlyargs, (d or inspect.Parameter.empty for d in a.kw_defaults), strict=True)
    return [
        (arg.arg, only, ast.literal_eval(d) if isinstance(d, ast.AST) else d)
        for only, group in ((False, positional), (True, keyword))
        for arg, d in group
        if arg.arg != "self"
    ]


def test_the_same_names_are_in_both():
    public = {name for name in vars(_core) if not name.startswith("_")}
    assert public == CLASSES.keys() | CONSTANTS == set(ghost_graph.__all__)
    for name in CLASSES:
        members = {m for m in vars(getattr(_core, name)) if not m.startswith("_")}
        assert members == methods(name).keys() - {"__init__"}, name


@pytest.mark.parametrize(
    "name, method", [(name, method) for name in CLASSES for method in methods(name)]
)
def test_a_method_takes_what_its_stub_says(name, method):
    built, stub = getattr(_core, name), methods(name)[method]
    is_property = any(ast.unparse(d) == "property" for d in stub.decorator_list)
    member = built if method == "__init__" else getattr(built, method)
    assert callable(member) != is_property
    if is_property:
        return
    taken = [
        (p.name, p.kind is p.KEYWORD_ONLY, p.default)
        for p in inspect.signature(member).parameters.values()
        if p.name != "self"
    ]
    stated = arguments(stub)
    # A default the extension computes reads as `...`; the next test covers those.
    for i, (argument, only, default) in enumerate(taken):
        if default is ...:
            assert (name, method) == ("Topology", "page_rank")
            taken[i] = (argument, only, stated[i][2])
    assert taken == stated


def test_page_rank_defaults_are_the_stubs():
    stated = {
        name: default
        for name, _, default in arguments(methods("Topology")["page_rank"])
        if default is not inspect.Parameter.empty
    }
    b = TopologyBuilder("m", "t")
    b.add_class("A", "a", [f"a{i}" for i in range(20)])
    # A long cycle settles slowly, so it stops at max_iterations; the other
    # graph settles in 14 iterations, so it stops at the tolerance.
    b.add_relationship("slow", "A", "A", [(f"a{i}", f"a{max(1, (i + 1) % 20)}") for i in range(20)])
    b.add_relationship(
        "fast", "A", "A", [(f"a{i}", f"a{j}") for i in range(20) for j in (i // 2, (i + 7) % 20)]
    )
    t = b.build()

    def run(**given):
        return [t.page_rank("A", [r], limit=20, **given) for r in ("slow", "fast")]

    assert run() == run(**stated)
    # The two graphs tell the defaults from their neighbours.
    for name, other in [("damping", 0.86), ("max_iterations", 21), ("max_iterations", 19),
                        ("tolerance", 3e-4), ("tolerance", 3e-5)]:
        assert run() != run(**stated | {name: other}), name
