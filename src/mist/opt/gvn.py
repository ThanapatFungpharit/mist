"""Global value numbering (OPTIMIZE.md §3) and dynamic-key reuse (§4.3).

A pure operation computed again where an identical one dominates it is
replaced by the first one's result. This covers:

- ``op``, with the operands of commutative operators in a fixed order;
- ``pure`` Mindustry operations;
- ``elem``: two selections of the same array with the same indices name the
  same element (I4), so the element is selected, and later its key or
  address computed, once. The first ``elem`` dominates the second, so its
  bounds check (IR.md §4.2) still runs before either access.

A bounds ``check`` (STORAGE.md M3) is dropped where a check of the same
index against the same or a smaller size dominates it: that one already
stopped the program unless this one passes.

Loads, ``reads`` operations and calls are never merged: what they read may
change in between. Load and store elimination (``lse``) handles loads.

The merged value keeps the range of the first definition. The second one's
range may rely on branch conditions that only hold where it was computed.
"""

from __future__ import annotations

from collections.abc import Hashable

from mist.ir.nodes import (
    Address,
    Bank,
    Block,
    Check,
    Const,
    Effect,
    Elem,
    Function,
    Instr,
    Key,
    Mindustry,
    Op,
    Operand,
    OpKind,
    Slot,
    Symbol,
    TableName,
    TextRead,
    Undef,
    Value,
)
from mist.opt.dom import Dominators
from mist.opt.util import substitute

COMMUTATIVE = frozenset(
    {
        OpKind.ADD,
        OpKind.MUL,
        OpKind.EQUAL,
        OpKind.NOT_EQUAL,
        OpKind.BIT_AND,
        OpKind.BIT_OR,
        OpKind.BIT_XOR,
        OpKind.AND,
        OpKind.OR,
    }
)


def _order(x: Operand) -> tuple[int | str, ...]:
    match x:
        case Value():
            return (0, id(x))
        case Const(value=value, type=t):
            return (1, str(t), repr(value))
        case Symbol(name=name):
            return (2, name)
    return (3,)


def key(i: Instr) -> Hashable | None:
    """What makes two instructions compute the same values, or ``None`` if
    ``i`` can't be merged."""
    if any(isinstance(u, Undef) for u in i.uses()):
        return None
    match i:
        case Op(kind=kind, args=args):
            ordered = sorted(args, key=_order) if kind in COMMUTATIVE else args
            return ("op", kind, tuple(ordered))
        case Elem(array=array, indices=indices):
            return ("elem", array, tuple(indices))
        case Slot(array=array, index=index):
            return ("slot", array, index)
        case Address(block=block, offset=offset):
            return ("address", block, offset)
        case Bank(part=part, layout=layout):
            return ("bank", layout, part)
        case TableName(index=index, layout=layout):
            return ("table", layout, index)
        case TextRead(codes=codes, index=index, dest=d):
            return ("text", codes, index, d.type)
        case Key(name=name):
            return ("key", name)
        case Mindustry(name=name, args=args, effect=Effect.PURE):
            return ("mindustry", name, tuple(args), len(i.dests))
    return None


def gvn(f: Function) -> bool:
    """Merge pure operations with a dominating twin. Returns whether ``f``
    changed."""
    dom = Dominators(f)
    available: dict[Block, dict[Hashable, Instr]] = {}
    sub: dict[Value, Operand] = {}

    def find(k: Hashable, b: Block | None) -> Instr | None:
        while b is not None:
            hit = available[b].get(k)
            if hit is not None:
                return hit
            b = dom.idom[b]
        return None

    removed = False
    for b in dom.preorder():
        table: dict[Hashable, Instr] = {}
        available[b] = table
        kept: list[Instr] = []
        for i in b.instrs:
            if sub:
                i.replace_uses(sub)
            if isinstance(i, Check) and not isinstance(i.index, Undef):
                k = ("check", i.index)
                first = table.get(k) or find(k, dom.idom[b])
                if isinstance(first, Check) and first.size <= i.size:
                    removed = True
                    continue
                if not isinstance(first, Check) or first.size > i.size:
                    table[k] = i
                kept.append(i)
                continue
            k = key(i)
            first = None if k is None else (table.get(k) or find(k, dom.idom[b]))
            if isinstance(i, Elem) and i.unsafe and first is None:
                # One ``unsafe`` access may stand for another, or a checked
                # one for it, but none for a checked one, which keeps its
                # check (SEMANTICS.md S20).
                k = ("unsafe", k)
                first = table.get(k) or find(k, dom.idom[b])
            if first is None:
                if k is not None:
                    table[k] = i
                kept.append(i)
                continue
            for old, new in zip(i.defs(), first.defs(), strict=True):
                sub[old] = new
        b.instrs = kept
    substitute(f, sub)
    return bool(sub) or removed
