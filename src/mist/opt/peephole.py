"""Algebraic identities that need a non-null operand (OPTIMIZE.md §2, O4).

``x + 0`` and ``x * 1`` are ``x`` only if ``x`` isn't ``null`` at run time:
``null + 0`` is ``0``, which prints differently from ``null``. A value is
known not to be ``null`` when it is a constant or has a range (O10).
"""

from __future__ import annotations

from mist.ir.nodes import Const, Copy, Function, Op, Operand, OpKind, Value
from mist.opt.fold import is_number
from mist.semantics.types import NUMBER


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


def peephole(f: Function) -> bool:
    """Rewrite operations that equal one of their operands into copies."""
    changed = False
    for b in f.blocks:
        for n, i in enumerate(b.instrs):
            if isinstance(i, Op):
                x = _identity(i)
                if x is not None:
                    b.instrs[n] = Copy(i.dest, x)
                    changed = True
    return changed
