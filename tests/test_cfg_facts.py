"""Dominators on random control-flow graphs.

``Dominators`` orders a join's predecessors before intersecting them. The
result must be what the dataflow definition of dominance gives.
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
