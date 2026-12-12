"""Sparse conditional constant propagation (OPTIMIZE.md §3).

Wegman and Zadeck's algorithm, on SSA with block parameters: a value is
unknown (not yet reached), a constant, or varying. Only edges that can be
taken carry their arguments into a block parameter, so a constant on one
side of an ``if`` folds even if the other side computes something else.
Branches whose condition folds become jumps.
"""

from __future__ import annotations

from typing import override

from mist.ir.nodes import (
    Block,
    Branch,
    Const,
    Copy,
    Edge,
    Function,
    Jump,
    Op,
    Operand,
    OpKind,
    Symbol,
    Terminator,
    TextRead,
    Undef,
    Value,
)
from mist.opt.fold import Constant, fold, is_number, zero
from mist.opt.util import reorder, substitute
from mist.semantics.types import BOOL, NUMBER, Type


class _Varying:
    @override
    def __repr__(self) -> str:
        return "VARYING"


VARYING = _Varying()
type Lattice = Constant | _Varying | None
"""``None`` means not known yet."""


def _meet(a: Lattice, b: Lattice) -> Lattice:
    if a is None:
        return b
    if b is None:
        return a
    if a is VARYING or b is VARYING:
        return VARYING
    return a if a == b else VARYING


class _SCCP:
    def __init__(self, f: Function):
        self.f = f
        self.value: dict[Value, Lattice] = {}
        self.blocks: set[Block] = {f.blocks[0]}
        self.edges: set[Edge] = set()
        for p in f.params:
            if isinstance(p, Value):
                self.value[p] = VARYING

    def get(self, x: Operand) -> Lattice:
        match x:
            case Const() | Symbol():
                return x
            case Undef():
                return None
            case Value():
                return self.value.get(x)
        raise AssertionError(x)

    def set(self, v: Value, new: Lattice) -> bool:
        old = self.value.get(v)
        merged = _meet(old, new)
        if merged != old or (merged is VARYING and old is not VARYING):
            self.value[v] = merged
            return True
        return False

    def run(self) -> None:
        changed = True
        while changed:
            changed = False
            for b in self.f.blocks:
                if b in self.blocks and self.visit(b):
                    changed = True

    def visit(self, b: Block) -> bool:
        changed = False
        for instr in b.instrs:
            for d in instr.defs():
                new: Lattice = VARYING
                match instr:
                    case Copy(src=src):
                        new = self.get(src)
                    case Op(kind=kind, args=args):
                        new = self.op(kind, args)
                        if (
                            d.type == BOOL
                            and isinstance(new, Const)
                            and new.type == NUMBER
                            # A number first, as in ``interp``: narrowed to
                            # 0 or 1, ``1.0`` would fail mypyc's int check.
                            and isinstance(new.value, (int, float))
                            and new.value in (0, 1)
                        ):
                            # ``and 1`` into a bool (STORAGE.md §5.5).
                            new = Const(new.value == 1, BOOL)
                    case TextRead(codes=codes, index=index):
                        new = self.character(codes, index, d.type)
                if new is not None and self.set(d, new):
                    changed = True
        term = b.terminator
        assert term is not None
        for e in self.live_edges(term):
            if e not in self.edges:
                self.edges.add(e)
                self.blocks.add(e.target)
                changed = True
            for p, a in zip(e.target.params, e.args, strict=True):
                new = self.get(a)
                if new is not None and self.set(p, new):
                    changed = True
        return changed

    def op(self, kind: OpKind, args: list[Operand]) -> Lattice:
        values = [self.get(a) for a in args]
        # O4 identities that hold for every number, null included: null reads
        # as 0, and MLOG has no infinity or NaN.
        if kind is OpKind.SUB and args[0] is args[1] and isinstance(args[0], Value):
            return zero()
        if kind is OpKind.MUL and any(
            isinstance(v, Const) and is_number(v, 0) for v in values
        ):
            return zero()
        if any(v is VARYING for v in values):
            return VARYING
        if any(v is None for v in values):
            return None
        constants = [v for v in values if isinstance(v, (Const, Symbol))]
        result = fold(kind, constants)
        return VARYING if result is None else result

    def character(self, codes: tuple[int, ...], index: Operand, t: Type) -> Lattice:
        """A character of a constant string at a constant index."""
        at = self.get(index)
        if at is None:
            return None
        if not (isinstance(at, Const) and isinstance(at.value, (int, float))):
            return VARYING
        k = int(at.value)
        if not 0 <= k < len(codes) or t not in (NUMBER, BOOL):
            return VARYING  # null, or an enum, whose variants aren't known here
        return Const(codes[k] != 0, BOOL) if t == BOOL else Const(codes[k], NUMBER)

    def live_edges(self, term: Terminator) -> list[Edge]:
        if isinstance(term, Branch):
            a, b = self.get(term.left), self.get(term.right)
            if a is None or b is None:
                return []
            if isinstance(a, (Const, Symbol)) and isinstance(b, (Const, Symbol)):
                taken = fold(OpKind(term.cmp.value), [a, b])
                if isinstance(taken, Const):
                    return [term.then if taken.value else term.otherwise]
            return [term.then, term.otherwise]
        return term.edges()


def sccp(f: Function) -> bool:
    """Propagate constants and fold branches. Returns whether ``f`` changed."""
    s = _SCCP(f)
    s.run()
    changed = False

    # Fold branches with one live edge.
    for b in f.blocks:
        term = b.terminator
        if b in s.blocks and isinstance(term, Branch):
            live = [e for e in term.edges() if e in s.edges]
            if len(live) == 1:
                b.terminator = Jump(live[0])
                changed = True

    # Replace values known to be constant.
    sub: dict[Value, Operand] = {}
    for v, lattice in s.value.items():
        if isinstance(lattice, (Const, Symbol)):
            sub[v] = lattice
    if sub:
        substitute(f, sub)
        # The definitions are now unused; dead-code elimination removes them.
        for b in f.blocks:
            before = len(b.instrs)
            b.instrs = [
                i for i in b.instrs if not (isinstance(i, (Op, Copy)) and i.dest in sub)
            ]
            changed |= len(b.instrs) != before
            if b.params and any(p in sub for p in b.params):
                changed = True

    if reorder(f):
        changed = True
    return changed
