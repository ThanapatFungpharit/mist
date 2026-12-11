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
- **Unread elements.** An array of the function's own, read only at
  constant indices, has its stores to the other constant indices removed.
- **Overwritten arrays.** A store is dead when, on every path from it,
  every element of the array is written before any is read. What writes
  them all is a *covering loop*: its counter ``i`` runs from 0 by 1 while
  ``i < n``, ``n`` being the array's one dimension; it stores ``a[i]`` in
  a block that every iteration passes; it leaves only from its header; and
  nothing in it reads ``a``. A backward data flow finds the stores from
  which every path reaches such a loop's entry, or the function's end,
  before a read of ``a``. Only arrays of the function's own are handled
  (not parameters, passed, copied from or returned), so at the end they
  are gone: the next run of the program initializes them again.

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
from typing import override

from mist.ir.nodes import (
    Array,
    Block,
    Branch,
    Call,
    Cmp,
    Const,
    CopyArray,
    Elem,
    Function,
    Instr,
    Jump,
    Load,
    Op,
    Operand,
    OpKind,
    Return,
    Store,
    Terminator,
    Undef,
    Value,
)
from mist.opt.dom import Dominators, Loop, loops
from mist.opt.summary import Summary, written_arrays
from mist.opt.util import copy_in_bounds, substitute
from mist.semantics.types import NUMBER

type Index = Value | int
type Key = tuple[Array, tuple[Index, ...]]


class State:
    """The known value of each element. Keys whose indices are all
    constants are kept apart: a store to one can only alias the same key or
    a key with a run-time index, so it need not look at the others (in an
    unrolled loop, most of them)."""

    __slots__ = ("exact", "loose")

    def __init__(
        self,
        exact: dict[Key, Operand] | None = None,
        loose: dict[Key, Operand] | None = None,
    ):
        self.exact: dict[Key, Operand] = exact if exact is not None else {}
        self.loose: dict[Key, Operand] = loose if loose is not None else {}

    @override
    def __eq__(self, other: object) -> bool:
        return (
            isinstance(other, State)
            and self.exact == other.exact
            and self.loose == other.loose
        )

    def get(self, k: Key) -> Operand | None:
        return (self.exact if _exact(k) else self.loose).get(k)

    def set(self, k: Key, v: Operand) -> None:
        (self.exact if _exact(k) else self.loose)[k] = v

    def kill(self, k: Key) -> None:
        """Forget every element a store to ``k`` may change."""
        if _exact(k):
            self.exact.pop(k, None)
        else:
            for o in [o for o in self.exact if may_alias(o, k)]:
                del self.exact[o]
        for o in [o for o in self.loose if may_alias(o, k)]:
            del self.loose[o]

    def kill_array(self, a: Array) -> None:
        for part in (self.exact, self.loose):
            for k in [k for k in part if k[0] is a]:
                del part[k]

    def clear(self) -> None:
        self.exact.clear()
        self.loose.clear()


def _exact(k: Key) -> bool:
    return all(isinstance(x, int) for x in k[1])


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
            state.kill(k)
            if not isinstance(v, Undef):
                state.set(k, v)
        case Load(dest=d, elem=e):
            k = elements.key(e)
            if k is None:
                return False
            known = state.get(k)
            if known is not None and sub is not None:
                sub[d] = known
                return True
            if known is None:
                state.set(k, d)
        case CopyArray(dest=d):
            state.kill_array(d)
        case Call():
            for a in written_arrays(i, summaries):
                state.kill_array(a)
    return False


def _meet(states: list[State]) -> State:
    first, *rest = states
    if not rest:
        return State(dict(first.exact), dict(first.loose))

    def common(part: str) -> dict[Key, Operand]:
        others = [getattr(s, part) for s in rest]
        return {
            k: v
            for k, v in getattr(first, part).items()
            if all(o.get(k) is v for o in others)
        }

    return State(common("exact"), common("loose"))


def _forward(
    f: Function, elements: _Elements, summaries: dict[str, Summary] | None
) -> bool:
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
        return State()
    known = [out[p] for p in dom.preds[b] if p in out]
    return _meet(known) if known else State()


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


def _escaping(f: Function) -> tuple[set[Array], dict[Value, Array]]:
    """The arrays read other than by ``load``: parameters, copied from,
    passed, returned, or with an element reference used otherwise; and the
    array of each element reference."""
    out: set[Array] = {p for p in f.params if isinstance(p, Array)}
    array_of: dict[Value, Array] = {}
    for b in f.blocks:
        for i in b.instrs:
            match i:
                case Elem(dest=d, array=a):
                    array_of[d] = a
                case CopyArray(src=src):
                    out.add(src)
                case Call(args=args):
                    out.update(a for a in args if isinstance(a, Array))
        t = b.terminator
        if isinstance(t, Return):
            out.update(v for v in t.values if isinstance(v, Array))
    for b in f.blocks:
        assert b.terminator is not None
        lines: list[Instr | Terminator] = [*b.instrs, b.terminator]
        for i in lines:
            match i:
                case Load():
                    uses: list[Operand] = []
                case Store(value=v):
                    uses = [v]
                case _:
                    uses = i.uses()
            out.update(
                array_of[u] for u in uses if isinstance(u, Value) and u in array_of
            )
    return out, array_of


def _constant(k: Key | None) -> tuple[int, ...] | None:
    if k is None or not all(isinstance(x, int) for x in k[1]):
        return None
    return tuple(x for x in k[1] if isinstance(x, int))


def _unread_elements(f: Function, elements: _Elements) -> bool:
    """Remove stores to constant elements of an array of the function's own
    that no load can read: every load of it is at constant indices."""
    escaping, array_of = _escaping(f)
    read: dict[Array, set[tuple[int, ...]] | None] = {}
    for b in f.blocks:
        for i in b.instrs:
            if isinstance(i, Load) and i.elem in array_of:
                a = array_of[i.elem]
                at = _constant(elements.key(i.elem))
                seen = read.setdefault(a, set())
                if at is None or seen is None:
                    read[a] = None
                else:
                    seen.add(at)
    changed = False
    for b in f.blocks:
        kept = []
        for i in b.instrs:
            if isinstance(i, Store) and i.elem in array_of:
                a = array_of[i.elem]
                at = _constant(elements.key(i.elem))
                loaded = read.get(a, set())
                unread = at is not None and loaded is not None and at not in loaded
                if a not in escaping and unread:
                    changed = True
                    continue
            kept.append(i)
        b.instrs = kept
    return changed


def _covers(loop: Loop, dom: Dominators, array_of: dict[Value, Array]) -> Array | None:
    """The array whose every element ``loop`` writes, if it is a covering
    loop (see the module docstring)."""
    h = loop.header
    t = h.terminator
    if (
        len(loop.latches) != 1
        or loop.exits() != [h]
        or not isinstance(t, Branch)
        or t.then.target not in loop.blocks
        or t.otherwise.target in loop.blocks
    ):
        return None
    (latch,) = loop.latches
    back = latch.terminator
    outside = [p for p in dom.preds[h] if p not in loop.blocks]
    if not isinstance(back, Jump) or len(outside) != 1:
        return None
    enter = outside[0].terminator
    if not isinstance(enter, Jump):
        return None
    # The counter: 0 on entry, i + 1 on the back edge, tested i < n.
    i, n = t.left, t.right
    if t.cmp is Cmp.LESS_THAN_EQ and isinstance(n, Const):
        n = _index(n)
        n = n + 1 if isinstance(n, int) else None
    elif t.cmp is Cmp.LESS_THAN:
        n = _index(n)
    else:
        return None
    if not isinstance(i, Value) or i not in h.params or not isinstance(n, int):
        return None
    k = h.params.index(i)
    if _index(enter.edge.args[k]) != 0 or not _steps(back.edge.args[k], i, loop):
        return None
    covered: Array | None = None
    for b in loop.blocks:
        for x in b.instrs:
            if (
                isinstance(x, Store)
                and dom.dominates(b, latch)
                and x.elem in array_of
                and _indexed_by(x.elem, i, loop)
            ):
                a = array_of[x.elem]
                if a.dims == (n,):
                    covered = a
    if covered is None:
        return None
    for b in loop.blocks:
        for x in b.instrs:
            reads = (
                (isinstance(x, Load) and array_of.get(x.elem) is covered)
                or (isinstance(x, CopyArray) and x.src is covered)
                or (isinstance(x, Call) and covered in x.args)
            )
            if reads:
                return None
    return covered


def _steps(v: Operand, i: Value, loop: Loop) -> bool:
    """Whether ``v`` is ``i + 1``, defined in ``loop``."""
    for b in loop.blocks:
        for x in b.instrs:
            if isinstance(x, Op) and x.dest is v:
                return (
                    x.kind is OpKind.ADD
                    and len(x.args) == 2
                    and {id(a) for a in x.args if a is i} == {id(i)}
                    and any(_index(a) == 1 for a in x.args if a is not i)
                )
    return False


def _indexed_by(e: Value, i: Value, loop: Loop) -> bool:
    for b in loop.blocks:
        for x in b.instrs:
            if isinstance(x, Elem) and x.dest is e:
                return x.indices == [i] and not isinstance(x.indices[0], Const)
    return False


def _overwritten(f: Function) -> bool:
    """Remove stores after which every element is written before any is
    read (see the module docstring)."""
    escaping, array_of = _escaping(f)
    dom = Dominators(f)
    covering: dict[Block, tuple[Array, set[Block]]] = {}
    for loop in loops(dom):
        a = _covers(loop, dom, array_of)
        if a is not None and a not in escaping:
            covering[loop.header] = (a, loop.blocks)
    stored = {
        array_of[i.elem]
        for b in f.blocks
        for i in b.instrs
        if isinstance(i, Store) and i.elem in array_of
    }
    changed = False
    for a in sorted(stored - escaping, key=lambda a: a.hint):
        changed |= _overwritten_array(f, dom, a, covering, array_of)
    return changed


def _overwritten_array(
    f: Function,
    dom: Dominators,
    a: Array,
    covering: dict[Block, tuple[Array, set[Block]]],
    array_of: dict[Value, Array],
) -> bool:
    def reads(x: Instr) -> bool:
        return (
            (isinstance(x, Load) and array_of.get(x.elem) is a)
            or (isinstance(x, CopyArray) and x.src is a)
            or (isinstance(x, Call) and a in x.args)
        )

    def edge(b: Block, s: Block) -> bool:
        c = covering.get(s)
        if c is not None and c[0] is a and b not in c[1]:
            return True
        return entry[s]

    def walk(b: Block, fact: bool, dead: set[int] | None = None) -> bool:
        for x in reversed(b.instrs):
            if reads(x):
                fact = False
            elif isinstance(x, CopyArray) and x.dest is a and not x.dest_indices:
                fact = True  # the whole array, overwritten
            elif (
                fact
                and dead is not None
                and isinstance(x, Store)
                and array_of.get(x.elem) is a
            ):
                dead.add(id(x))
        return fact

    def out(b: Block) -> bool:
        # Where the function ends, its own arrays are gone: a run of the
        # program starts with their initialization again.
        return all(edge(b, s) for s in b.successors())

    # The greatest fixed point: a cycle with no read keeps the fact.
    entry = {b: True for b in f.blocks}
    changed = True
    while changed:
        changed = False
        for b in reversed(dom.rpo):
            new = walk(b, out(b))
            if new != entry[b]:
                entry[b] = new
                changed = True
    dead: set[int] = set()
    for b in dom.rpo:
        walk(b, out(b), dead)
        b.instrs = [x for x in b.instrs if id(x) not in dead]
    return bool(dead)


def lse(f: Function, summaries: dict[str, Summary] | None = None) -> bool:
    """Forward stored and loaded values, and remove dead stores. Without
    ``summaries``, a call may write every array passed to it."""
    elements = _Elements(f)
    changed = _forward(f, elements, summaries)
    changed |= _dead_stores(f, elements)
    changed |= _dead_arrays(f)
    changed |= _unread_elements(f, elements)
    changed |= _overwritten(f)
    return changed


__all__ = ("Key", "lse", "may_alias")
