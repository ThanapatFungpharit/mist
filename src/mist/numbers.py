"""Number literals as the game reads them (research/OPTIMIZER-RESEARCH.md C1).

The game reads a decimal literal with Arc's ``Strings.parseDouble``, which
is not correctly rounded: it computes ``(whole·10^k + dec) / 10^k`` with
longs and ignores fractional digits past the 18th. About one in six of the
shortest round-trip decimals Python writes reads back one ulp off. So the
compiler reads literals the way the game does (``game_value``, a Python
reimplementation of Arc's ``Strings.parseDouble`` and ``parseLong``; Arc is
Apache-2.0, https://github.com/Anuken/Arc) and writes
each number with a spelling the game reads back exactly (``spell``); a value
no spelling reaches is not folded to (``representable``).

Only the plain decimal form is modelled: MLOG from Mist never uses an
exponent.
"""

from __future__ import annotations

import math
from decimal import ROUND_CEILING, ROUND_FLOOR, ROUND_HALF_EVEN, Context, Decimal
from functools import lru_cache

type Number = int | float
"""A number that keeps its kind: an int stays an int, and prints as one.
For mypy, ``float`` alone would do; mypyc stores a ``float`` as a C double,
so an int passed as one becomes a float."""

_LONG_MIN = -(2**63)
_LONG_MAX = 2**63 - 1


def _to_double(n: int) -> float:
    """Java's ``long`` to ``double``: round to nearest, ties to even, which is
    what Python's ``int`` to ``float`` does."""
    return float(n)


def _parse_long(s: str, start: int, end: int) -> int | None:
    """Arc's ``Strings.parseLong`` in base 10, ``None`` for its default."""
    if end - start <= 0:
        return None
    i = start
    negative = False
    limit = -_LONG_MAX
    if s[i] < "0":
        if s[i] == "-":
            negative = True
            limit = _LONG_MIN
        elif s[i] != "+":
            return None
        if end - start == 1:
            return None
        i += 1
    multmin = int(limit / 10)  # Java's long division truncates toward zero
    result = 0
    while i < end:
        digit = ord(s[i]) - 48
        i += 1
        if not 0 <= digit <= 9 or result < multmin:
            return None
        result *= 10
        if result < limit + digit:
            return None
        result -= digit
    return result if negative else -result


def game_value(text: str) -> float | None:
    """The number the game reads for the plain decimal literal ``text``
    (``LAssembler.parseDouble`` → ``Strings.parseDouble``), or ``None`` if
    it isn't one."""
    n = len(text)
    if n == 0 or "e" in text or "E" in text:
        return None
    start, end, sign = 0, n, 1
    if text[-1] in "Ff.":
        end -= 1
    if text[0] == "+":
        start = 1
    if text[0] == "-":
        start, sign = 1, -1
    if start >= end:
        return None
    if text.count(".", start, end) > 1:
        return None
    dot = text.find(".", start, end)
    if dot != -1:
        whole = 0 if start == dot else _parse_long(text, start, dot)
        if whole is None or whole < 0:
            return None
        digits = end - (dot + 1)
        if digits == 0:
            return float(whole) * sign
        used = min(digits, 18)
        dec = _parse_long(text, dot + 1, dot + 1 + used)
        if dec is None or dec < 0:
            return None
        if any(not "0" <= c <= "9" for c in text[dot + 1 + used : end]):
            return None
        power = float(10**used)
        p = 10**used
        if whole <= (_LONG_MAX - dec) // p:
            mantissa = _to_double(whole * p + dec) / power
        else:
            mantissa = _to_double(whole) + _to_double(dec) / power
        return mantissa * sign
    out = _parse_long(text, start, end)
    return None if out is None else float(out * sign)


def _plain(d: Decimal) -> str:
    text = format(d, "f")
    return text.rstrip("0").rstrip(".") if "." in text else text


def _same(a: float | None, b: float) -> bool:
    return a is not None and a == b and math.copysign(1, a) == math.copysign(1, b)


@lru_cache(maxsize=4096)
def spell(x: float) -> str | None:
    """A plain decimal spelling the game reads back as exactly ``x``, the
    shortest that is found, or ``None`` if there is none."""
    if not math.isfinite(x):
        return None
    first = format(Decimal(repr(x)), "f")
    if _same(game_value(first), x):
        return first
    exact = Decimal(x)
    context = Context(prec=1100)  # a double's exact value has at most 1,074 digits
    for digits in range(1, 41):
        step = Decimal(1).scaleb(exact.adjusted() - digits + 1, context)
        for rounding in (ROUND_HALF_EVEN, ROUND_CEILING, ROUND_FLOOR):
            q = exact.quantize(step, rounding=rounding, context=context)
            text = _plain(q)
            if _same(game_value(text), x):
                return text
    return None


def representable(x: float) -> bool:
    """Whether some literal makes the game read exactly ``x``."""
    return spell(x) is not None


def literal_value(text: str) -> float:
    """The value of a Mist number literal with a fraction or an exponent:
    the number the game reads for its plain decimal form, so that what the
    compiler computes with is what the processor holds. Falls back to the
    nearest double when the game can't read the form at all."""
    exact = Decimal(text)
    value = game_value(format(exact, "f")) if abs(exact.adjusted()) < 400 else None
    return value if value is not None else float(exact)
