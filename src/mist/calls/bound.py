"""Proving a recursion's depth bounded, to drop overflow checks (CALLS.md §6;
DOCS §7.3, "Overflow").

The proof covers one shape. A self-recursive function ``f``, the only one
that saves, has a ``number`` parameter ``p`` such that:

- every call of ``f`` from outside passes at most ``M`` for ``p`` (a constant
  or a value whose range says so);
- every call of ``f`` from inside passes ``p - c`` with a constant ``c ≥ 1``;
- every call of ``f`` that saves is reached only through branches showing
  ``p ≥ L``.

``p`` then can't be ``null`` (each argument is a number), an activation at
depth ``d`` has ``p ≤ M - c·d``, and one that saves has ``p ≥ L``. So at most
``⌊(M - L) / c⌋ + 1`` saves are active at once, and when that many of the
largest fit the stack, no push can overflow.
"""

from __future__ import annotations

import math

from mist.calls.graph import call_graph
from mist.ir.nodes import (
    Block,
    Branch,
    Call,
    Cmp,
    Const,
    Function,
    Keyed,
    Memory,
    Op,
    Operand,
    OpKind,
    Program,
    Save,
    Stack,
    Value,
)
from mist.opt.dom import Dominators

_SWAPPED = {
    Cmp.LESS_THAN: Cmp.GREATER_THAN,
    Cmp.LESS_THAN_EQ: Cmp.GREATER_THAN_EQ,
    Cmp.GREATER_THAN: Cmp.LESS_THAN,
    Cmp.GREATER_THAN_EQ: Cmp.LESS_THAN_EQ,
    Cmp.EQUAL: Cmp.EQUAL,
    Cmp.NOT_EQUAL: Cmp.NOT_EQUAL,
}


def _number(x: object) -> float | None:
    value = x.value if isinstance(x, Const) else None
    if isinstance(value, (int, float)) and not isinstance(value, bool):
        return float(value)
    return None


def _lower_bound(cmp: Cmp, left: Operand, right: Operand, p: Value) -> float | None:
    """A lower bound on ``p`` when ``left cmp right`` holds."""
    if left is p:
        k = _number(right)
    elif right is p:
        k, cmp = _number(left), _SWAPPED[cmp]
    else:
        return None
    if k is None:
        return None
    # Not `equal`: MLOG's has a tolerance, so `p == k` allows p just below k.
    if cmp in (Cmp.GREATER_THAN, Cmp.GREATER_THAN_EQ):
        return k
    return None


def _guard(f: Function, dom: Dominators, b: Block, p: Value) -> float | None:
    """The largest lower bound on ``p`` that the branches dominating ``b``
    show, taking each branch edge whose target has it as its only way in."""
    preds = dom.preds
    best: float | None = None
    for d in dom.rpo:
        t = d.terminator
        if not isinstance(t, Branch) or t.then.target is t.otherwise.target:
            continue
        for edge, cmp in ((t.then, t.cmp), (t.otherwise, t.cmp.negate())):
            target = edge.target
            if preds[target] != [d] or not dom.dominates(target, b):
                continue
            bound = _lower_bound(cmp, t.left, t.right, p)
            if bound is not None and (best is None or bound > best):
                best = bound
    return best


def _step(arg: object, p: Value, f: Function) -> float | None:
    """``c`` when ``arg`` is ``p - c`` (or ``p + -c``) with ``c ≥ 1``."""
    for b in f.blocks:
        for i in b.instrs:
            if isinstance(i, Op) and i.dest is arg:
                if i.kind == OpKind.SUB and i.args[0] is p:
                    c = _number(i.args[1])
                elif i.kind == OpKind.ADD and i.args[0] is p:
                    c = _number(i.args[1])
                    c = -c if c is not None else None
                else:
                    return None
                return c if c is not None and c >= 1 else None
    return None


def _outside_max(program: Program, f: Function, n: int) -> float | None:
    most: float | None = None
    for g in [program.main, *program.functions.values()]:
        if g is f:
            continue
        for b in g.blocks:
            for i in b.instrs:
                if not (isinstance(i, Call) and i.function == f.name):
                    continue
                arg = i.args[n]
                hi = _number(arg)
                if hi is None and isinstance(arg, Value) and arg.range is not None:
                    hi = arg.range.hi
                if hi is None or not math.isfinite(hi):
                    return None
                most = hi if most is None else max(most, hi)
    return most


def depth_bound(program: Program, f: Function) -> int | None:
    """The most ``save``s of ``f`` active at once, if the proof applies."""
    if call_graph(program).edges.get(f.name) is None:
        return None
    inner = [
        i
        for b in f.blocks
        for i in b.instrs
        if isinstance(i, Call) and i.function == f.name
    ]
    dom = Dominators(f)
    for n, p in enumerate(f.params):
        if not isinstance(p, Value):
            continue
        steps = [_step(c.args[n], p, f) for c in inner]
        if not inner or any(s is None for s in steps):
            continue
        top = _outside_max(program, f, n)
        if top is None:
            continue
        guards = []
        for b in f.blocks:
            for k, i in enumerate(b.instrs):
                saving = k > 0 and isinstance(b.instrs[k - 1], Save)
                if isinstance(i, Call) and i.function == f.name and saving:
                    guards.append(_guard(f, dom, b, p))
        if not guards or any(g is None for g in guards):
            continue
        low = min(g for g in guards if g is not None)
        c = min(s for s in steps if s is not None)
        if top < low:
            return 0
        return math.floor((top - low) / c) + 1
    return None


def stacked_returns(program: Program) -> frozenset[str]:
    """The functions whose return addresses live on the stack (CALLS.md C5):
    those that use the stack, when it is in a memory block. A call pushes
    its return line and jumps; the function returns with ``read @counter``.
    The return address then needs no saving around the function's own
    calls, which saves two instructions a call."""
    stack = program.stack
    if stack is None or not isinstance(stack.layout, Memory):
        return frozenset()
    return frozenset(n for n, f in program.functions.items() if f.strategy == "stack")


def unchecked_saves(program: Program) -> bool:
    """Drop the overflow check of every ``save`` when the proof shows the
    stack can't overflow. Returns whether it did."""
    stack = program.stack
    if stack is None:
        return False
    saving = [
        f
        for f in program.functions.values()
        if any(isinstance(i, Save) for b in f.blocks for i in b.instrs)
    ]
    if len(saving) != 1:
        return False
    f = saving[0]
    graph = call_graph(program)
    if any(graph.same_cycle(f.name, g) for g in program.functions if g != f.name):
        return False
    bound = depth_bound(program, f)
    if bound is None:
        return False
    most = max(i.slots for b in f.blocks for i in b.instrs if isinstance(i, Save))
    # With returns on the stack, the outermost call pushes one more.
    if bound * most + (1 if stacked_returns(program) else 0) > stack.capacity:
        return False
    for b in f.blocks:
        for i in b.instrs:
            if isinstance(i, Save):
                i.checked = False
    if isinstance(stack.layout, Keyed):
        # Declare only the names the proved depth can reach: each is a line
        # of declarations' worth of code (CODEGEN.md §8).
        need = max(1, bound * most)
        storage = program.storage
        assert storage is not None
        names = storage.content[stack.layout.category]
        storage.declared = (storage.declared - frozenset(names)) | frozenset(
            names[:need]
        )
        program.stack = Stack(stack.layout, need)
    return True


def covered_saves(program: Program) -> bool:
    """Drop the overflow check of a ``save`` that a checked ``save`` of at
    least as many slots dominates, in the same function. Saves and restores
    pair up around each call, so the stack pointer is the same at both: the
    first check already showed room. Returns whether any check went."""
    changed = False
    for f in program.functions.values():
        dom = Dominators(f)
        checked: list[tuple[Block, int, int]] = []  # block, position, slots
        for b in dom.preorder():
            for n, i in enumerate(b.instrs):
                if not isinstance(i, Save) or not i.checked:
                    continue
                if any(
                    slots >= i.slots
                    and ((c is b and k < n) or (c is not b and dom.dominates(c, b)))
                    for c, k, slots in checked
                ):
                    i.checked = False
                    changed = True
                else:
                    checked.append((b, n, i.slots))
    return changed
