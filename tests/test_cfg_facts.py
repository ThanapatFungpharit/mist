"""Dominators and branch threading on random control-flow graphs.

``Dominators`` orders a join's predecessors before intersecting them, and
branch threading finds the branches that settle a condition through an
index rather than a walk up the dominator tree, recomputing reachability
and dominators only when asked (OPTIMIZE.md O9). These must give exactly
what the definitions give: the dominators by their dataflow definition, and
the threading of the earlier ``simplify_cfg``, kept here as the reference,
which rebuilt every fact after each edge it moved.
"""

import random

import pytest

from mist.ir.nodes import (
    Block,
    Branch,
    Cmp,
    Const,
    Edge,
    End,
    Function,
    Jump,
    Operand,
    Symbol,
    Value,
)
from mist.opt import cfg
from mist.opt.cfg import Conditions, _distinct, _implies, _known, simplify_cfg
from mist.opt.dom import Dominators
from mist.opt.util import predecessors
from mist.semantics.types import BOOL, NUMBER, UNIT_REF

SEEDS = range(400)


def random_function(seed: int) -> tuple[Function, list[Block], list[Operand]]:
    """A function of empty blocks ending in jumps, branches and ends. The
    branches compare a few shared operands, so many settle one another:
    constants equal under ``==`` but of different Python types, and two
    equal symbols that are different objects, test what counts as the same
    operand."""
    rng = random.Random(seed)
    operands: list[Operand] = [
        Value(NUMBER, "x"),
        Value(NUMBER, "y"),
        Const(1, NUMBER),
        Const(1.0, NUMBER),
        Const(True, BOOL),
        Symbol("null", UNIT_REF),
        Symbol("null", UNIT_REF),
    ]
    size = rng.randint(2, 40)
    blocks = [Block() for _ in range(size)]
    # A long run of blocks, as an `and` chain makes, now and then.
    chained = rng.random() < 0.3
    for i, b in enumerate(blocks):
        roll = rng.random()
        if chained and i + 1 < size and roll < 0.8:
            exit_ = blocks[rng.randrange(i + 1, size)]
            b.terminator = Branch(
                rng.choice(list(Cmp)),
                rng.choice(operands[:3]),
                rng.choice(operands[:3]),
                Edge(blocks[i + 1]),
                Edge(exit_),
            )
        elif roll < 0.15:
            b.terminator = End()
        elif roll < 0.4:
            b.terminator = Jump(Edge(rng.choice(blocks)))
        else:
            b.terminator = Branch(
                rng.choice(list(Cmp)),
                rng.choice(operands),
                rng.choice(operands),
                Edge(rng.choice(blocks)),
                Edge(rng.choice(blocks)),
            )
    return Function("f", [], [], list(blocks)), blocks, operands


def dataflow_dominators(f: Function) -> dict[Block, set[Block]]:
    """The dominators of each reachable block, by definition."""
    reachable = {f.entry}
    stack = [f.entry]
    while stack:
        for s in stack.pop().successors():
            if s not in reachable:
                reachable.add(s)
                stack.append(s)
    preds = {b: [p for p in predecessors(f)[b] if p in reachable] for b in reachable}
    dom = {b: set(reachable) for b in reachable}
    dom[f.entry] = {f.entry}
    changed = True
    while changed:
        changed = False
        for b in f.blocks:
            if b not in reachable or b is f.entry:
                continue
            new = set.intersection(*(dom[p] for p in preds[b])) | {b}
            if new != dom[b]:
                dom[b] = new
                changed = True
    return dom


@pytest.mark.parametrize("seed", SEEDS)
def test_dominators_match_their_definition(seed: int) -> None:
    f, _, _ = random_function(seed)
    expected = dataflow_dominators(f)
    dom = Dominators(f)
    assert set(dom.rpo) == set(expected)
    for b, doms in expected.items():
        strict = doms - {b}
        # The immediate dominator is the strict dominator dominated by all
        # the others: the one with the most dominators of its own.
        idom = max(strict, key=lambda d: len(expected[d])) if strict else None
        assert dom.idom[b] is idom
        for a in expected:
            assert dom.dominates(a, b) == (a in doms)


def test_dominators_of_a_join_with_many_predecessors() -> None:
    # A long `and` chain: block k branches to k + 1 or to the join. Each
    # block's immediate dominator is the one before it, and the join's is
    # the first.
    n = 3_000
    blocks = [Block() for _ in range(n + 1)]
    join = blocks[n]
    join.terminator = End()
    x = Value(NUMBER, "x")
    for k in range(n):
        blocks[k].terminator = Branch(
            Cmp.EQUAL, x, Const(k, NUMBER), Edge(blocks[k + 1]), Edge(join)
        )
    dom = Dominators(Function("f", [], [], blocks))
    assert dom.idom[join] is blocks[0]
    assert all(dom.idom[blocks[k]] is blocks[k - 1] for k in range(1, n))


# The reference: the earlier walk up the dominator tree, and the earlier
# threading.


def walk_known(
    p: Block, e: Edge, u: Branch, dom: Dominators, preds: dict[Block, list[Block]]
) -> bool | None:
    t = p.terminator
    if isinstance(t, Branch) and _distinct(t):
        o = _implies(t, u)
        if o is not None:
            return o if e is t.then else not o
    x = p
    while True:
        d = dom.idom.get(x)
        if d is None or d is x:
            break
        td = d.terminator
        if isinstance(td, Branch) and _distinct(td):
            o = _implies(td, u)
            if o is not None:
                for arm, holds in ((td.then, o), (td.otherwise, not o)):
                    if preds[arm.target] == [d] and dom.dominates(arm.target, p):
                        return holds
        x = d
    return None


def thread_by_rebuilding(f: Function) -> bool:
    """The earlier branch threading, the part of ``simplify_cfg`` that changed:
    every fact is computed again after each edge it moves."""
    changed = False
    entry = f.blocks[0]
    used_elsewhere = cfg._params_used_elsewhere(f)
    dom = Dominators(f)
    preds = predecessors(f)
    for b in list(f.blocks):
        if not dom.reachable(b):
            continue
        assert b.terminator is not None
        for e in b.terminator.edges():
            j = e.target
            u = j.terminator
            if (
                j is entry
                or j.instrs
                or not isinstance(u, Branch)
                or not _distinct(u)
                or any(p in used_elsewhere for p in j.params)
                or any(
                    isinstance(x, Value) and x in j.params for x in (u.left, u.right)
                )
            ):
                continue
            holds = walk_known(b, e, u, dom, preds)
            if holds is None:
                continue
            side = u.then if holds else u.otherwise
            if side.target is j:
                continue
            e.target = side.target
            e.args = list(side.args)
            changed = True
            dom = Dominators(f)
            preds = predecessors(f)
    return changed


def thread_lazily(f: Function) -> bool:
    """The branch threading of ``simplify_cfg`` as it is now, on its own."""
    changed = False
    entry = f.blocks[0]
    used_elsewhere = cfg._params_used_elsewhere(f)
    facts = cfg._Threading(f)
    for b in list(f.blocks):
        if not facts.reachable(b):
            continue
        assert b.terminator is not None
        for e in b.terminator.edges():
            j = e.target
            u = j.terminator
            if (
                j is entry
                or j.instrs
                or not isinstance(u, Branch)
                or not _distinct(u)
                or any(p in used_elsewhere for p in j.params)
                or any(
                    isinstance(x, Value) and x in j.params for x in (u.left, u.right)
                )
            ):
                continue
            holds = cfg._direct(b, e, u)
            if holds is None:
                holds = cfg._dominating(b, u, facts.conditions(), facts.preds)
            if holds is None:
                continue
            side = u.then if holds else u.otherwise
            if side.target is j:
                continue
            e.target = side.target
            e.args = list(side.args)
            changed = True
            facts.moved(b, j, side.target)
    return changed


def shape(f: Function, blocks: list[Block], operands: list[Operand]) -> list[object]:
    """The graph, with blocks and operands named by their place in the
    lists they were made in."""
    name = {id(b): k for k, b in enumerate(blocks)}
    operand = {id(x): k for k, x in enumerate(operands)}
    out: list[object] = []
    for b in f.blocks:
        t = b.terminator
        if isinstance(t, Branch):
            out.append(
                (
                    name[id(b)],
                    t.cmp,
                    operand[id(t.left)],
                    operand[id(t.right)],
                    name[id(t.then.target)],
                    name[id(t.otherwise.target)],
                )
            )
        elif isinstance(t, Jump):
            out.append((name[id(b)], "jump", name[id(t.edge.target)]))
        else:
            out.append((name[id(b)], "end"))
    return out


@pytest.mark.parametrize("seed", SEEDS)
def test_condition_index_matches_a_walk_up_the_tree(seed: int) -> None:
    f, _, _ = random_function(seed)
    dom = Dominators(f)
    conditions = Conditions(dom)
    preds = predecessors(f)
    branches = [b.terminator for b in f.blocks if isinstance(b.terminator, Branch)]
    for p in dom.rpo:
        assert p.terminator is not None
        for e in p.terminator.edges():
            for u in branches:
                assert isinstance(u, Branch)
                assert _known(p, e, u, conditions, preds) == walk_known(
                    p, e, u, dom, preds
                )


@pytest.mark.parametrize("seed", SEEDS)
def test_threading_matches_rebuilding_after_each_edge(seed: int) -> None:
    f, blocks, operands = random_function(seed)
    g, g_blocks, g_operands = random_function(seed)
    assert thread_by_rebuilding(f) == thread_lazily(g)
    assert shape(f, blocks, operands) == shape(g, g_blocks, g_operands)


@pytest.mark.parametrize("seed", range(100))
def test_simplify_cfg_on_random_graphs(seed: int) -> None:
    # The whole pass, threading included, runs to a fixed point on any graph.
    f, _, _ = random_function(seed)
    for _ in range(len(f.blocks) + 2):
        if not simplify_cfg(f):
            break
    else:
        pytest.fail("simplify_cfg kept changing the graph")


def edges(b: Block) -> list[Edge]:
    assert b.terminator is not None
    return b.terminator.edges()


def search(entry: Block) -> set[Block]:
    seen = {entry}
    stack = [entry]
    while stack:
        for s in stack.pop().successors():
            if s not in seen:
                seen.add(s)
                stack.append(s)
    return seen


@pytest.mark.parametrize("seed", SEEDS)
def test_reachability_kept_as_edges_move(seed: int) -> None:
    # Move edges as threading does, out of a reachable block to a block
    # past their target, and check the reachable set after each move.
    f, _, _ = random_function(seed)
    rng = random.Random(seed)
    facts = cfg._Threading(f)
    for _ in range(60):
        reachable = search(f.entry)
        assert {b for b in f.blocks if facts.reachable(b)} == reachable
        moves = [
            (b, e, s)
            for b in f.blocks
            if b in reachable
            for e in edges(b)
            for s in e.target.successors()
            if s is not e.target
        ]
        if not moves:
            break
        b, e, s = rng.choice(moves)
        old = e.target
        e.target = s
        facts.moved(b, old, s)
