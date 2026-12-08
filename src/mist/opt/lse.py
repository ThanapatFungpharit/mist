"""Load and store elimination (OPTIMIZE.md §4.1, O5).

Element accesses are compared with the aliasing rules of IR.md §4.1: two
elements of different arrays never alias; two of one array alias exactly
when all their indices are equal after truncation. An element is named by
its array and its indices, so two ``elem`` instructions with the same
indices name the same element even when neither dominates the other.

- **Store-to-load forwarding and redundant loads.** A forward data-flow
  analysis tracks the elements whose value is known: after ``store e, v``
  it is ``v``, after ``x = load e`` it is ``x``. A store that may alias,
  a ``copy_array`` into the array, or a call that may write the array (its
  summary, O6) forgets it. Where control flow joins, an element stays known
  only with the same value on every incoming path. A ``load`` of a known
  element is replaced by its value.
- **Dead stores.** Within a block, a ``store`` overwritten by a later one to
  the same element, with nothing in between that could read the element, is
  removed.
- **Dead arrays.** An array that is never read, copied from, passed to a
  call or returned, and isn't a parameter, has its stores removed.

A removed ``store`` leaves its ``elem`` behind, so a bounds check (IR.md
§4.2) still runs; dead-code elimination removes the ``elem`` only if it is
proven in range.

Why this is sound in SSA: a known element names its indices and its value
by SSA values. Every use of a value is dominated by its definition, so on
the first path into a loop no fact about a value defined in the loop
exists yet, and the join at the loop header drops facts from earlier
iterations.
"""

from __future__ import annotations

import math

from mist.ir.nodes import (
    Array,
    Block,
    Call,
    Const,
    CopyArray,
    Elem,
    Function,
    Instr,
    Load,
    Operand,
    Return,
    Store,
    Undef,
    Value,
)
from mist.opt.dom import Dominators
from mist.opt.summary import Summary, written_arrays
from mist.opt.util import copy_in_bounds, substitute
from mist.semantics.types import NUMBER

type Index = Value | int
type Key = tuple[Array, tuple[Index, ...]]
type State = dict[Key, Operand]


def _index(x: Operand) -> Index | None:
    if isinstance(x, Value):
        return x
    if (
        isinstance(x, Const)
        and x.type == NUMBER
        and isinstance(x.value, (int, float))
        and not isinstance(x.value, bool)
        and math.isfinite(x.value)
    ):
        return math.trunc(x.value)
    return None


def _bounds(x: Index) -> tuple[float, float] | None:
    """The truncated values ``x`` may take, if known."""
    if isinstance(x, int):
        return (x, x)
    r = x.range
    if r is None:
        return None
    return (math.trunc(r.lo), math.trunc(r.hi))


def _differ(a: Index, b: Index) -> bool:
    """Whether two indices are certainly different after truncation."""
    if a is b:
        return False
    ra, rb = _bounds(a), _bounds(b)
    return ra is not None and rb is not None and (ra[1] < rb[0] or rb[1] < ra[0])


def may_alias(a: Key, b: Key) -> bool:
    if a[0] is not b[0]:
        return False
    return not any(_differ(x, y) for x, y in zip(a[1], b[1], strict=True))


class _Elements:
    def __init__(self, f: Function):
        self.keys: dict[Value, Key | None] = {}
        for b in f.blocks:
            for i in b.instrs:
                if isinstance(i, Elem):
                    indices = [_index(x) for x in i.indices]
                    known = tuple(x for x in indices if x is not None)
                    if len(known) == len(indices):
                        self.keys[i.dest] = (i.array, known)
                    else:
                        self.keys[i.dest] = None

    def key(self, e: Value) -> Key | None:
        """The element ``e`` names, or ``None`` if unknown."""
        return self.keys.get(e)


def _kill_array(state: State, a: Array) -> None:
    for k in [k for k in state if k[0] is a]:
        del state[k]


def _transfer(
    i: Instr,
    state: State,
    elements: _Elements,
    summaries: dict[str, Summary] | None,
    sub: dict[Value, Operand] | None = None,
) -> bool:
    """Apply ``i`` to ``state``. With ``sub``, record replaceable loads.
    Returns whether ``i`` is a load to remove."""
    match i:
        case Store(elem=e, value=v):
            k = elements.key(e)
            if k is None:
                state.clear()
                return False
            for other in [o for o in state if may_alias(o, k)]:
                del state[other]
            if not isinstance(v, Undef):
                state[k] = v
        case Load(dest=d, elem=e):
            k = elements.key(e)
            if k is None:
                return False
            known = state.get(k)
            if known is not None and sub is not None:
                sub[d] = known
                return True
            if known is None:
                state[k] = d
        case CopyArray(dest=d):
            _kill_array(state, d)
        case Call():
            for a in written_arrays(i, summaries):
                _kill_array(state, a)
    return False


def _meet(states: list[State]) -> State:
    first, *rest = states
    return {k: v for k, v in first.items() if all(s.get(k) is v for s in rest)}


def _forward(f: Function, elements: _Elements, summaries) -> bool:
    dom = Dominators(f)
    out: dict[Block, State] = {}
    changed = True
    while changed:
        changed = False
        for b in dom.rpo:
            state = _entry(b, f, dom, out)
            for i in b.instrs:
                _transfer(i, state, elements, summaries)
            if out.get(b) != state:
                out[b] = state
                changed = True

    sub: dict[Value, Operand] = {}
    for b in dom.rpo:
        state = _entry(b, f, dom, out)
        kept = []
        for i in b.instrs:
            if sub:
                i.replace_uses(sub)
            if not _transfer(i, state, elements, summaries, sub):
                kept.append(i)
        b.instrs = kept
    substitute(f, sub)
    return bool(sub)


def _entry(b: Block, f: Function, dom: Dominators, out: dict[Block, State]) -> State:
    if b is f.entry:
        return {}
    known = [out[p] for p in dom.preds[b] if p in out]
    return _meet(known) if known else {}


def _dead_stores(f: Function, elements: _Elements) -> bool:
    changed = False
    for b in f.blocks:
        overwritten: set[Key] = set()
        kept: list[Instr] = []
        for i in reversed(b.instrs):
            match i:
                case Store(elem=e):
                    k = elements.key(e)
                    if k is not None and k in overwritten:
                        changed = True
                        continue
                    if k is not None:
                        overwritten.add(k)
                case Load(elem=e):
                    k = elements.key(e)
                    if k is None:
                        overwritten.clear()
                    else:
                        overwritten = {o for o in overwritten if not may_alias(o, k)}
                case CopyArray(src=s):
                    overwritten = {o for o in overwritten if o[0] is not s}
                case Call(args=args):
                    passed = {a for a in args if isinstance(a, Array)}
                    overwritten = {o for o in overwritten if o[0] not in passed}
            kept.append(i)
        b.instrs = kept[::-1]
    return changed


def _dead_arrays(f: Function) -> bool:
    """Remove the stores to arrays nothing reads."""
    read: set[Array] = {p for p in f.params if isinstance(p, Array)}
    array_of: dict[Value, Array] = {}
    for b in f.blocks:
        for i in b.instrs:
            match i:
                case Elem(dest=d, array=a):
                    array_of[d] = a
                case CopyArray(src=s):
                    read.add(s)
                case Call(args=args):
                    read.update(a for a in args if isinstance(a, Array))
        t = b.terminator
        if isinstance(t, Return):
            read.update(v for v in t.values if isinstance(v, Array))
    for b in f.blocks:
        for i in b.instrs:
            # An element reference used other than as a store's target.
            uses = i.uses()
            if isinstance(i, Store):
                uses = [i.value]
            for u in uses:
                if isinstance(u, Value) and u in array_of:
                    read.add(array_of[u])
        assert b.terminator is not None
        for u in b.terminator.uses():
            if isinstance(u, Value) and u in array_of:
                read.add(array_of[u])

    changed = False
    for b in f.blocks:
        kept = []
        for i in b.instrs:
            dead = (
                isinstance(i, Store)
                and i.elem in array_of
                and array_of[i.elem] not in read
            ) or (isinstance(i, CopyArray) and i.dest not in read and copy_in_bounds(i))
            if dead:
                changed = True
            else:
                kept.append(i)
        b.instrs = kept
    return changed


def lse(f: Function, summaries: dict[str, Summary] | None = None) -> bool:
    """Forward stored and loaded values, and remove dead stores. Without
    ``summaries``, a call may write every array passed to it."""
    elements = _Elements(f)
    changed = _forward(f, elements, summaries)
    changed |= _dead_stores(f, elements)
    changed |= _dead_arrays(f)
    return changed


__all__ = ("Key", "lse", "may_alias")
