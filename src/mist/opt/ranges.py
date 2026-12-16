"""Numeric range analysis (OPTIMIZE.md §7, O10).

Each ``number`` SSA value gets an interval ``[lo, hi]`` and an integer flag.
A value with a range is known not to be ``null`` (O4), so every rule here
gives a range only when the result is certainly a finite number:

- both bounds are always finite. An operation whose bound would overflow has
  no range, because MLOG would hold ``null`` (OPTIMIZE.md §2);
- a division, ``idiv`` or ``mod`` by a range containing 0 has no range;
- ``pow``, loads, calls and Mindustry operations have no range, except
  ``rand(x)`` for a positive ``x``: from 0 up to, not including, ``x``.

Facts learned from a branch are not stored on the value, because an SSA
value has one range everywhere (I8). :meth:`Ranges.at` gives the range of a
value in a block, narrowed by the conditions of the branches that dominate
the block. Those narrowed ranges are also what the operations in the block
see, so ``i + 1`` in the body of ``while i < 10`` gets ``[1, 10]``.

A fact about the result of an operation also bounds its operand: in the
body of ``while p * p <= 1023``, ``p`` is at most 31. Only when both the
operand and the result have ranges: a ``null`` operand reads as 0, and a
result that overflowed is ``null``, which passes ``null <= 1023``. The
derived bound is rounded outward, so it holds for the rounded arithmetic
MLOG does, not just the mathematical one (:meth:`Ranges._derived`).

Block parameters join the ranges of their incoming arguments. A parameter
whose range keeps growing is widened to the next threshold (the constants
the function compares with, and their neighbors), then to no range, so the
analysis always ends. Growth doesn't count while a value defined before the
parameter's block (one that dominates it) is still changing: in nested
loops, an inner counter grows with the outer one until that one settles,
and widening it then would lose a bound it reaches on its own. This still
ends: the values before a loop change finitely often, by induction on the
nesting, as the outermost ones depend on no loop. Ranges already on values, such as the ones lowering
seeds on ``for`` counters (I8), stay true, so each result is intersected
with them.
"""

from __future__ import annotations

import bisect
import math
from collections.abc import Callable
from typing import override

from mist.ir.nodes import (
    Block,
    Branch,
    Cmp,
    Const,
    Copy,
    Edge,
    Elem,
    Function,
    Instr,
    Mindustry,
    Op,
    Operand,
    OpKind,
    Range,
    Symbol,
    TextRead,
    Undef,
    Value,
)
from mist.numbers import EQUAL_TOLERANCE
from mist.opt.dom import Dominators, loops
from mist.semantics.types import NUMBER

LONG = 2.0**63
"""The range of MLOG's 64-bit bitwise results."""

WIDEN_AFTER = 2
"""How many times a parameter's range may grow before it is widened."""
WIDEN_FASTER = 16
"""How many times a range is widened to the next threshold before it skips
some, twice as many each time: an unrolled loop can leave hundreds."""
# Past this many sweeps, growth always counts (a backstop: the waiting rule
# ends on its own, see the module docstring).
PATIENT_SWEEPS = 100


class _Bottom:
    @override
    def __repr__(self) -> str:
        return "BOTTOM"


BOTTOM = _Bottom()
"""Not computed yet. ``None`` means no range: possibly ``null``."""
type Lattice = Range | None | _Bottom


def _make(lo: float, hi: float, integer: bool) -> Range | None:
    """A range, or ``None`` if a bound isn't finite."""
    lo, hi = _float(lo), _float(hi)
    if integer:
        lo, hi = (
            math.ceil(lo) if math.isfinite(lo) else lo,
            (math.floor(hi) if math.isfinite(hi) else hi),
        )
    if not (math.isfinite(lo) and math.isfinite(hi)) or lo > hi:
        return None
    return Range(lo, hi, integer)


def _float(v: float) -> float:
    """``v`` as a double: an integer bound past the largest double (from
    exact integer arithmetic) is infinite, so it gives no range."""
    try:
        return float(v)
    except OverflowError:
        return math.inf if v > 0 else -math.inf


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


def _corners(
    f: Callable[[float, float], float], a: Range, b: Range
) -> tuple[float, float] | None:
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
            if integer:
                m -= 1  # |a % b| ≤ |b| − 1 for integers
            if a.lo >= 0:
                return _make(0, min(a.hi, m), integer)
            if a.hi <= 0:
                return _make(max(a.lo, -m), 0, integer)
            return _make(max(a.lo, -m), min(a.hi, m), integer)
        case OpKind.FLOOR:
            (a,) = rs
            return _make(math.floor(a.lo), math.floor(a.hi), True)
        case OpKind.CEIL:
            (a,) = rs
            return _make(math.ceil(a.lo), math.ceil(a.hi), True)
        case OpKind.ABS:
            (a,) = rs
            lo = 0.0 if a.lo <= 0 <= a.hi else min(abs(a.lo), abs(a.hi))
            return _make(lo, max(abs(a.lo), abs(a.hi)), a.integer)
        case OpKind.MIN:
            a, b = rs
            return _make(min(a.lo, b.lo), min(a.hi, b.hi), a.integer and b.integer)
        case OpKind.MAX:
            a, b = rs
            return _make(max(a.lo, b.lo), max(a.hi, b.hi), a.integer and b.integer)
    return None


def rand_range(x: Range | None) -> Range | None:
    """``op rand`` is ``nextDouble() * x`` with ``nextDouble()`` in [0, 1):
    for a positive ``x``, the rounded product is still below ``x`` (it is
    at least half an ulp below), so the result is at most the double just
    below the largest ``x``."""
    if x is None or x.lo <= 0:
        return None
    return Range(0.0, math.nextafter(x.hi, 0.0), False)


def _slack(v: float, *inputs: float) -> float:
    # Wider than the rounding of the operation and of the bound's own
    # arithmetic: a few ulps of the largest magnitude involved (a
    # difference can cancel), and never 0.
    return (abs(v) + sum(abs(i) for i in inputs)) * 2.0**-48 + 2.0**-1000


def _up(v: float, *inputs: float) -> float:
    return v + _slack(v, *inputs)


def _down(v: float, *inputs: float) -> float:
    return v - _slack(v, *inputs)


def _narrow(r: Range, cmp: Cmp, bound: Range) -> Range:
    """Narrow ``r`` with the fact ``value cmp bound``. Ordering comparisons
    are exact in MLOG; ``equal`` has a tolerance and isn't used."""
    lo, hi = r.lo, r.hi
    match cmp:
        case Cmp.LESS_THAN:
            top = bound.hi
            if r.integer:
                top = float(math.ceil(top) - 1)
            hi = min(hi, top)
        case Cmp.LESS_THAN_EQ:
            hi = min(hi, bound.hi)
        case Cmp.GREATER_THAN:
            bottom = bound.lo
            if r.integer:
                bottom = float(math.floor(bottom) + 1)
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
        self.constants: dict[int, tuple[Operand, Range | None]] = {}
        """``constant_range`` of each operand that isn't a value, by
        ``id``, kept with the operand: computed once."""
        self.grown: dict[Value, int] = {}
        self.thresholds = self._thresholds()
        self.def_block: dict[Value, Block] = {}
        for b in f.blocks:
            for v in b.params:
                self.def_block[v] = b
            for i in b.instrs:
                for d in i.defs():
                    self.def_block[d] = b
        # The blocks whose values changed in this sweep and the last one.
        self.changed_in: set[Block] = set()
        self.changed_before: set[Block] = set()
        self.defs: dict[Value, Op] = {
            i.dest: i for b in f.blocks for i in b.instrs if isinstance(i, Op)
        }
        # The branch conditions known to hold on entry to each block. A
        # block's immediate dominator comes before it in reverse postorder.
        self.facts: dict[Block, list[tuple[Cmp, Operand, Operand]]] = {}
        for b in self.dom.rpo:
            parent = self.dom.idom[b]
            self.facts[b] = self._fact(b) + (
                self.facts[parent] if parent is not None else []
            )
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
        hit = self.constants.get(id(x))
        if hit is None or hit[0] is not x:
            hit = self.constants[id(x)] = (x, constant_range(x))
        return hit[1]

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
            for c, t, other in ((cmp, left, right), (_FLIPPED[cmp], right, left)):
                r = self._derived(r, x, c, t, other)
            return r
        return r if bound is None else _narrow(r, cmp, bound)

    def _derived(
        self, r: Range, x: Value, cmp: Cmp, t: Operand, other: Operand
    ) -> Range:
        """Narrow ``x``'s range ``r`` with the fact ``t cmp other``, where
        ``t`` is an operation on ``x``: ``x * x``, ``x + k``, ``k + x``,
        ``x - k``, ``k - x`` or ``x * c`` for a positive constant ``c``.
        Both ``t`` and ``k`` must have ranges, so neither is ``null`` and
        ``t`` didn't overflow."""
        d = self.defs.get(t) if isinstance(t, Value) else None
        if d is None or x not in d.args:
            return r
        bound = self.of(other)
        t_range = self.of(t)
        if bound is None or t_range is None:
            return r
        # An integer result below 2^53 was computed exactly (its operands
        # are integers too, or it couldn't be): a strict comparison is the
        # non-strict one with the next integer, and no rounding is needed.
        exact = t_range.integer and max(abs(t_range.lo), abs(t_range.hi)) < 2.0**53
        if exact and cmp is Cmp.LESS_THAN:
            cmp, bound = (
                Cmp.LESS_THAN_EQ,
                Range(bound.lo, math.ceil(bound.hi) - 1, True),
            )
        elif exact and cmp is Cmp.GREATER_THAN:
            cmp, bound = (
                Cmp.GREATER_THAN_EQ,
                Range(math.floor(bound.lo) + 1, bound.hi, True),
            )
        if cmp is Cmp.EQUAL and not (exact and bound.integer):
            # MLOG's equal holds for numbers less than 1e-6 apart.
            bound = Range(
                _down(bound.lo - EQUAL_TOLERANCE), _up(bound.hi + EQUAL_TOLERANCE)
            )
            exact = False
        up = (lambda v, *_: v) if exact else _up
        down = (lambda v, *_: v) if exact else _down
        if cmp in (Cmp.LESS_THAN, Cmp.LESS_THAN_EQ, Cmp.EQUAL):
            upper: float | None = bound.hi  # t <= upper
        else:
            upper = None
        if cmp in (Cmp.GREATER_THAN, Cmp.GREATER_THAN_EQ, Cmp.EQUAL):
            lower: float | None = bound.lo  # t >= lower
        else:
            lower = None
        lo, hi = -math.inf, math.inf
        a, b = d.args
        match d.kind:
            case OpKind.MUL if a is x and b is x:
                if upper is not None and upper >= 0:
                    if exact:
                        s = math.isqrt(math.floor(upper))
                    else:
                        s = up(math.sqrt(upper))
                    lo, hi = -s, s
            case OpKind.ADD | OpKind.SUB | OpKind.MUL:
                k_operand = b if a is x else a
                k = self.of(k_operand)
                if k is None or k_operand is x:
                    return r
                if d.kind is OpKind.ADD:  # x = t - k
                    if upper is not None:
                        hi = up(upper - k.lo, upper, k.lo)
                    if lower is not None:
                        lo = down(lower - k.hi, lower, k.hi)
                elif d.kind is OpKind.SUB and a is x:  # x = t + k
                    if upper is not None:
                        hi = up(upper + k.hi, upper, k.hi)
                    if lower is not None:
                        lo = down(lower + k.lo, lower, k.lo)
                elif d.kind is OpKind.SUB:  # t = k - x, so x = k - t
                    if upper is not None:
                        lo = down(k.lo - upper, k.lo, upper)
                    if lower is not None:
                        hi = up(k.hi - lower, k.hi, lower)
                elif k.lo == k.hi and k.lo > 0:  # x = t / c
                    if upper is not None:
                        hi = up(upper / k.lo, upper)
                    if lower is not None:
                        lo = down(lower / k.lo, lower)
            case _:
                return r
        if math.isfinite(hi):
            r = _narrow(r, Cmp.LESS_THAN_EQ, Range(hi, hi, False))
        if math.isfinite(lo):
            r = _narrow(r, Cmp.GREATER_THAN_EQ, Range(lo, lo, False))
        return r

    def _fact(self, a: Block) -> list[tuple[Cmp, Operand, Operand]]:
        """The condition that holds in ``a`` if it is entered only through
        one edge of a branch; the conditions that hold in a block are those
        of each block that dominates it, itself first. Back edges into a
        loop header don't count: they are reached only through the header,
        so through that edge first, and SSA values don't change on the
        way."""
        if a is self.f.entry:
            return []
        preds = [p for p in self.dom.preds[a] if not self.dom.dominates(a, p)]
        if len(preds) == 1:
            t = preds[0].terminator
            if isinstance(t, Branch) and t.then.target is not t.otherwise.target:
                cmp = t.cmp if t.then.target is a else t.cmp.negate()
                return [(cmp, t.left, t.right)]
        return []

    def _thresholds(self) -> list[float]:
        found: set[float] = set()
        looped: set[Value] = set()
        for loop in loops(self.dom):
            for b in loop.blocks:
                looped.update(b.params)
                for i in b.instrs:
                    looped.update(i.defs())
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
                elif (
                    isinstance(x, Value)
                    and x.range is not None
                    and isinstance(t, Branch)
                    and x not in looped
                ):
                    # A loop bound of known range: a counter tested against it
                    # stops at that range's ends. Only the ends themselves,
                    # and only for values computed outside loops, whose
                    # ranges no widening produced: thresholds derived from
                    # thresholds would never settle.
                    found.update({x.range.lo, x.range.hi})
        return sorted(found)

    def _widen(self, old: Range, new: Range, times: int) -> Range | None:
        """``new`` with the bounds that grew moved out to a threshold: the
        next one, or past ``WIDEN_FASTER`` ``times`` one further out, but the
        last one before none."""
        lo, hi = new.lo, new.hi
        skip = 2 ** min(times - WIDEN_FASTER, 30) if times > WIDEN_FASTER else 0
        if lo < old.lo:
            n = bisect.bisect_right(self.thresholds, lo) - 1
            lo = self.thresholds[max(n - skip, 0)] if n >= 0 else -math.inf
        if hi > old.hi:
            n = bisect.bisect_left(self.thresholds, hi)
            last = len(self.thresholds) - 1
            hi = self.thresholds[min(n + skip, last)] if n <= last else math.inf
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
        block = self.def_block.get(v)
        if block is not None:
            self.changed_in.add(block)
        if widen and merged is not None and not self._before_changed(block):
            self.grown[v] = self.grown.get(v, 0) + 1
            if self.grown[v] > WIDEN_AFTER:
                merged = meet(self._widen(old, merged, self.grown[v]), v.range)
        self.value[v] = merged
        return True

    def _before_changed(self, block: Block | None) -> bool:
        """Whether a value defined in a block strictly dominating ``block``
        changed in this sweep or the last one."""
        if block is None or self.sweeps > PATIENT_SWEEPS:
            return False
        return any(
            c is not block and self.dom.reachable(c) and self.dom.dominates(c, block)
            for c in self.changed_in | self.changed_before
        )

    def _solve(self) -> None:
        changed = True
        self.sweeps = 0
        while changed:
            self.sweeps += 1
            self.changed_before, self.changed_in = self.changed_in, set()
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

    def _visit(self, i: Instr, b: Block) -> bool:
        match i:
            case Copy(dest=d, src=s) if d.type == NUMBER:
                return self._set(d, self.at(s, b))
            case Op(dest=d, kind=kind, args=args) if d.type == NUMBER:
                return self._set(d, apply(kind, [self.at(a, b) for a in args]))
            case TextRead(dest=d, codes=codes, index=x) if d.type == NUMBER:
                # Past the string's ends the result is ``null``: no range.
                # After a bounds check, storage selection gave it one, which
                # ``_set`` keeps.
                r = self.at(x, b)
                inside = r is not None and -1 < r.lo and r.hi < len(codes)
                codes_range = Range(min(codes), max(codes), True)
                return self._set(d, codes_range if inside else d.range)
            case Mindustry(dests=[d], name="rand", args=[x]):
                return self._set(d, rand_range(self.at(x, b)))
            case Mindustry(dests=[d], name="builtin", args=[Symbol(name=name)]) if (
                name in BUILTIN_RANGES
            ):
                return self._set(d, BUILTIN_RANGES[name])
        changed = False
        for d in i.defs():
            if d.type == NUMBER and d not in self.value:
                self.value[d] = d.range
                changed = True
        return changed


BUILTIN_RANGES: dict[str, Range] = {
    # Counts kept by the game as Java ints (``LogicBlock``): never negative,
    # never fractional, never null.
    "links": Range(0, 2**31 - 1, True),
    "ipt": Range(0, 2**31 - 1, True),
}
"""Ranges of built-in variables that are facts of the game (OPTIMIZE.md O10)."""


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


_ALWAYS_INTEGRAL = frozenset(
    {
        OpKind.FLOOR,
        OpKind.CEIL,
        OpKind.IDIV,
        OpKind.BIT_AND,
        OpKind.BIT_OR,
        OpKind.BIT_XOR,
        OpKind.BIT_NOT,
        OpKind.SHL,
        OpKind.SHR,
    }
)
_INTEGRAL_OF_INTEGRAL = frozenset(
    {
        OpKind.ADD,
        OpKind.SUB,
        OpKind.MUL,
        OpKind.MOD,
        OpKind.NEG,
        OpKind.ABS,
        OpKind.MIN,
        OpKind.MAX,
    }
)


def integral_values(f: Function) -> set[Value]:
    """The ``number`` values that are always an integer or ``null``, however
    large: weaker than a range, which a value that may grow without bound
    doesn't get. A sum or product of integers rounds to an integer, as every
    double from 2^53 up is one; one that overflows is ``null``, which the
    next operation reads as 0."""
    defs: dict[Value, Instr] = {
        i_d: i for b in f.blocks for i in b.instrs for i_d in i.defs()
    }
    incoming: dict[Value, list[Operand]] = {}
    for b in f.blocks:
        assert b.terminator is not None
        for e in b.terminator.edges():
            for p, a in zip(e.target.params, e.args, strict=True):
                incoming.setdefault(p, []).append(a)
    found = {v for v in [*defs, *incoming] if v.type == NUMBER}
    known = {v for v in found if v.range is not None and v.range.integer}
    known |= {
        p
        for p in f.params
        if isinstance(p, Value) and p.range is not None and p.range.integer
    }

    def integral(x: Operand) -> bool:
        match x:
            case Const(value=value):
                return isinstance(value, (int, float)) and float(value).is_integer()
            case Value():
                return x in known or x in found
        return isinstance(x, Undef)  # an undef is never read

    def holds(v: Value) -> bool:
        if v in incoming:
            return all(integral(a) for a in incoming[v])
        match defs.get(v):
            case Copy(src=s):
                return integral(s)
            case TextRead():
                return True
            case Op(kind=kind, args=args):
                return kind in _ALWAYS_INTEGRAL or (
                    kind in _INTEGRAL_OF_INTEGRAL and all(integral(a) for a in args)
                )
        return False

    # Every value is taken to be one until something shows it isn't: around
    # a loop, a counter is an integer because it starts as one and stays one.
    changed = True
    while changed:
        out = {v for v in found if v not in known and not holds(v)}
        found -= out
        changed = bool(out)
    return found | known
