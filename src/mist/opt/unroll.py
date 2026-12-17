"""Full unrolling of loops with a constant trip count (OPTIMIZE.md O12).

A trade of size for speed (DOCS §8.1): the copies run no test, no counter
step and no back jump, and with the counter a constant in each copy,
constant folding, load and store elimination and storage selection see
constant indices. A loop is unrolled only while the copies fit ``budget``
IR instructions; the compiler shrinks the budget when the program would not
fit a processor (``mist.compiler``).

The loop is *peeled* ``n`` times: copy ``k`` of its blocks takes the place
of iteration ``k``, its back edges going to copy ``k + 1``, and the last
copy's back edges going to the original loop. Everything else, ``break``
and ``continue`` included, keeps its meaning, because each copy is the
loop's own code. The counter enters each copy as a constant, so sparse
conditional constant propagation folds every test, and the original loop,
whose test now fails on entry, becomes unreachable.
"""

from __future__ import annotations

import dataclasses
import math
from itertools import repeat

from mist.ir.nodes import (
    Block,
    Branch,
    Const,
    Edge,
    Function,
    Instr,
    Jump,
    Op,
    Operand,
    OpKind,
    Terminator,
    Value,
)
from mist.opt.dom import Dominators, Loop, loops
from mist.opt.fold import Constant, fold
from mist.semantics.types import NUMBER

MAX_TRIPS = 256
"""The most iterations a loop may have to be unrolled."""


def loop_size(loop: Loop) -> int:
    return sum(len(b.instrs) + 1 for b in loop.blocks)


def _term(b: Block) -> Terminator:
    assert b.terminator is not None
    return b.terminator


def _entry(loop: Loop, dom: Dominators) -> Edge | None:
    """The one edge into the header from outside the loop."""
    edges = [
        e
        for p in dom.preds[loop.header]
        if p not in loop.blocks
        for e in _term(p).edges()
        if e.target is loop.header
    ]
    return edges[0] if len(edges) == 1 else None


def _const_number(x: Operand) -> Const | None:
    if isinstance(x, Const) and x.type == NUMBER and not isinstance(x.value, bool):
        return x
    return None


def trip_count(loop: Loop, dom: Dominators, f: Function) -> int | None:
    """The number of times the loop's body runs, when the header's test is
    on a counter that enters as a constant and steps by a constant on every
    back edge. ``None`` when it isn't known or exceeds ``MAX_TRIPS``."""
    h = loop.header
    t = h.terminator
    if not isinstance(t, Branch) or h.instrs:
        return None
    entry = _entry(loop, dom)
    if entry is None:
        return None
    if (t.then.target in loop.blocks) == (t.otherwise.target in loop.blocks):
        return None
    stays = t.then.target in loop.blocks
    left, right = _const_number(t.left), _const_number(t.right)
    if isinstance(t.left, Value) and t.left in h.params and right is not None:
        p, bound, swapped = t.left, right, False
    elif isinstance(t.right, Value) and t.right in h.params and left is not None:
        p, bound, swapped = t.right, left, True
    else:
        return None
    k = h.params.index(p)
    start = _const_number(entry.args[k])
    if start is None:
        return None
    defs = {d: i for b in f.blocks for i in b.instrs for d in i.defs()}
    step: tuple[OpKind, Const] | None = None
    for latch in loop.latches:
        for e in _term(latch).edges():
            if e.target is not h:
                continue
            arg = e.args[k]
            i = defs.get(arg) if isinstance(arg, Value) else None
            by = _const_number(i.args[1]) if isinstance(i, Op) else None
            if not (
                isinstance(i, Op)
                and i.kind in (OpKind.ADD, OpKind.SUB)
                and i.args[0] is p
                and by is not None
            ):
                return None
            s = (i.kind, by)
            if step is not None and step != s:
                return None
            step = s
    if step is None:
        return None
    value: Const = start
    for n in range(MAX_TRIPS + 1):
        args: list[Constant] = [bound, value] if swapped else [value, bound]
        holds = fold(OpKind(t.cmp.value), args)
        if not isinstance(holds, Const) or not isinstance(holds.value, bool):
            return None
        if holds.value != stays:
            return n
        nxt = fold(step[0], [value, step[1]])
        if not isinstance(nxt, Const) or _const_number(nxt) is None:
            return None
        value = nxt
    return None


def _exit_joins(loop: Loop, dom: Dominators) -> set[Block]:
    """The blocks outside ``loop`` where a value defined in it can arrive
    from more than one copy of the loop, or along more than one way out of
    it: the blocks the loop exits to, and their iterated dominance frontier."""
    frontier: dict[Block, list[Block]] = {}
    for b in dom.rpo:
        if len(dom.preds[b]) < 2:
            continue
        for p in dom.preds[b]:
            x: Block | None = p
            while x is not None and x is not dom.idom[b]:
                frontier.setdefault(x, []).append(b)
                x = dom.idom[x]
    work = [s for b in loop.blocks for s in b.successors() if s not in loop.blocks]
    joins: set[Block] = set()
    while work:
        b = work.pop()
        if b not in joins:
            joins.add(b)
            work.extend(j for j in frontier.get(b, ()) if j not in loop.blocks)
    return joins


def _close(f: Function, loop: Loop, dom: Dominators) -> None:
    """Make every value defined in the loop and used outside it reach its
    uses through parameters of the blocks the loop exits to, so that copies
    of the loop can each pass their own. Where ways out of the loop join
    again, as after a ``break`` that does something first, the joining block
    gets a parameter too. ``f`` has no unreachable blocks."""
    defined = {p for b in loop.blocks for p in b.params} | {
        d for b in loop.blocks for i in b.instrs for d in i.defs()
    }
    needs: list[tuple[Block, list[Value]]] = []
    for b in dom.rpo:
        if b not in loop.blocks:
            used = [u for u in _uses(b) if isinstance(u, Value) and u in defined]
            if used:
                needs.append((b, list(dict.fromkeys(used))))
    if not needs:
        return
    joins = _exit_joins(loop, dom)
    passed: dict[tuple[Block, Value], Value] = {}
    work: list[tuple[Block, Value]] = []

    def at(b: Block, v: Value) -> Value:
        """What holds ``v`` in ``b``: the parameter of the nearest join that
        dominates ``b``. There is one below ``v``'s own block, as every way
        out of the loop starts at a join."""
        x: Block | None = b
        while x is not None and x not in joins:
            if x in loop.blocks:
                return v
            x = dom.idom[x]
        assert x is not None
        if (x, v) not in passed:
            passed[x, v] = Value(v.type, v.hint, v.range)
            work.append((x, v))
        return passed[x, v]

    for b, vs in needs:
        sub: dict[Value, Operand] = {v: at(b, v) for v in vs}
        for i in b.instrs:
            i.replace_uses(sub)
        _term(b).replace_uses(sub)
    while work:
        b, v = work.pop()
        b.params.append(passed[b, v])
        for p in dict.fromkeys(dom.preds[b]):
            for e in _term(p).edges():
                if e.target is b:
                    e.args = [*e.args, at(p, v)]


def _clone(
    loop: Loop, order: list[Block]
) -> tuple[dict[Block, Block], dict[Value, Value]]:
    blocks = {b: Block() for b in order}
    values: dict[Value, Value] = {}

    def fresh(v: Value) -> Value:
        new = Value(v.type, v.hint, v.range)
        values[v] = new
        return new

    for b in order:
        blocks[b].params = [fresh(p) for p in b.params]
        for i in b.instrs:
            for d in i.defs():
                fresh(d)
    for b in order:
        nb = blocks[b]
        for i in b.instrs:
            nb.instrs.append(_copy_instr(i, values))
        # Shallow copies (see ``_copy_instr``).
        t = dataclasses.replace(_term(b))
        if isinstance(t, Jump):
            t.edge = dataclasses.replace(t.edge)
        elif isinstance(t, Branch):
            t.then = dataclasses.replace(t.then)
            t.otherwise = dataclasses.replace(t.otherwise)
        t.replace_uses(dict[Value, Operand](values))
        nb.terminator = t
    return blocks, values


def _copy_instr(i: Instr, values: dict[Value, Value]) -> Instr:
    # A shallow copy: IR nodes are dataclasses without ``__post_init__``, so
    # ``replace`` copies each field; ``copy.copy`` can't make an instance of
    # a class compiled by mypyc without running its ``__init__``.
    new = dataclasses.replace(i)
    new.replace_uses(dict[Value, Operand](values))
    # Instructions name their results ``dest`` or ``dests``.
    changes: dict[str, object] = {}
    dest = getattr(new, "dest", None)
    if isinstance(dest, Value):
        changes["dest"] = values[dest]
    dests = getattr(new, "dests", None)
    if isinstance(dests, list):
        changes["dests"] = [values[d] if isinstance(d, Value) else d for d in dests]
    for name, value in changes.items():
        setattr(new, name, value)
    return new


def unroll_loop(f: Function, loop: Loop, dom: Dominators, n: int) -> None:
    """Peel ``loop`` ``n`` times (see the module's description)."""
    order = [b for b in f.blocks if b in loop.blocks]
    entry = _entry(loop, dom)
    assert entry is not None
    copies = [_clone(loop, order)[0] for _ in repeat(None, n)]
    for k, blocks in enumerate(copies):
        nxt = copies[k + 1][loop.header] if k + 1 < n else loop.header
        for nb in blocks.values():
            for e in _term(nb).edges():
                if e.target is loop.header:
                    e.target = nxt
                elif e.target in blocks:
                    e.target = blocks[e.target]
    if n:
        entry.target = copies[0][loop.header]
    at = f.blocks.index(order[0])
    f.blocks[at:at] = [nb for blocks in copies for nb in blocks.values()]


def unroll(f: Function, budget: int) -> int:
    """Unroll one loop of ``f`` whose copies cost at most ``budget`` IR
    instructions, innermost first. Returns the instructions added, 0 when
    nothing was unrolled."""
    dom = Dominators(f)
    for loop in loops(dom):
        n = trip_count(loop, dom, f)
        if not n:
            continue
        cost = n * loop_size(loop)
        if cost > budget:
            continue
        _close(f, loop, dom)
        unroll_loop(f, loop, dom, n)
        return max(cost, 1)
    return 0


# Repeating the body of loops that shift their values (OPTIMIZE.md O19).

SHIFT_MAX = 64
"""The most IR instructions repeating one loop's body may add."""


def _period(loop: Loop) -> int:
    """After how many passes each value the loop hands from one of its
    variables to another is back where it started: 2 for ``a, b = b, a % b``,
    3 for ``a, b, c = b, c, a + b + c``, and 1 when none is handed on."""
    params = loop.header.params
    edges = [
        e for p in loop.latches for e in _term(p).edges() if e.target is loop.header
    ]
    after: dict[Value, Value] = {}
    for k, p in enumerate(params):
        args = {e.args[k] for e in edges}
        arg = args.pop()
        if not args and isinstance(arg, Value) and arg is not p and arg in params:
            after[p] = arg
    period = 1
    for p in after:
        # ``p`` takes the next one's value, and so on: until a value the pass
        # computes, or around.
        length, x = 1, p
        while x in after and length <= len(params):
            x = after[x]
            if x is p:
                break
            length += 1
        kept = all(e.args[params.index(x)] is x for e in edges)
        if length <= len(params) and not kept:
            period = math.lcm(period, length)
    return period


def repeat_shifting(f: Function, budget: int) -> int:
    """Repeat the body of each innermost loop that hands values from one
    variable to another, so that no pass has to copy them: in the copies,
    the variables trade places instead. Returns the IR instructions added.
    ``f`` has no unreachable blocks."""
    total = 0
    dom = Dominators(f)
    found = loops(dom)
    headers = {loop.header for loop in found}
    for loop in found:
        if any(b in headers and b is not loop.header for b in loop.blocks):
            continue
        n = _period(loop) - 1
        cost = n * loop_size(loop)
        if not n or cost > min(budget - total, SHIFT_MAX):
            continue
        if total:
            # The loops before this one changed the blocks around it; its own
            # are the same.
            dom = Dominators(f)
        _close(f, loop, dom)
        _repeat(f, loop, n)
        total += cost
    return total


def _repeat(f: Function, loop: Loop, n: int) -> None:
    """Put ``n`` copies of ``loop`` in its back edges."""
    order = [b for b in f.blocks if b in loop.blocks]
    copies = [_clone(loop, order)[0] for _ in repeat(None, n)]
    for k, blocks in enumerate(copies):
        nxt = copies[k + 1][loop.header] if k + 1 < n else loop.header
        for nb in blocks.values():
            for e in _term(nb).edges():
                if e.target is loop.header:
                    e.target = nxt
                elif e.target in blocks:
                    e.target = blocks[e.target]
    for b in loop.latches:
        for e in _term(b).edges():
            if e.target is loop.header:
                e.target = copies[0][loop.header]
    at = f.blocks.index(order[-1]) + 1
    f.blocks[at:at] = [nb for blocks in copies for nb in blocks.values()]


# Duplicating joins that receive constants (OPTIMIZE.md O13).

DUPLICATE_MAX = 24
"""The largest join block copied into a predecessor."""


def _folds(b: Block, k: int) -> bool:
    """Whether ``b``'s parameter ``k`` is used by an instruction of ``b`` or
    its branch: then a constant for it folds in a copy."""
    p = b.params[k]
    t = b.terminator
    return any(p in i.uses() for i in b.instrs) or (
        isinstance(t, Branch) and p in (t.left, t.right)
    )


def duplicate_joins(f: Function, budget: int) -> int:
    """Copy a join block into one of its predecessors when the edge passes
    a constant that the block computes with: the copy then folds, and an
    array index that becomes a constant selects its element statically.
    Only a block whose values are used in the block itself or passed on by
    its terminator is copied, so the copies keep SSA form; never a loop
    header. Returns the IR instructions added, 0 when nothing was done."""
    dom = Dominators(f)
    for b in dom.rpo:
        preds = dom.preds[b]
        if len(preds) < 2 or b is f.entry or any(dom.dominates(b, p) for p in preds):
            continue
        cost = len(b.instrs) + 1
        if cost > DUPLICATE_MAX or cost > budget:
            continue
        defined = set(b.params) | {d for i in b.instrs for d in i.defs()}
        if any(x is not b and any(u in defined for u in _uses(x)) for x in f.blocks):
            continue
        for p in dict.fromkeys(preds):
            for e in _term(p).edges():
                if e.target is not b or not any(
                    isinstance(a, Const) and _folds(b, k) for k, a in enumerate(e.args)
                ):
                    continue
                clone = _clone(Loop(b, {b}), [b])[0][b]
                e.target = clone
                f.blocks.insert(f.blocks.index(b), clone)
                return cost
    return 0


def _uses(b: Block) -> list[Operand]:
    return [u for i in b.instrs for u in i.uses()] + list(_term(b).uses())


__all__ = (
    "DUPLICATE_MAX",
    "MAX_TRIPS",
    "duplicate_joins",
    "repeat_shifting",
    "trip_count",
    "unroll",
    "unroll_loop",
)
