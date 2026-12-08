"""Numeric range analysis (OPTIMIZE.md §7, O10).

Each ``number`` SSA value gets an interval ``[lo, hi]`` and an integer flag.
A value with a range is known not to be ``null`` (O4), so every rule here
gives a range only when the result is certainly a finite number:

- both bounds are always finite. An operation whose bound would overflow has
  no range, because MLOG would hold ``null`` (OPTIMIZE.md §2);
- a division, ``idiv`` or ``mod`` by a range containing 0 has no range;
- ``pow``, loads, calls and Mindustry operations have no range.

Facts learned from a branch are not stored on the value, because an SSA
value has one range everywhere (I8). :meth:`Ranges.at` gives the range of a
value in a block, narrowed by the conditions of the branches that dominate
the block. Those narrowed ranges are also what the operations in the block
see, so ``i + 1`` in the body of ``while i < 10`` gets ``[1, 10]``.

Block parameters join the ranges of their incoming arguments. A parameter
whose range keeps growing is widened to the next threshold (the constants
the function compares with, and their neighbors), then to no range, so the
analysis always ends. Ranges already on values, such as the ones lowering
seeds on ``for`` counters (I8), stay true, so each result is intersected
with them.
"""

from __future__ import annotations

import bisect
import math

from mist.ir.nodes import (
    Block,
    Branch,
    Cmp,
    Const,
    Copy,
    Edge,
    Elem,
    Function,
    Op,
    Operand,
    OpKind,
    Range,
    Undef,
    Value,
)
from mist.opt.dom import Dominators
from mist.semantics.types import NUMBER

LONG = 2.0**63
"""The range of MLOG's 64-bit bitwise results."""

WIDEN_AFTER = 2
"""How many times a parameter's range may grow before it is widened."""


class _Bottom:
    def __repr__(self) -> str:
        return "BOTTOM"


BOTTOM = _Bottom()
"""Not computed yet. ``None`` means no range: possibly ``null``."""
type Lattice = Range | None | _Bottom


def _make(lo: float, hi: float, integer: bool) -> Range | None:
    """A range, or ``None`` if a bound isn't finite."""
    if integer:
        lo, hi = (
            math.ceil(lo) if math.isfinite(lo) else lo,
            (math.floor(hi) if math.isfinite(hi) else hi),
        )
    if not (math.isfinite(lo) and math.isfinite(hi)) or lo > hi:
        return None
    return Range(lo, hi, integer)


def constant_range(c: Operand) -> Range | None:
    if (
        isinstance(c, Const)
        and c.type == NUMBER
        and isinstance(c.value, (int, float))
        and not isinstance(c.value, bool)
        and math.isfinite(c.value)
    ):
        return Range(c.value, c.value, float(c.value).is_integer())
    return None


def join(a: Range, b: Range) -> Range:
    return Range(min(a.lo, b.lo), max(a.hi, b.hi), a.integer and b.integer)


def meet(a: Range | None, b: Range | None) -> Range | None:
    """The intersection of two true facts; ``None`` is no fact."""
    if a is None:
        return b
    if b is None:
        return a
    r = _make(max(a.lo, b.lo), min(a.hi, b.hi), a.integer or b.integer)
    # Disjoint facts only happen in unreachable code: keep either.
    return r if r is not None else a


def _corners(f, a: Range, b: Range) -> tuple[float, float] | None:
    try:
        values = [f(x, y) for x in (a.lo, a.hi) for y in (b.lo, b.hi)]
    except OverflowError, ZeroDivisionError:
        return None
    return min(values), max(values)


def apply(kind: OpKind, args: list[Range | None]) -> Range | None:
    """The range of ``kind`` applied to operands with ``args`` ranges."""
    if kind in (OpKind.BIT_AND, OpKind.BIT_OR, OpKind.BIT_XOR, OpKind.SHL, OpKind.SHR):
        # Bitwise operators truncate to 64-bit integers, null reading as 0,
        # so their result is always a finite integer.
        if kind is OpKind.BIT_AND:
            for r in args:
                if r is not None and r.lo >= 0 and r.hi < LONG:
                    return Range(0, math.trunc(r.hi), True)
        return Range(-LONG, LONG, True)
    if kind is OpKind.BIT_NOT:
        (a,) = args
        if a is not None and -LONG < a.lo and a.hi < LONG:
            return Range(-math.trunc(a.hi) - 1, -math.trunc(a.lo) - 1, True)
        return Range(-LONG, LONG, True)
    if any(r is None for r in args):
        return None
    rs: list[Range] = [r for r in args if r is not None]
    match kind:
        case OpKind.NEG:
            (a,) = rs
            return _make(-a.hi, -a.lo, a.integer)
        case OpKind.ADD:
            a, b = rs
            return _make(a.lo + b.lo, a.hi + b.hi, a.integer and b.integer)
        case OpKind.SUB:
            a, b = rs
            return _make(a.lo - b.hi, a.hi - b.lo, a.integer and b.integer)
        case OpKind.MUL:
            a, b = rs
            c = _corners(lambda x, y: x * y, a, b)
            return None if c is None else _make(*c, a.integer and b.integer)
        case OpKind.DIV | OpKind.IDIV:
            a, b = rs
            if b.lo <= 0 <= b.hi:
                return None
            c = _corners(lambda x, y: x / y, a, b)
            if c is None:
                return None
            if kind is OpKind.IDIV:
                return _make(math.floor(c[0]), math.floor(c[1]), True)
            return _make(*c, False)
        case OpKind.MOD:
            a, b = rs
            if b.lo <= 0 <= b.hi:
                return None
            m = max(abs(b.lo), abs(b.hi))
            integer = a.integer and b.integer
            if a.lo >= 0:
                return _make(0, min(a.hi, m), integer)
            if a.hi <= 0:
                return _make(max(a.lo, -m), 0, integer)
            return _make(max(a.lo, -m), min(a.hi, m), integer)
    return None


def _narrow(r: Range, cmp: Cmp, bound: Range) -> Range:
    """Narrow ``r`` with the fact ``value cmp bound``. Ordering comparisons
    are exact in MLOG; ``equal`` has a tolerance and isn't used."""
    lo, hi = r.lo, r.hi
    match cmp:
        case Cmp.LESS_THAN:
            top = bound.hi
            if r.integer:
                top = math.ceil(top) - 1
            hi = min(hi, top)
        case Cmp.LESS_THAN_EQ:
            hi = min(hi, bound.hi)
        case Cmp.GREATER_THAN:
            bottom = bound.lo
            if r.integer:
                bottom = math.floor(bottom) + 1
            lo = max(lo, bottom)
        case Cmp.GREATER_THAN_EQ:
            lo = max(lo, bound.lo)
        case _:
            return r
    narrowed = _make(lo, hi, r.integer)
    return narrowed if narrowed is not None else r


_FLIPPED = {
    Cmp.LESS_THAN: Cmp.GREATER_THAN,
    Cmp.LESS_THAN_EQ: Cmp.GREATER_THAN_EQ,
    Cmp.GREATER_THAN: Cmp.LESS_THAN,
    Cmp.GREATER_THAN_EQ: Cmp.LESS_THAN_EQ,
    Cmp.EQUAL: Cmp.EQUAL,
    Cmp.NOT_EQUAL: Cmp.NOT_EQUAL,
}


class Ranges:
    """The ranges of a function's ``number`` values."""

    def __init__(self, f: Function, dom: Dominators | None = None):
        self.f = f
        self.dom = dom or Dominators(f)
        self.value: dict[Value, Lattice] = {}
        self.grown: dict[Value, int] = {}
        self.thresholds = self._thresholds()
        # The branch conditions known to hold on entry to each block.
        self.facts: dict[Block, list[tuple[Cmp, Operand, Operand]]] = {}
        for b in self.dom.rpo:
            self.facts[b] = self._facts(b)
        for p in f.params:
            if isinstance(p, Value):
                self.value[p] = p.range
        self._solve()

    # Queries.

    def of(self, x: Operand) -> Range | None:
        """The range of ``x`` everywhere."""
        if isinstance(x, Value):
            r = self.value.get(x, x.range)
            return None if isinstance(r, _Bottom) else r
        return constant_range(x)

    def at(self, x: Operand, block: Block) -> Range | None:
        """The range of ``x`` in ``block``: narrowed by the branches that
        dominate it. Only a value that can't be ``null`` is narrowed:
        ``null < 10`` holds, since ``null`` reads as 0."""
        r = self.of(x)
        if r is None or not isinstance(x, Value):
            return r
        for cmp, left, right in self.facts.get(block, []):
            r = self._apply_fact(r, x, cmp, left, right)
        return r

    def on_edge(self, x: Operand, block: Block, edge: Edge) -> Range | None:
        """The range of ``x`` passed along ``edge`` out of ``block``."""
        r = self.at(x, block)
        t = block.terminator
        if r is None or not isinstance(x, Value) or not isinstance(t, Branch):
            return r
        cmp = t.cmp if edge is t.then else t.cmp.negate()
        return self._apply_fact(r, x, cmp, t.left, t.right)

    def in_bounds(self, elem: Elem, block: Block) -> bool:
        """Whether every index of ``elem`` is in range in ``block`` once
        truncated (IR.md §4.2)."""
        for index, size in zip(elem.indices, elem.array.dims, strict=True):
            r = self.at(index, block)
            # Truncation toward zero: anything above -1 truncates to >= 0.
            if r is None or not (r.lo > -1 and r.hi < size):
                return False
        return True

    # The analysis.

    def _apply_fact(
        self, r: Range, x: Value, cmp: Cmp, left: Operand, right: Operand
    ) -> Range:
        if left is x and right is not x:
            bound = self.of(right)
        elif right is x and left is not x:
            bound, cmp = self.of(left), _FLIPPED[cmp]
        else:
            return r
        return r if bound is None else _narrow(r, cmp, bound)

    def _facts(self, b: Block) -> list[tuple[Cmp, Operand, Operand]]:
        """The conditions that hold in ``b``: those of each dominating block
        entered only through one edge of a branch."""
        facts = []
        a: Block | None = b
        while a is not None:
            preds = self.dom.preds[a]
            if a is not self.f.entry and len(preds) == 1:
                t = preds[0].terminator
                if isinstance(t, Branch) and t.then.target is not t.otherwise.target:
                    cmp = t.cmp if t.then.target is a else t.cmp.negate()
                    facts.append((cmp, t.left, t.right))
            a = self.dom.idom[a]
        return facts

    def _thresholds(self) -> list[float]:
        found: set[float] = set()
        for b in self.f.blocks:
            t = b.terminator
            operands = [t.left, t.right] if isinstance(t, Branch) else []
            for i in b.instrs:
                if isinstance(i, Op):
                    operands.extend(i.args)
            for x in operands:
                r = constant_range(x)
                if r is not None:
                    c = r.lo
                    found.update({c, c - 1, c + 1, math.floor(c), math.ceil(c)})
        return sorted(found)

    def _widen(self, old: Range, new: Range) -> Range | None:
        lo, hi = new.lo, new.hi
        if lo < old.lo:
            n = bisect.bisect_right(self.thresholds, lo) - 1
            lo = self.thresholds[n] if n >= 0 else -math.inf
        if hi > old.hi:
            n = bisect.bisect_left(self.thresholds, hi)
            hi = self.thresholds[n] if n < len(self.thresholds) else math.inf
        return _make(lo, hi, new.integer)

    def _set(self, v: Value, new: Range | None, widen: bool = False) -> bool:
        new = meet(new, v.range)
        old = self.value.get(v, BOTTOM)
        if isinstance(old, _Bottom):
            self.value[v] = new
            return True
        if old is None:
            return False
        merged = None if new is None else join(old, new)
        if merged == old:
            return False
        if widen and merged is not None:
            self.grown[v] = self.grown.get(v, 0) + 1
            if self.grown[v] > WIDEN_AFTER:
                merged = meet(self._widen(old, merged), v.range)
        self.value[v] = merged
        return True

    def _solve(self) -> None:
        changed = True
        while changed:
            changed = False
            for b in self.dom.rpo:
                for i in b.instrs:
                    if self._visit(i, b):
                        changed = True
                t = b.terminator
                assert t is not None
                for e in t.edges():
                    for p, a in zip(e.target.params, e.args, strict=True):
                        # An undef is never read; an argument not reached yet
                        # (around a back edge) adds nothing so far.
                        if p.type != NUMBER or isinstance(a, Undef):
                            continue
                        if isinstance(a, Value) and isinstance(
                            self.value.get(a, BOTTOM), _Bottom
                        ):
                            continue
                        if self._set(p, self.on_edge(a, b, e), widen=True):
                            changed = True

    def _visit(self, i, b: Block) -> bool:
        match i:
            case Copy(dest=d, src=s) if d.type == NUMBER:
                return self._set(d, self.at(s, b))
            case Op(dest=d, kind=kind, args=args) if d.type == NUMBER:
                return self._set(d, apply(kind, [self.at(a, b) for a in args]))
        changed = False
        for d in i.defs():
            if d.type == NUMBER and d not in self.value:
                self.value[d] = d.range
                changed = True
        return changed


def range_analysis(f: Function) -> bool:
    """Store each value's range on it, and mark ``elem`` instructions whose
    indices are proven in range as unchecked. Returns whether any range or
    mark changed."""
    ranges = Ranges(f)
    changed = False
    for v, r in ranges.value.items():
        if isinstance(r, _Bottom) or r is None or r == v.range:
            continue
        v.range = r
        changed = True
    for b in ranges.dom.rpo:
        for i in b.instrs:
            if isinstance(i, Elem) and i.checked and ranges.in_bounds(i, b):
                i.checked = False
                changed = True
    return changed
