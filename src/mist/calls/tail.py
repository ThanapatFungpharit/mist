"""Recursive tail calls as loops (CALLS.md §4, C3).

A call of a function to itself, followed directly by a ``return`` of the
call's results in order, becomes a jump back to the start of the body. The
old entry block becomes a loop header whose parameters stand for the
function's parameters, and a new entry block jumps to it.
"""

from __future__ import annotations

from mist.ir.nodes import (
    Arg,
    Array,
    Block,
    Call,
    Edge,
    Function,
    Jump,
    Operand,
    Return,
    Value,
)
from mist.opt.util import substitute


def returned(b: Block) -> list[Arg] | None:
    """What leaving ``b`` returns, if it returns right away: a ``return``,
    or a jump to a block that only returns, seen through its parameters."""
    t = b.terminator
    if isinstance(t, Return):
        return list(t.values)
    if isinstance(t, Jump):
        target = t.edge.target
        r = target.terminator
        if not target.instrs and isinstance(r, Return):
            passed = dict(zip(target.params, t.edge.args, strict=True))
            return [passed.get(v, v) if isinstance(v, Value) else v for v in r.values]
    return None


def tail_call(f: Function, b: Block) -> Call | None:
    """The call ``b`` ends with, if it is a tail call: the block's last
    instruction, and leaving the block returns exactly its results."""
    values = returned(b)
    if not b.instrs or values is None:
        return None
    last = b.instrs[-1]
    if not isinstance(last, Call) or len(values) != len(last.dests):
        return None
    if any(v is not d for v, d in zip(values, last.dests, strict=True)):
        return None
    return last


def _self_tail_calls(f: Function) -> list[tuple[Block, Call]]:
    found = []
    for b in f.blocks:
        c = tail_call(f, b)
        if c is None or c.function != f.name:
            continue
        # Arrays can't be rebound: each must be passed on in place.
        if all(
            a is p
            for a, p in zip(c.args, f.params, strict=True)
            if isinstance(p, Array) or isinstance(a, Array)
        ):
            found.append((b, c))
    return found


def tail_loops(f: Function) -> bool:
    """Turn ``f``'s tail calls to itself into a loop. Returns whether ``f``
    changed."""
    calls = _self_tail_calls(f)
    if not calls:
        return False
    header = f.entry
    scalars = [p for p in f.params if isinstance(p, Value)]
    fresh = [Value(p.type, p.hint, p.range) for p in scalars]
    substitute(f, dict(zip(scalars, fresh, strict=True)))
    header.params = fresh
    for b, c in calls:
        b.instrs.pop()
        args: list[Operand] = [a for a in c.args if not isinstance(a, Array)]
        b.terminator = Jump(Edge(header, args))
    f.blocks.insert(0, Block(terminator=Jump(Edge(header, list(scalars)))))
    return True
