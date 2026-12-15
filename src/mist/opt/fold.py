"""Constant folding with MLOG's numeric semantics (OPTIMIZE.md §2, O4).

Every rule here was confirmed in game; see the table in OPTIMIZE.md §2. A
result is folded only when it is certain to be what MLOG computes:

- a result that would be ``null`` (non-finite) is never folded;
- no folded number is larger than 2^53 in magnitude, so its literal reads
  back exactly;
- ``equal``/``notEqual`` on numbers fold only outside the tolerance band.
"""

from __future__ import annotations

import math

from mist.ir.nodes import Const, OpKind, Symbol
from mist.numbers import representable
from mist.semantics.types import BOOL, CONTENT_TYPES, NUMBER, Type

type Constant = Const | Symbol

LIMIT = 2.0**53
"""The largest magnitude a folded number may have."""

EQUAL_BELOW = 1e-9
"""Numbers closer than this are certainly ``equal`` in MLOG."""
UNEQUAL_ABOVE = 1e-3
"""Numbers further apart than this are certainly not ``equal``."""

_LONG_MIN = -(2**63)
_LONG_MAX = 2**63 - 1


def number(x: float) -> Const | None:
    """A number constant, or ``None`` if MLOG would hold ``null`` or the
    literal might not read back exactly."""
    if not math.isfinite(x) or abs(x) > LIMIT:
        return None
    x = float(x)
    if x.is_integer():
        return Const(int(x), NUMBER)
    if not representable(x):
        return None  # left to the processor to compute (mist.numbers)
    return Const(x, NUMBER)


def boolean(b: bool) -> Const:
    return Const(b, BOOL)


def to_long(x: float) -> int:
    """MLOG's conversion for bitwise operators: truncate toward zero, then
    clamp to the 64-bit range (confirmed: ``shr 1e19 62`` is 1)."""
    if math.isnan(x):
        return 0
    if x >= 2.0**63:
        return _LONG_MAX
    if x < -(2.0**63):
        return _LONG_MIN
    return int(x)


def _wrap(n: int) -> int:
    """Two's-complement 64-bit wrap-around."""
    n &= (1 << 64) - 1
    return n - (1 << 64) if n >= 1 << 63 else n


def _num(c: Constant) -> float | None:
    if isinstance(c, Const) and c.type == NUMBER and not isinstance(c.value, bool):
        assert isinstance(c.value, (int, float))
        return float(c.value)
    return None


def _same(a: Constant, b: Constant) -> bool | None:
    """Exact equality of two non-number constants, or ``None`` if unknown."""
    if isinstance(a, Symbol) or isinstance(b, Symbol):
        if not (isinstance(a, Symbol) and isinstance(b, Symbol)):
            return None
        # Content and team constants are fixed; built-ins such as @unit
        # change at run time.
        if a.type not in CONTENT_TYPES or b.type not in CONTENT_TYPES:
            return None
        return a.name == b.name
    return a.value == b.value and a.type == b.type


def _equal(a: Constant, b: Constant) -> bool | None:
    x, y = _num(a), _num(b)
    if x is not None and y is not None:
        diff = abs(x - y)
        if diff < EQUAL_BELOW:
            return True
        if diff > UNEQUAL_ABOVE:
            return False
        return None
    return _same(a, b)


def fold(kind: OpKind, args: list[Constant]) -> Constant | None:
    """Fold ``kind`` applied to constant ``args``, or return ``None``."""
    if kind in (OpKind.EQUAL, OpKind.NOT_EQUAL):
        eq = _equal(args[0], args[1])
        if eq is None:
            return None
        return boolean(eq if kind is OpKind.EQUAL else not eq)
    if kind is OpKind.NOT:
        (a,) = args
        if isinstance(a, Const) and a.type == BOOL:
            return boolean(not a.value)
        return None
    if kind in (OpKind.AND, OpKind.OR):
        truths = [
            bool(x.value) for x in args if isinstance(x, Const) and x.type == BOOL
        ]
        if len(truths) != 2:
            return None
        if kind is OpKind.AND:
            return boolean(truths[0] and truths[1])
        return boolean(truths[0] or truths[1])

    values = [_num(a) for a in args]
    if any(v is None for v in values):
        return None
    nums: list[float] = [v for v in values if v is not None]
    try:
        return _fold_number(kind, nums)
    except OverflowError, ValueError, ZeroDivisionError:
        return None


def _fold_number(kind: OpKind, v: list[float]) -> Constant | None:
    match kind:
        case OpKind.ADD:
            return number(v[0] + v[1])
        case OpKind.SUB:
            return number(v[0] - v[1])
        case OpKind.MUL:
            return number(v[0] * v[1])
        case OpKind.DIV:
            return None if v[1] == 0 else number(v[0] / v[1])
        case OpKind.IDIV:
            # Confirmed: the floor of the float quotient; null for 0.
            return None if v[1] == 0 else number(math.floor(v[0] / v[1]))
        case OpKind.MOD:
            # Confirmed: the float remainder with the dividend's sign.
            return None if v[1] == 0 else number(math.fmod(v[0], v[1]))
        case OpKind.POW:
            return number(math.pow(v[0], v[1]))
        case OpKind.NEG:
            return number(-v[0])
        case OpKind.LESS_THAN:
            return boolean(v[0] < v[1])
        case OpKind.LESS_THAN_EQ:
            return boolean(v[0] <= v[1])
        case OpKind.GREATER_THAN:
            return boolean(v[0] > v[1])
        case OpKind.GREATER_THAN_EQ:
            return boolean(v[0] >= v[1])
        case OpKind.BIT_AND:
            return number(to_long(v[0]) & to_long(v[1]))
        case OpKind.BIT_OR:
            return number(to_long(v[0]) | to_long(v[1]))
        case OpKind.BIT_XOR:
            return number(to_long(v[0]) ^ to_long(v[1]))
        case OpKind.BIT_NOT:
            return number(~to_long(v[0]))
        case OpKind.SHL | OpKind.SHR:
            count = to_long(v[1])
            if not 0 <= count <= 63:
                # Negative counts are unconfirmed (OPTIMIZE.md §2).
                return None
            a = to_long(v[0])
            return number(_wrap(a << count) if kind is OpKind.SHL else a >> count)
        # Exact in Java's doubles; trigonometry, `angle`, `len` and `log`
        # are left to run time (SEMANTICS.md S18).
        case OpKind.MIN:
            return number(min(v[0], v[1]))
        case OpKind.MAX:
            return number(max(v[0], v[1]))
        case OpKind.ABS:
            return number(abs(v[0]))
        case OpKind.FLOOR:
            return number(math.floor(v[0]))
        case OpKind.CEIL:
            return number(math.ceil(v[0]))
        case OpKind.SQRT:
            return number(math.sqrt(v[0])) if v[0] >= 0 else None
    return None


def is_constant(x: object) -> bool:
    return isinstance(x, (Const, Symbol))


def zero() -> Const:
    return Const(0, NUMBER)


def is_number(c: Constant, value: float) -> bool:
    n = _num(c)
    return n is not None and n == value


def type_of(c: Constant) -> Type:
    return c.type
