"""Algebraic identities that need a non-null operand (OPTIMIZE.md §2, O4),
and branches on a stored comparison.

``x + 0`` and ``x * 1`` are ``x`` only if ``x`` isn't ``null`` at run time:
``null + 0`` is ``0``, which prints differently from ``null``. A value is
known not to be ``null`` when it is a constant or has a range (O10).

A chain of constant steps, ``(y + 1) + 2`` or ``(y * 2) * 3``, becomes one
step, ``y + 3`` or ``y * 6``, when both round the same: for additions, an
integer ``y`` whose sums all stay within 2^53; for products, an integer
``y`` whose products do, or a step by a power of two, which only scales
(O14). Bitwise ``|``, ``&`` and ``^`` chain the same way when ``y`` has a
range within ``[-2^53, 2^53)`` and the constants are integers there. The
first step stays if anything else uses it.

``floor(x / d)`` becomes ``idiv x d`` when ``x / d`` is surely finite
(O16): MLOG's ``idiv`` is ``Math.floor(x / d)`` over the same double
quotient, and only an infinite quotient tells them apart, ``floor`` of the
stored ``null`` being ``0`` where ``idiv`` keeps ``null``. The divisor must
be a constant or a ranged value that excludes 0, and either at least 1 in
magnitude or small enough that the dividend's finite range can't overflow.
The division stays if anything else uses it.

A branch on ``b == true`` where ``b = a < c`` branches on ``a < c`` itself,
through any ``not``: ``op`` and ``jump`` compare with the same functions
(``LogicOp``/``ConditionOp``), so the jump is the same instruction count
and the ``op`` becomes dead once no other use needs ``b``.

A branch on one bit, ``b == true`` where ``b = (w shr k) and 1`` with a
constant ``k`` from 1 to 52, as a packed ``bool`` is read (STORAGE.md
§5.5), branches on ``(w and 2^k) != 0``: ``shr`` and ``and`` both truncate
to a long, so bit ``k`` is the same, and the ``shr`` goes (O9). Only when
nothing else uses ``b`` or the shifted word: elsewhere ``b`` must stay the
``bool`` 0 or 1 (CODEGEN.md G2).

A sensed team compared with a team constant other than ``@derelict``
compares the id ``sensor`` gave instead (O9, MINDUSTRY.md W3), so the
``lookup`` goes if nothing else needs the ``Team``. ``null`` reads as id 0,
which is ``@derelict``'s: that one is compared as a team.
"""

from __future__ import annotations

import math
import operator
from collections import Counter

from mist.ir.nodes import (
    Branch,
    Cmp,
    Const,
    Copy,
    Function,
    Mindustry,
    Op,
    Operand,
    OpKind,
    Symbol,
    Undef,
    Value,
)
from mist.opt.fold import is_number
from mist.semantics.mindustry import TEAM_OF, TEAMS
from mist.semantics.types import BOOL, NUMBER

_COMPARISONS = frozenset(
    {
        OpKind.EQUAL,
        OpKind.NOT_EQUAL,
        OpKind.LESS_THAN,
        OpKind.LESS_THAN_EQ,
        OpKind.GREATER_THAN,
        OpKind.GREATER_THAN_EQ,
    }
)


def _not_null(x: Operand) -> bool:
    if isinstance(x, Const):
        return x.type == NUMBER
    return isinstance(x, Value) and x.range is not None


def _identity(i: Op) -> Operand | None:
    """The operand ``i`` always equals, if an identity applies."""
    if len(i.args) != 2:
        return None
    a, b = i.args
    match i.kind:
        case OpKind.ADD:
            pairs = [(a, b), (b, a)]
            unit = 0
        case OpKind.MUL:
            pairs = [(a, b), (b, a)]
            unit = 1
        case OpKind.SUB:
            pairs = [(a, b)]
            unit = 0
        case OpKind.DIV:
            pairs = [(a, b)]
            unit = 1
        case OpKind.IDIV:
            # idiv also floors, so x idiv 1 is x only for integers.
            pairs = [(a, b)] if _integer(a) else []
            unit = 1
        case _:
            return None
    for x, c in pairs:
        if isinstance(c, Const) and is_number(c, unit) and _not_null(x):
            return x
    return None


def _integer(x: Operand) -> bool:
    if isinstance(x, Const):
        return isinstance(x.value, int)
    return isinstance(x, Value) and x.range is not None and x.range.integer


_EXACT = 2.0**53
"""Integers up to this size are exact doubles."""

_ADDITIVE = (OpKind.ADD, OpKind.SUB)


def _number(x: Operand) -> float | None:
    if isinstance(x, Const) and x.type == NUMBER and not isinstance(x.value, bool):
        return float(x.value)
    return None


def _step(i: Op) -> tuple[Value, float] | None:
    """``i`` as ``y + c`` (a subtraction adds ``-c``) or ``y * c``."""
    if len(i.args) != 2:
        return None
    a, b = i.args
    if isinstance(a, Value) and (c := _number(b)) is not None:
        return a, -c if i.kind is OpKind.SUB else c
    if i.kind is not OpKind.SUB and isinstance(b, Value):
        c = _number(a)
        if c is not None:
            return b, c
    return None


def _power_of_two(c: float) -> bool:
    """Whether ``c`` is ``±2^k`` with ``k >= 0``: multiplying by it is exact."""
    mantissa, exponent = math.frexp(abs(c))
    return mantissa == 0.5 and exponent >= 1


_BITWISE = {
    OpKind.BIT_OR: operator.or_,
    OpKind.BIT_AND: operator.and_,
    OpKind.BIT_XOR: operator.xor,
}


def _bit_constant(x: float) -> int | None:
    """``x`` as an integer in ``[-2^53, 2^53)``: there, bitwise operators,
    which work on longs, give results in the same range, which a double
    holds exactly."""
    return int(x) if x.is_integer() and -_EXACT <= x < _EXACT else None


def _reassociate_bits(i: Op, defs: dict[Value, Op]) -> bool:
    """Fold ``(y | c1) | c2`` into ``y | (c1 | c2)``, and the same for
    ``&`` and ``^``, when ``y`` has a range within ``[-2^53, 2^53)`` and
    the constants are integers there: every step then converts back to a
    double exactly, so one step equals two (O14)."""
    outer = _step(i)
    d = defs.get(outer[0]) if outer is not None else None
    if outer is None or d is None or d.kind is not i.kind:
        return False
    inner = _step(d)
    if inner is None:
        return False
    (y, c1), c2 = inner, outer[1]
    r = y.range
    first, second = _bit_constant(c1), _bit_constant(c2)
    if r is None or first is None or second is None:
        return False
    # Within the range, truncation to a long stays within it too.
    if not (-_EXACT <= r.lo and r.hi < _EXACT):
        return False
    i.args = [y, Const(_BITWISE[i.kind](first, second), NUMBER)]
    return True


def _reassociate(i: Op, defs: dict[Value, Op]) -> bool:
    """Fold ``(y op c1) op c2`` into ``y op (c1 op c2)`` where exact."""
    if i.kind in _BITWISE:
        return _reassociate_bits(i, defs)
    additive = i.kind in _ADDITIVE
    if not additive and i.kind is not OpKind.MUL:
        return False
    outer = _step(i)
    d = defs.get(outer[0]) if outer is not None else None
    if outer is None or d is None or (d.kind in _ADDITIVE) != additive:
        return False
    if not additive and d.kind is not OpKind.MUL:
        return False
    inner = _step(d)
    if inner is None:
        return False
    (y, c1), c2 = inner, outer[1]
    r = y.range
    if r is None or not (math.isfinite(r.lo) and math.isfinite(r.hi)):
        return False
    m = max(abs(r.lo), abs(r.hi))
    integers = r.integer and c1.is_integer() and c2.is_integer()
    if additive:
        s = c1 + c2
        if not integers or m + abs(c1) + abs(c2) > _EXACT:
            return False
        i.kind = OpKind.ADD
    else:
        s = c1 * c2
        if c1 == 0 or c2 == 0:
            return False
        exact = integers and m * abs(s) <= _EXACT
        scaled = (_power_of_two(c1) or (_power_of_two(c2) and r.integer)) and m * max(
            abs(c1), 1
        ) * max(abs(c2), 1) <= 2.0**1000
        if not (exact or scaled):
            return False
    i.args = [y, Const(int(s) if s.is_integer() and abs(s) <= _EXACT else s, NUMBER)]
    return True


_QUOTIENT_LIMIT = 2.0**1000
"""A bound on quotients that stays far from overflow, whatever the rounding."""


def _magnitudes(x: Operand) -> tuple[float, float] | None:
    """The least and greatest ``|x|`` can be, if ``x`` is a number that is
    never ``null``."""
    if isinstance(x, Value):
        r = x.range
        if r is None:
            return None
        lowest = 0.0 if r.lo <= 0 <= r.hi else min(abs(r.lo), abs(r.hi))
        return lowest, max(abs(r.lo), abs(r.hi))
    c = _number(x)
    return None if c is None else (abs(c), abs(c))


def _finite_quotient(dividend: Operand, divisor: Operand) -> bool:
    """Whether ``dividend / divisor`` is surely finite: the divisor is never
    0 (nor ``null``), and dividing can't overflow."""
    divisor_magnitudes = _magnitudes(divisor)
    if divisor_magnitudes is None or divisor_magnitudes[0] == 0:
        return False
    least_divisor = divisor_magnitudes[0]
    if least_divisor >= 1:
        # A finite dividend (``null`` reads as 0) only shrinks.
        return True
    dividend_magnitudes = _magnitudes(dividend)
    return (
        dividend_magnitudes is not None
        and dividend_magnitudes[1] <= _QUOTIENT_LIMIT * least_divisor
    )


def _floor_of_division(i: Op, defs: dict[Value, Op]) -> bool:
    """Turn ``floor(x / d)`` into ``idiv x d`` where both are the same
    (O16)."""
    if i.kind is not OpKind.FLOOR or not isinstance(i.args[0], Value):
        return False
    division = defs.get(i.args[0])
    if division is None or division.kind is not OpKind.DIV:
        return False
    dividend, divisor = division.args
    if not _finite_quotient(dividend, divisor):
        return False
    i.kind = OpKind.IDIV
    i.args = [dividend, divisor]
    return True


def _fuse_branch(t: Branch, defs: dict[Value, Op]) -> bool:
    """Branch on the comparison (or the negation) that defines the bool a
    branch tests. Returns whether ``t`` changed."""
    if t.cmp not in (Cmp.EQUAL, Cmp.NOT_EQUAL):
        return False
    v, c = (t.left, t.right) if isinstance(t.right, Const) else (t.right, t.left)
    if not (isinstance(c, Const) and c.type == BOOL and isinstance(v, Value)):
        return False
    truth = (t.cmp is Cmp.EQUAL) == bool(c.value)  # `then` iff v is truth
    through_not = False
    d = defs.get(v)
    while d is not None and d.kind is OpKind.NOT and isinstance(d.args[0], Value):
        v, truth, through_not = d.args[0], not truth, True
        d = defs.get(v)
    if (
        d is not None
        and d.kind in _COMPARISONS
        and not any(isinstance(a, Undef) for a in d.args)
    ):
        cmp = Cmp(d.kind.value)
        t.cmp = cmp if truth else cmp.negate()
        t.left, t.right = d.args
        return True
    if through_not:
        t.cmp = Cmp.EQUAL if truth else Cmp.NOT_EQUAL
        t.left, t.right = v, Const(True, BOOL)
        return True
    return False


_MAX_TESTED_BIT = 52
"""The highest bit tested with a mask: ``2^52`` is a literal the game reads
back exactly (O4)."""


def _bool_test(t: Branch) -> tuple[Value, bool] | None:
    """``t`` as a branch to ``then`` iff a ``bool`` value is the given truth:
    ``v == true``, ``v != false`` and the like, ``true`` also as ``1``."""
    if t.cmp not in (Cmp.EQUAL, Cmp.NOT_EQUAL):
        return None
    v, c = (t.left, t.right) if isinstance(t.right, Const) else (t.right, t.left)
    if not (
        isinstance(v, Value)
        and isinstance(c, Const)
        and c.type in (BOOL, NUMBER)
        and c.value in (0, 1)  # True and False compare equal to 1 and 0
    ):
        return None
    return v, (t.cmp is Cmp.EQUAL) == bool(c.value)


def _test_single_bit(
    t: Branch, defs: dict[Value, Op], use_counts: Counter[Value]
) -> bool:
    """Branch on ``(w and 2^k) != 0`` in place of ``((w shr k) and 1) ==
    true`` (O9). Returns whether ``t`` changed."""
    test = _bool_test(t)
    if test is None:
        return False
    bit_value, truth = test
    bit_and = defs.get(bit_value)
    if (
        bit_and is None
        or bit_and.kind is not OpKind.BIT_AND
        or len(bit_and.args) != 2
        or use_counts[bit_value] != 1
    ):
        return False
    first, second = bit_and.args
    shifted, one = (first, second) if isinstance(first, Value) else (second, first)
    if (
        not (isinstance(shifted, Value) and _number(one) == 1)
        or use_counts[shifted] != 1
    ):
        return False
    shift = defs.get(shifted)
    if shift is None or shift.kind is not OpKind.SHR or len(shift.args) != 2:
        return False
    word, amount = shift.args
    if (
        isinstance(word, Undef)
        or not isinstance(amount, Const)
        or isinstance(amount.value, bool)
        or not isinstance(amount.value, int)
        or not 1 <= amount.value <= _MAX_TESTED_BIT
    ):
        return False
    masked = Value(NUMBER, bit_value.hint)
    bit_and.dest = masked
    bit_and.args = [word, Const(1 << amount.value, NUMBER)]
    del defs[bit_value]
    defs[masked] = bit_and
    t.cmp = Cmp.NOT_EQUAL if truth else Cmp.EQUAL
    t.left, t.right = masked, Const(0, NUMBER)
    return True


def _team_id(x: Operand, y: Operand, ids: dict[Value, Operand]) -> list[Operand] | None:
    """The id of the sensed team ``x`` and that of the constant ``y``."""
    if not (isinstance(x, Value) and x in ids and isinstance(y, Symbol)):
        return None
    if y.name not in TEAMS[1:]:
        return None
    return [ids[x], Const(TEAMS.index(y.name), NUMBER)]


def _compare_team_ids(f: Function) -> bool:
    """Compare a sensed team's id, not the team, with a constant's."""
    ids: dict[Value, Operand] = {
        i.dests[0]: i.args[0]
        for b in f.blocks
        for i in b.instrs
        if isinstance(i, Mindustry) and i.name == TEAM_OF
    }
    if not ids:
        return False
    changed = False
    for b in f.blocks:
        for i in b.instrs:
            if isinstance(i, Op) and i.kind in (OpKind.EQUAL, OpKind.NOT_EQUAL):
                x, y = i.args
                found = _team_id(x, y, ids) or _team_id(y, x, ids)
                if found is not None:
                    i.args = found
                    changed = True
        t = b.terminator
        if isinstance(t, Branch) and t.cmp in (Cmp.EQUAL, Cmp.NOT_EQUAL):
            found = _team_id(t.left, t.right, ids) or _team_id(t.right, t.left, ids)
            if found is not None:
                t.left, t.right = found
                changed = True
    return changed


def _use_counts(f: Function) -> Counter[Value]:
    counts: Counter[Value] = Counter()
    for b in f.blocks:
        for i in b.instrs:
            counts.update(u for u in i.uses() if isinstance(u, Value))
        if b.terminator is not None:
            counts.update(u for u in b.terminator.uses() if isinstance(u, Value))
    return counts


def peephole(f: Function) -> bool:
    """Rewrite operations that equal one of their operands into copies,
    chains of constant steps into one step, branches on a stored
    comparison into branches on the comparison, branches on one
    shifted bit into branches on a mask, and floor of a quotient
    into ``idiv``."""
    changed = _compare_team_ids(f)
    defs: dict[Value, Op] = {}
    for b in f.blocks:
        for n, i in enumerate(b.instrs):
            if isinstance(i, Op):
                x = _identity(i)
                if x is not None:
                    b.instrs[n] = Copy(i.dest, x)
                    changed = True
                    continue
                if _reassociate(i, defs) or _floor_of_division(i, defs):
                    changed = True
                defs[i.dest] = i
    for b in f.blocks:
        t = b.terminator
        if isinstance(t, Branch) and _fuse_branch(t, defs):
            changed = True
    use_counts = _use_counts(f)
    for b in f.blocks:
        t = b.terminator
        if isinstance(t, Branch) and _test_single_bit(t, defs, use_counts):
            changed = True
    return changed
