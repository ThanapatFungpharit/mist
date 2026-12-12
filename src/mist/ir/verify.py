"""Structural checks on the IR (IR.md §8, "Tooling").

The verifier runs in tests after lowering, and later after every pass. A
failure is a compiler bug, never a user error.
"""

from __future__ import annotations

from mist.ir.nodes import (
    ELEM_REF,
    Address,
    Array,
    ArrayShape,
    Bank,
    Block,
    Call,
    Check,
    CopyArray,
    Elem,
    End,
    Function,
    Instr,
    Key,
    Load,
    Operand,
    Program,
    Return,
    Scalar,
    Slot,
    Store,
    TableName,
    TextRead,
    Unreachable,
    Value,
)
from mist.ir.printer import print_function
from mist.semantics.types import BOOL, BUILDING, NUMBER, STR, EnumType, Type


class IRError(Exception):
    """The IR breaks an invariant."""


def _dominators(f: Function) -> dict[Block, set[Block]]:
    preds: dict[Block, list[Block]] = {b: [] for b in f.blocks}
    for b in f.blocks:
        for s in b.successors():
            preds[s].append(b)
    everything = set(f.blocks)
    dom = {b: set(everything) for b in f.blocks}
    dom[f.entry] = {f.entry}
    changed = True
    while changed:
        changed = False
        for b in f.blocks[1:]:
            new = set.intersection(*(dom[p] for p in preds[b])) if preds[b] else set()
            new = new | {b}
            if new != dom[b]:
                dom[b] = new
                changed = True
    return dom


def _shape_of(x: Value | Array) -> Type | ArrayShape:
    return x.type if isinstance(x, Value) else ArrayShape(x.element, x.dims)


class _Verifier:
    def __init__(self, f: Function, program: Program | None):
        self.f = f
        self.program = program
        self.errors: list[str] = []

    def error(self, message: str) -> None:
        self.errors.append(message)

    def run(self) -> None:
        f = self.f
        if not f.blocks:
            self.error("function has no blocks")
            return
        if f.entry.params:
            self.error("the entry block has parameters")
        blocks = set(f.blocks)
        index = {b: i for i, b in enumerate(f.blocks)}

        # Reachability and terminators.
        seen = {f.entry}
        work = [f.entry]
        while work:
            b = work.pop()
            if b.terminator is None:
                self.error(f"b{index[b]} has no terminator")
                continue
            for s in b.successors():
                if s not in blocks:
                    self.error(f"b{index[b]} jumps to a block outside the function")
                elif s not in seen:
                    seen.add(s)
                    work.append(s)
        for b in f.blocks:
            if b not in seen:
                self.error(f"b{index[b]} is unreachable")
        if self.errors:
            return

        # Definitions: each value once, and where.
        where: dict[Value, tuple[Block, int]] = {}

        def define(v: Value, b: Block, pos: int) -> None:
            if v in where:
                self.error(f"a value is defined twice (in b{index[b]})")
            where[v] = (b, pos)

        for p in f.params:
            if isinstance(p, Value):
                define(p, f.entry, -2)
        for b in f.blocks:
            for p in b.params:
                define(p, b, -1)
            for i, instr in enumerate(b.instrs):
                for d in instr.defs():
                    define(d, b, i)

        dom = _dominators(f)

        def check_use(x: Operand, b: Block, pos: int) -> None:
            if not isinstance(x, Value):
                return
            if x not in where:
                self.error(f"b{index[b]} uses a value that is never defined")
                return
            db, dpos = where[x]
            if db is b:
                if dpos >= pos:
                    self.error(f"b{index[b]} uses a value before its definition")
            elif db not in dom[b]:
                self.error(
                    f"b{index[b]} uses a value whose definition in b{index[db]} "
                    "doesn't dominate it"
                )

        for b in f.blocks:
            for i, instr in enumerate(b.instrs):
                for u in instr.uses():
                    check_use(u, b, i)
                self.check_instr(instr, b, index)
            assert b.terminator is not None
            for u in b.terminator.uses():
                check_use(u, b, len(b.instrs))
            self.check_terminator(b, index)

    def check_instr(self, instr: Instr, b: Block, index: dict[Block, int]) -> None:
        where = f"b{index[b]}"
        if self.program is not None and self.program.storage is not None:
            self.check_storage(instr, where)
        match instr:
            case Elem(dest=d, array=a, indices=indices):
                if d.type != ELEM_REF:
                    self.error(f"{where}: elem defines a non-elemref value")
                if len(indices) != len(a.dims):
                    self.error(
                        f"{where}: elem needs {len(a.dims)} indices, got {len(indices)}"
                    )
                for i in indices:
                    if i.type != NUMBER:
                        self.error(f"{where}: an index is not a number")
            case Load(dest=d, elem=e):
                if e.type != ELEM_REF:
                    self.error(f"{where}: load from a non-elemref value")
                if d.type == ELEM_REF:
                    self.error(f"{where}: load defines an elemref value")
            case Store(elem=e):
                if e.type != ELEM_REF:
                    self.error(f"{where}: store to a non-elemref value")
            case CopyArray(dest=d, dest_indices=di, src=s, src_indices=si):
                if d.element != s.element or d.dims[len(di) :] != s.dims[len(si) :]:
                    self.error(f"{where}: copy_array between different shapes")
            case Call(dests=dests, function=name, args=args):
                callee = self.program.functions.get(name) if self.program else None
                if callee is None:
                    if self.program is not None:
                        self.error(f"{where}: call to unknown function '{name}'")
                    return
                if [
                    _shape_of(a) if isinstance(a, (Value, Array)) else a.type
                    for a in args
                ] != [_shape_of(p) for p in callee.params]:
                    self.error(f"{where}: call to '{name}' has wrong arguments")
                if [_shape_of(d) for d in dests] != callee.results:
                    self.error(f"{where}: call to '{name}' has wrong results")

    def check_storage(self, instr: Instr, where: str) -> None:
        """After storage selection (STORAGE.md M3)."""
        match instr:
            case Elem():
                self.error(f"{where}: elem after storage selection")
            case Check(index=i):
                if i.type != NUMBER:
                    self.error(f"{where}: check of a non-number")
            case Slot(dest=d, array=a, index=k):
                if not isinstance(a.layout, Scalar) or not 0 <= k < a.size:
                    self.error(f"{where}: slot of an array that isn't scalarized")
                if d.type != ELEM_REF:
                    self.error(f"{where}: slot defines a non-elemref value")
            case Address(dest=d, offset=o, block=block):
                if o.type != NUMBER or d.type != ELEM_REF:
                    self.error(f"{where}: malformed address")
                if isinstance(block, Value) and block.type != BUILDING:
                    self.error(f"{where}: address in a value that isn't a block")
            case Bank(dest=d, part=x):
                if x.type != NUMBER or d.type != BUILDING:
                    self.error(f"{where}: malformed bank")
            case TableName(dest=d, index=x):
                if x.type != NUMBER or d.type != STR:
                    self.error(f"{where}: malformed table name")
            case TextRead(dest=d, codes=codes, index=x):
                if x.type != NUMBER or not (
                    d.type in (NUMBER, BOOL) or isinstance(d.type, EnumType)
                ):
                    self.error(f"{where}: malformed text read")
                if not codes or not all(0 <= c < 1 << 16 for c in codes):
                    self.error(f"{where}: text read of a code no character has")
            case Key(dest=d, name=name):
                if name.type != STR or d.type != ELEM_REF:
                    self.error(f"{where}: malformed key")
            case CopyArray(dest=d, src=s):
                if d.layout is None or s.layout is None:
                    self.error(f"{where}: copy_array of an array without a layout")

    def check_terminator(self, b: Block, index: dict[Block, int]) -> None:
        where = f"b{index[b]}"
        t = b.terminator
        assert t is not None
        for e in t.edges():
            if len(e.args) != len(e.target.params):
                self.error(
                    f"{where}: jump to b{index[e.target]} passes {len(e.args)} "
                    f"arguments for {len(e.target.params)} parameters"
                )
                continue
            for a, p in zip(e.args, e.target.params, strict=True):
                if a.type != p.type:
                    self.error(
                        f"{where}: jump to b{index[e.target]} passes {a.type} "
                        f"for a {p.type} parameter"
                    )
        is_main = self.program is not None and self.f is self.program.main
        match t:
            case Return(values=values):
                if is_main:
                    self.error(f"{where}: the entry function returns")
                shapes = [
                    _shape_of(v) if isinstance(v, (Value, Array)) else v.type
                    for v in values
                ]
                if shapes != self.f.results:
                    self.error(f"{where}: return doesn't match the function's results")
            case End():
                if not is_main:
                    self.error(f"{where}: 'end' outside the entry function")
            case Unreachable():
                pass


def verify_function(f: Function, program: Program | None = None) -> None:
    v = _Verifier(f, program)
    v.run()
    if v.errors:
        raise IRError("\n".join(v.errors) + "\n\nin:\n" + print_function(f))


def verify(program: Program) -> None:
    """Raise ``IRError`` if the program breaks an IR invariant."""
    for f in [*program.functions.values(), program.main]:
        verify_function(f, program)
