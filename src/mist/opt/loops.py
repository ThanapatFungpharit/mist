"""Loop optimizations (OPTIMIZE.md §5, O7 and O8).

Both passes only work on a loop whose header has exactly one predecessor
outside the loop, ending in a ``jump`` to the header: its **preheader**.
``while`` and ``for`` lowering always produce one. No preheader is created:
an empty one would be threaded away again by control-flow simplification,
and the passes would never reach a fixed point (O3).
"""

from __future__ import annotations

import math

from mist.ir.nodes import (
    Address,
    Array,
    Bank,
    Block,
    Branch,
    Call,
    Cmp,
    Const,
    Copy,
    CopyArray,
    Effect,
    Elem,
    Function,
    Instr,
    Jump,
    Key,
    Load,
    Mindustry,
    Op,
    Operand,
    OpKind,
    Slot,
    Store,
    TextRead,
    Value,
)
from mist.opt.dom import Dominators, Loop, loops
from mist.opt.fold import LIMIT
from mist.opt.ranges import Ranges
from mist.opt.summary import written_arrays
from mist.opt.util import substitute
from mist.semantics.types import NUMBER


def preheader(loop: Loop, dom: Dominators) -> Block | None:
    outside = [p for p in dom.preds[loop.header] if p not in loop.blocks]
    if len(outside) != 1:
        return None
    (pre,) = outside
    t = pre.terminator
    if not isinstance(t, Jump) or t.edge.target is not loop.header:
        return None
    return pre


# Loop-invariant code motion (O7).


def _written(loop: Loop, elem_array: dict[Value, Array]) -> set[Array] | None:
    """The arrays the loop may write, or ``None`` for any array."""
    written: set[Array] = set()
    for b in loop.blocks:
        for i in b.instrs:
            match i:
                case Store(elem=e):
                    if e not in elem_array:
                        return None
                    written.add(elem_array[e])
                case CopyArray(dest=d):
                    written.add(d)
                case Call():
                    # Without summaries here, a call writes what it is given.
                    written.update(written_arrays(i, None))
    return written


def licm(f: Function) -> bool:
    """Move loop-invariant instructions to the loop's preheader:

    - pure ones (``op``, ``copy``, ``pure`` Mindustry operations) always. In
      a loop that runs zero times this runs one instruction that wasn't
      needed, against one saved per iteration;
    - an ``elem`` only when its indices are proven in range at the
      preheader, so it can't ``stop`` the program where the loop wouldn't
      have (IR.md §4.2);
    - after storage selection, a ``key``, ``address`` or ``slot``: each only
      names where an element is and can't trap. The ``check`` guarding its
      index stays where it is (STORAGE.md M3);
    - a ``load`` of a hoisted or outside ``elem``, ``key``, ``address`` or
      ``slot`` when nothing in the loop may write its array.

    A moved value loses its range: the range may rest on branch conditions
    that held where it was, not in the preheader (O10).
    """
    dom = Dominators(f)
    found = loops(dom)
    if not found:
        return False
    elem_array = _selected_arrays(f)
    hoister = _Hoister(f, dom, elem_array)
    changed = False
    for loop in found:
        pre = preheader(loop, dom)
        if pre is not None and hoister.hoist(loop, pre):
            changed = True
    return changed


def _selected_arrays(f: Function) -> dict[Value, Array]:
    """The array of each element reference: made by ``elem``, or after
    storage selection by ``slot``, or by a ``key`` or ``address`` that
    records its array (STORAGE.md M3). A reference missing here is taken to
    reach any array."""
    arrays: dict[Value, Array] = {}
    for b in f.blocks:
        for i in b.instrs:
            match i:
                case Elem(dest=d, array=a) | Slot(dest=d, array=a):
                    arrays[d] = a
                case (
                    Key(dest=d, array=Array() as a)
                    | Address(dest=d, array=Array() as a)
                ):
                    arrays[d] = a
    return arrays


class _Hoister:
    def __init__(self, f: Function, dom: Dominators, elem_array: dict[Value, Array]):
        self.f = f
        self.dom = dom
        self.elem_array = elem_array
        self._ranges: Ranges | None = None

    def ranges(self) -> Ranges:
        if self._ranges is None:
            self._ranges = Ranges(self.f, self.dom)
        return self._ranges

    def hoist(self, loop: Loop, pre: Block) -> bool:
        inside: set[Value] = set()
        for b in loop.blocks:
            inside.update(b.params)
            for i in b.instrs:
                inside.update(i.defs())
        hoisted: set[Value] = set()
        written = _written(loop, self.elem_array)
        changed = False
        for b in [b for b in self.dom.rpo if b in loop.blocks]:
            kept = []
            for i in b.instrs:
                invariant = not any(
                    isinstance(u, Value) and u in inside for u in i.uses()
                )
                if invariant and self.movable(i, pre, hoisted, written):
                    if isinstance(i, Elem):
                        i.checked = False
                    for d in i.defs():
                        inside.discard(d)
                        hoisted.add(d)
                        d.range = None
                    pre.instrs.append(i)
                    changed = True
                else:
                    kept.append(i)
            b.instrs = kept
        return changed

    def movable(
        self, i: Instr, pre: Block, hoisted: set[Value], written: set[Array] | None
    ) -> bool:
        match i:
            case Op() | Copy() | Bank() | TextRead() | Key() | Address() | Slot():
                # A bank's table is written once, before anything else, and
                # a constant string gives ``null`` past its ends. A key,
                # address or slot only names an element; its bounds check is
                # a ``check`` of its own, which stays in the loop.
                return True
            case Mindustry(effect=Effect.PURE):
                return True
            case Elem(indices=indices):
                # Ranges of values moved in this pass are stale. Proven or
                # not where it was, the elem is checked again at the preheader.
                if any(isinstance(x, Value) and x in hoisted for x in indices):
                    return False
                return self.ranges().in_bounds(i, pre)
            case Load(elem=e):
                return (
                    e in self.elem_array
                    and written is not None
                    and self.elem_array[e] not in written
                )
        return False


# Strength reduction (O8).


def _int_const(x: Operand) -> int | None:
    if (
        isinstance(x, Const)
        and x.type == NUMBER
        and isinstance(x.value, (int, float))
        and not isinstance(x.value, bool)
        and float(x.value).is_integer()
        and abs(x.value) <= LIMIT
    ):
        return int(x.value)
    return None


_FLIP = {
    Cmp.LESS_THAN: Cmp.GREATER_THAN,
    Cmp.LESS_THAN_EQ: Cmp.GREATER_THAN_EQ,
    Cmp.GREATER_THAN: Cmp.LESS_THAN,
    Cmp.GREATER_THAN_EQ: Cmp.LESS_THAN_EQ,
}


def _exact(*xs: float) -> bool:
    return all(abs(x) <= LIMIT for x in xs)


def strength_reduction(f: Function) -> bool:
    """Replace ``m = i * c`` by an induction variable of its own, when that
    removes an instruction (O8).

    The case handled: a loop counter ``i`` that starts at an integer
    constant and steps by an integer constant, used only by its own step,
    by one ``mul i, c``, and by branches comparing it with integer
    constants. ``i`` is then replaced by ``j = i * c``: it starts at
    ``start * c``, steps by ``step * c``, and the branches compare it with
    ``n * c``. The multiply is gone and nothing is added, so the loop body
    has one instruction fewer. Every number involved is an integer of at
    most 2^53, so the products are exact and the comparisons keep their
    outcome.
    """
    dom = Dominators(f)
    for loop in loops(dom):
        pre = preheader(loop, dom)
        if pre is None or len(loop.latches) != 1:
            continue
        (latch,) = loop.latches
        back = latch.terminator
        if not isinstance(back, Jump) or back.edge.target is not loop.header:
            continue
        enter = pre.terminator
        assert isinstance(enter, Jump)
        for k, p in enumerate(loop.header.params):
            if _reduce(f, loop, enter, back, k, p):
                return True
    return False


def _reduce(f: Function, loop: Loop, enter: Jump, back: Jump, k: int, p: Value) -> bool:
    if p.type != NUMBER or p.range is None or not p.range.integer:
        return False
    start = _int_const(enter.edge.args[k])
    step_value = back.edge.args[k]
    if start is None or not isinstance(step_value, Value):
        return False

    step_instr: Op | None = None
    mul: Op | None = None
    branches: list[Branch] = []
    for b in f.blocks:
        for i in b.instrs:
            uses = [u for u in i.uses() if u is p]
            if not uses:
                if step_value in i.uses():
                    return False
                continue
            if not isinstance(i, Op) or len(i.args) != 2 or len(uses) != 1:
                return False
            other = i.args[1] if i.args[0] is p else i.args[0]
            if i.kind is OpKind.ADD and i.dest is step_value and step_instr is None:
                step_instr = i
            elif (
                i.kind is OpKind.MUL
                and mul is None
                and _int_const(other) not in (None, 0)
            ):
                mul = i
            else:
                return False
        t = b.terminator
        assert t is not None
        # Every terminator, `return` included: p may only be compared with
        # an integer constant, and the step only passed on the back edge.
        uses = t.uses()
        p_uses = sum(u is p for u in uses)
        step_uses = sum(u is step_value for u in uses)
        if p_uses:
            if not isinstance(t, Branch) or p_uses != 1 or p not in (t.left, t.right):
                return False
            other = t.right if t.left is p else t.left
            if t.cmp not in _FLIP or _int_const(other) is None:
                return False
            branches.append(t)
        if step_uses and not (
            t is back and step_uses == 1 and back.edge.args[k] is step_value
        ):
            return False
    if step_instr is None or mul is None or back.edge.args[k] is not step_value:
        return False
    step = _int_const(
        step_instr.args[1] if step_instr.args[0] is p else step_instr.args[0]
    )
    c = _int_const(mul.args[1] if mul.args[0] is p else mul.args[0])
    if step is None or c is None or step == 0 or c == 0:
        return False
    bounds = [_int_const(t.right if t.left is p else t.left) for t in branches]
    r = p.range
    values = [start * c, step * c, r.lo * c, r.hi * c, (r.hi + abs(step)) * c]
    values += [n * c for n in bounds if n is not None]
    if not _exact(*values) or not all(math.isfinite(v) for v in values):
        return False

    # Rewrite: j replaces p, and the multiply's result is j.
    j = Value(NUMBER, f"{p.hint or 'i'}*{c}")
    next_j = Value(NUMBER, j.hint)
    loop.header.params[k] = j
    enter.edge.args[k] = Const(start * c, NUMBER)
    step_instr.dest = next_j
    step_instr.args = [j, Const(step * c, NUMBER)]
    back.edge.args[k] = next_j
    for t in branches:
        n = _int_const(t.right if t.left is p else t.left)
        assert n is not None
        cmp = t.cmp if c > 0 else _FLIP[t.cmp]
        if t.left is p:
            t.left, t.right = j, Const(n * c, NUMBER)
        else:
            t.left, t.right = Const(n * c, NUMBER), j
        t.cmp = cmp
    for b in f.blocks:
        if mul in b.instrs:
            b.instrs.remove(mul)
    substitute(f, {mul.dest: j})
    return True
