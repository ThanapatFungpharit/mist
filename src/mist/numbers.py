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
import struct
from decimal import ROUND_CEILING, ROUND_FLOOR, ROUND_HALF_EVEN, Context, Decimal
from functools import lru_cache

type Number = int | float
"""A number that keeps its kind: an int stays an int, and prints as one.
For mypy, ``float`` alone would do; mypyc stores a ``float`` as a C double,
so an int passed as one becomes a float."""

EQUAL_TOLERANCE = 1e-6
"""MLOG's ``equal`` holds for numbers less than this apart (``LogicOp``)."""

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


def packed_color(r: int, g: int, b: int, a: int) -> float:
    """A color as MLOG holds it: the double whose low 32 bits are its
    channels, 0 to 255 (Arc's ``Color.toDoubleBits``)."""
    (x,) = struct.unpack(">d", struct.pack(">Q", r << 24 | g << 16 | b << 8 | a))
    assert isinstance(x, float)
    return x


def _unsigned(digits: str, base: int) -> float | None:
    """``LAssembler.parseHexOrBin``: 64 bits, read as a ``long``."""
    digit = "01" if base == 2 else "0123456789abcdefABCDEF"
    if not digits or any(c not in digit for c in digits):
        return None
    n = int(digits, base)
    if n >= 2**64:
        return None
    return float(n - 2**64 if n >= 2**63 else n)


def assembler_value(text: str) -> float | None:
    """The number an MLOG operand reads as (``LAssembler.parseDouble``), or
    ``None`` if it names a variable. Beyond ``game_value``: hexadecimal,
    binary, colors and exponents. Not the named colors, ``%[red]``."""
    if not text or text[0] not in "0123456789.-+%":
        return None
    sign = -1.0 if text[0] == "-" else 1.0
    bare = text[1:] if text[0] in "+-" else text
    if bare[:2] in ("0b", "0x"):
        value = _unsigned(bare[2:], 2 if bare[1] == "b" else 16)
        return None if value is None else value * sign
    if text[0] == "%":
        if text.startswith("%["):
            raise ValueError(f"named colors aren't modelled: {text}")
        if len(text) not in (7, 9):
            return None
        channels = []
        for k in range(1, len(text), 2):
            pair = _unsigned(text[k : k + 2], 16)
            channels.append(0 if pair is None else int(pair))
        return packed_color(*channels, *([255] if len(text) == 7 else []))
    mantissa, e, power = text.replace("E", "e").partition("e")
    if e:
        if power[-1:] in ("f", "F", "."):
            power = power[:-1]
        exponent = _parse_long(power, 0, len(power))
        # `1.e5` and `1.5fe5`: the marks after a number end all of it.
        value = None if mantissa[-1:] in ("f", "F") else game_value(mantissa)
        if exponent is None or value is None:
            return None
        scale = 0.0 if exponent < -400 else math.inf
        if -400 <= exponent <= 308:
            scale = float(f"1e{exponent}")
        value *= scale
    else:
        value = game_value(text)
    return value if value is None or math.isfinite(value) else 0.0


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
