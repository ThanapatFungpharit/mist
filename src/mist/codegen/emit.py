"""IR to MLOG (CODEGEN.md).

The program must have been through storage selection and call planning.
Each IR instruction becomes a fixed MLOG sequence (G3); blocks are laid out
in reverse postorder (G4); labels are resolved to line numbers (G1).
"""

from __future__ import annotations

import math
from dataclasses import dataclass, field
from typing import cast

from mist.calls.graph import call_graph
from mist.instructions import draw, flow, lookup, memory, op, text
from mist.instructions.block import Sensor
from mist.instructions.common import Instruction
from mist.instructions.operands import (
    COUNTER,
    NAME,
    THIS,
    Building,
    Label,
    LookupCategory,
    MemoryAddress,
    MemoryTarget,
    Mlog,
    String,
    Var,
    serialize,
    serialize_dest,
)
from mist.instructions.operands import (
    Operand as MlogOperand,
)
from mist.instructions.set import Set
from mist.ir.nodes import (
    Address,
    Array,
    Block,
    Branch,
    Call,
    Check,
    Cmp,
    Const,
    Copy,
    CopyArray,
    Edge,
    End,
    Function,
    Jump,
    Key,
    Keyed,
    Load,
    Memory,
    Mindustry,
    Op,
    Operand,
    OpKind,
    Program,
    Restore,
    Return,
    Save,
    Scalar,
    Slot,
    Store,
    Symbol,
    Undef,
    Unreachable,
    Value,
)
from mist.opt.dom import Dominators, loops
from mist.opt.util import predecessors
from mist.semantics.mindustry import OPERATIONS, Operation
from mist.semantics.types import EnumType
from mist.storage.names import Names, element_name, name_values

LIMIT = 1000
"""Instructions in one processor (DOCS §6.1)."""

LONG = 2.0**63


class CodegenError(Exception):
    pass


# Operands the instruction layer has no class for.


@dataclass(frozen=True, slots=True)
class At(MlogOperand):
    """A built-in variable or content constant: ``@tick``, ``@copper``."""

    name: str

    def to_mlog(self) -> Mlog:
        return f"@{self.name}"


@dataclass(frozen=True, slots=True)
class ContentName(MlogOperand):
    """A content name used as a variable name, which may have a dash
    (``phase-fabric``): a key of a keyed array, declared by a ``draw``
    (CODEGEN.md §8)."""

    name: str

    def to_mlog(self) -> Mlog:
        return self.name


class SetLabel(Instruction):
    """``set dest <line>``: a return address (DOCS §7.3)."""

    __slots__ = ("dest", "label", "line")

    def __init__(self, dest: Var, label: Label):
        self.dest = dest
        self.label = label
        self.line: int | None = None

    def to_mlog(self) -> Mlog:
        assert self.line is not None, "unresolved label"
        return f"set {serialize_dest(self.dest)} {self.line}"


_JUMPS: dict[Cmp, type[flow.Jump]] = {
    Cmp.EQUAL: flow.Equal,
    Cmp.NOT_EQUAL: flow.NotEqual,
    Cmp.LESS_THAN: flow.LessThan,
    Cmp.LESS_THAN_EQ: flow.LessThanEq,
    Cmp.GREATER_THAN: flow.GreaterThan,
    Cmp.GREATER_THAN_EQ: flow.GreaterThanEq,
}

_OPS: dict[str, type] = {
    cls.keyword: cls
    for cls in vars(op).values()
    if isinstance(cls, type) and isinstance(getattr(cls, "keyword", None), str)
}

type MValue = MlogOperand | int | float | None


UNIT_AT = At("unit")

DECLARED = Var("_decl")
"""Set once the keyed declarations have run (MINDUSTRY.md §6)."""


@dataclass
class Output:
    """Generated MLOG and its size report (CODEGEN.md G6)."""

    instructions: list[Instruction]
    sizes: dict[str, int]
    """Lines per function (the entry function is ``""``), plus
    ``"(declarations)"`` and ``"(stop)"`` when present."""
    inlined: dict[str, tuple[int, int]] = field(default_factory=dict)
    executed: dict[str, int] = field(default_factory=dict)
    """An estimate of the instructions each function executes per call:
    each line weighted by ``10^d`` at loop depth ``d``, as storage
    selection's cost model weighs accesses (STORAGE.md M6). Calls count
    their own lines only, not the callee's."""
    resources: list[str] = field(default_factory=list)
    """What the program needs besides instructions: memory blocks, content
    categories for keyed arrays, the stack."""
    warnings: list[str] = field(default_factory=list)
    """Buffers that may overflow (MINDUSTRY.md §6)."""
    restarts_at_zero: bool = False
    """Whether the final ``end`` was left out: every jump to line 0 then
    starts the program over (CODEGEN.md G8)."""

    @property
    def text(self) -> str:
        return "".join(i.to_mlog() + "\n" for i in self.instructions)

    @property
    def lines(self) -> int:
        return len(self.instructions)

    def report(self) -> str:
        rows = [
            f"{self.lines} of {LIMIT} instructions",
            "  lines  executed  function (executed: per call, 10x per loop level)",
        ]
        for name, n in sorted(self.sizes.items(), key=lambda x: -x[1]):
            run = self.executed.get(name)
            shown = f"{run:8}" if run is not None else " " * 8
            rows.append(f"  {n:5}  {shown}  {name or '(entry)'}")
        for name, (sites, size) in sorted(self.inlined.items()):
            rows.append(
                f"  inlined {name}: {sites} call site(s), {size} IR instructions"
            )
        rows += [f"  {r}" for r in self.resources]
        return "\n".join(rows)


class _Emitter:
    def __init__(self, program: Program, names: Names):
        self.program = program
        self.names = names.values
        self.out: list[Instruction | flow.LabelDef] = []
        self.number = {
            f.name: n for n, f in enumerate([program.main, *program.functions.values()])
        }
        self.labels = 0
        self.stop = Label("_lstop")
        self.stop_used = False
        self.temps = 0
        self.weights: dict[Label, int] = {}
        """Each block label's weight in ``Output.executed``."""
        self.bound: object = None
        """The variable that names the unit ``@unit`` holds, in this block
        (MINDUSTRY.md W5)."""
        self.binders = _binders(program)
        """Functions that may bind a unit, themselves or through a call:
        only a call to one of them changes ``@unit``."""
        self.links: dict[Value, str] = {
            i.dests[0]: str(i.args[0].value)
            for f in [program.main, *program.functions.values()]
            for b in f.blocks
            for i in b.instrs
            if isinstance(i, Mindustry)
            and i.name == "link"
            and isinstance(i.args[0], Const)
        }

    # Small helpers.

    def label(self, hint: str = "L") -> Label:
        self.labels += 1
        return Label(f"_l{hint}{self.labels}")

    def emit(self, i: Instruction | flow.LabelDef) -> None:
        self.out.append(i)

    def temp(self) -> Var:
        self.temps += 1
        return Var(f"_t{self.temps - 1}")

    def var(self, v: Value) -> Var:
        return Var(self.names[v])

    def named(self, v: Value) -> bool:
        return v in self.names

    def operand(self, x: Operand) -> MValue:
        match x:
            case Value() if x in self.links:
                return Var(self.links[x])
            case Value() if (
                self.bound is not None and self.named(x) and self.var(x) == self.bound
            ):
                return UNIT_AT  # the bound unit itself (MINDUSTRY.md W5)
            case Value():
                return self.var(x)
            case Const(value=value, type=t):
                if isinstance(value, bool):
                    return 1 if value else 0
                if isinstance(t, EnumType):
                    return self.program.enums[t.name].index(str(value))
                if isinstance(value, str):
                    return String(value)
                return _number(value)
            case Symbol(name="null"):
                return None  # MLOG's null (MINDUSTRY.md W5)
            case Symbol(name=name):
                return At(name)
            case Undef():
                return None
        raise AssertionError(x)

    def ret(self, f: Function) -> Var:
        return Var(f"_ret{self.number[f.name]}")

    def to_stop(self, cmp: Cmp | None, x: MValue = 0, y: MValue = 0) -> None:
        self.stop_used = True
        if cmp is None:
            self.emit(flow.Always(self.stop))
        else:
            self.emit(_JUMPS[cmp](self.stop, x, y))

    # Copies (G5).

    def parallel_copy(self, pairs: list[tuple[Var, MValue]]) -> None:
        pending = [(d, s) for d, s in pairs if s != d]
        while pending:
            for n, (d, s) in enumerate(pending):
                if not any(s2 == d for k, (_, s2) in enumerate(pending) if k != n):
                    self.emit(Set(d, s))
                    del pending[n]
                    break
            else:
                d, _ = pending[0]
                t = self.temp()
                self.emit(Set(t, d))
                pending = [(d2, t if s2 == d else s2) for d2, s2 in pending]

    def edge_copies(self, e: Edge) -> list[tuple[Var, MValue]]:
        pairs = []
        for p, a in zip(e.target.params, e.args, strict=True):
            if not self.named(p) or isinstance(a, Undef):
                continue
            s = self.operand(a)
            if s != self.var(p):
                pairs.append((self.var(p), s))
        return pairs

    # Functions and blocks (G4).

    def function(self, f: Function) -> None:
        self.f = f
        self.preds = predecessors(f)
        self.bound_at_end: dict[Block, object] = {}
        self.elems: dict[Value, Slot | Address | Key] = {
            i.dest: i
            for b in f.blocks
            for i in b.instrs
            if isinstance(i, (Slot, Address, Key))
        }
        dom = Dominators(f)
        order = dom.rpo
        depth = {b: 0 for b in order}
        for loop in loops(dom):
            for b in loop.blocks:
                depth[b] += 1
        self.block_labels = {b: self.label("b") for b in order}
        for n, b in enumerate(order):
            self.next = order[n + 1] if n + 1 < len(order) else None
            self.emit(flow.LabelDef(self.block_labels[b]))
            self.block(b)
        # Each line weighs 10^d at loop depth d (Output.executed).
        for b in order:
            self.weights[self.block_labels[b]] = 10 ** depth[b]

    def executed_in(self, start: int, end: int) -> int:
        """The estimate of ``Output.executed`` for the lines in a span."""
        total = 0
        weight = 1
        for i in self.out[start:end]:
            if isinstance(i, flow.LabelDef):
                weight = self.weights.get(i.label, weight)
            else:
                total += weight
        return total

    def inherited_bound(self, b: Block) -> object:
        """The unit still bound on entry to ``b`` (MINDUSTRY.md W5): its only
        predecessor's, unless the edge's copies write that variable."""
        preds = set(self.preds.get(b, []))
        if len(preds) != 1:
            return None
        (p,) = preds
        bound = self.bound_at_end.get(p)
        if bound is None or p.terminator is None:
            return None
        for e in p.terminator.edges():
            if e.target is b and any(d == bound for d, _ in self.edge_copies(e)):
                return None
        return bound

    def block(self, b: Block) -> None:
        self.bound = self.inherited_bound(b)
        for i in b.instrs:
            self.temps = 0
            if self.instr(i):
                return  # a tail call: the rest is never reached
            if (
                isinstance(i, (Save, Restore))
                or (isinstance(i, Call) and i.function in self.binders)
            ) or (
                not isinstance(i, Mindustry)
                and any(self.named(d) and self.var(d) == self.bound for d in i.defs())
            ):
                self.bound = None
        self.bound_at_end[b] = self.bound
        self.temps = 0
        self.terminator(b)

    def goto(self, target: Block) -> None:
        if target is not self.next:
            self.emit(flow.Always(self.block_labels[target]))

    def take(self, e: Edge) -> None:
        self.parallel_copy(self.edge_copies(e))
        self.goto(e.target)

    def terminator(self, b: Block) -> None:
        t = b.terminator
        match t:
            case Jump(edge=e):
                self.take(e)
            case Branch(cmp=cmp, left=left, right=right, then=then, otherwise=other):
                x, y = self.operand(left), self.operand(right)
                then_copies = bool(self.edge_copies(then))
                other_copies = bool(self.edge_copies(other))
                if not then_copies and not other_copies and then.target is self.next:
                    self.emit(
                        _JUMPS[cmp.negate()](self.block_labels[other.target], x, y)
                    )
                elif not then_copies:
                    self.emit(_JUMPS[cmp](self.block_labels[then.target], x, y))
                    self.take(other)
                elif not other_copies:
                    self.emit(
                        _JUMPS[cmp.negate()](self.block_labels[other.target], x, y)
                    )
                    self.take(then)
                else:
                    side = self.label()
                    self.emit(_JUMPS[cmp](side, x, y))
                    self.parallel_copy(self.edge_copies(other))
                    self.emit(flow.Always(self.block_labels[other.target]))
                    self.emit(flow.LabelDef(side))
                    self.take(then)
            case Return(values=values):
                scalars = [v for v in values if not isinstance(v, Array)]
                for k, v in enumerate(scalars):
                    self.emit(Set(Var(f"_r{k}"), self.operand(v)))
                self.emit(Set(COUNTER, self.ret(self.f)))
            case End():
                self.emit(flow.End())
            case Unreachable():
                pass
            case _:
                raise AssertionError(t)

    # Instructions (G3). Returns True after a tail call.

    def instr(self, i) -> bool:
        match i:
            case Copy(dest=d, src=s):
                if self.named(d) and not isinstance(s, Undef):
                    src = self.operand(s)
                    if src != self.var(d):
                        self.emit(Set(self.var(d), src))
            case Op(dest=d, kind=kind, args=args):
                if self.named(d):
                    self.op(d, kind, args)
            case Check(index=index, size=size):
                self.check(index, size)
            case Slot() | Address() | Key():
                pass
            case Load(dest=d, elem=e):
                if self.named(d):
                    self.load(self.var(d), e)
            case Store(elem=e, value=v):
                self.store(e, self.operand(v))
            case CopyArray():
                self.copy_array(i)
            case Call():
                return self.call(i)
            case Save():
                self.save(i)
            case Restore():
                self.restore(i)
            case Mindustry():
                self.mindustry(i)
            case _:
                raise CodegenError(f"no code for {i!r}")
        return False

    def op(self, d: Value, kind: OpKind, args: list[Operand]) -> None:
        a = [self.operand(x) for x in args]
        dest = self.var(d)
        match kind:
            case OpKind.NEG:
                self.emit(_OPS["sub"](dest, 0, a[0]))
            case OpKind.NOT:
                self.emit(_OPS["equal"](dest, a[0], 0))
            case OpKind.BIT_NOT:
                self.emit(_OPS["not"](dest, a[0]))
            case _ if len(a) == 1:
                self.emit(_OPS[kind.value](dest, a[0]))
            case _:
                self.emit(_OPS[kind.value](dest, a[0], a[1]))

    def check(self, index: Operand, size: int) -> None:
        lo_ok = hi_ok = False
        if isinstance(index, Const):
            v = float(index.value)  # type: ignore[arg-type]
            lo_ok, hi_ok = v > -1, v < size
        elif isinstance(index, Value) and index.range is not None:
            lo_ok, hi_ok = index.range.lo > -1, index.range.hi < size
        x = self.operand(index)
        if not lo_ok:
            self.to_stop(Cmp.LESS_THAN_EQ, x, -1)
        if not hi_ok:
            self.to_stop(Cmp.GREATER_THAN_EQ, x, size)

    # Element access (§3.2).

    def place(self, e: Value) -> tuple[MlogOperand, MValue | None]:
        """Where element reference ``e`` points: a variable (and ``None``), or
        a ``read``/``write`` target and its address."""
        match self.elems[e]:
            case Slot(array=a, index=k):
                assert isinstance(a.layout, Scalar)
                return Var(element_name(a.layout, k)), None
            case Address(block=blk, offset=o):
                return Building(blk), self.operand(o)
            case Key(name=s):
                return THIS, self.operand(s)
        raise AssertionError(e)

    def load(self, dest: Var, e: Value) -> None:
        target, address = self.place(e)
        if address is None:
            self.emit(Set(dest, target))
        else:
            self.emit(_read(dest, target, address))

    def store(self, e: Value, value: MValue) -> None:
        target, address = self.place(e)
        if address is None:
            assert isinstance(target, Var)
            self.emit(Set(target, value))
        else:
            self.emit(_write(value, target, address))

    # Whole-array copies (§3.3).

    def elements(self, a: Array, indices: list[Operand]) -> list[tuple]:
        """The places of the sub-array ``a[indices…]``, in order: each a
        variable, or a target and an address computed into a temporary."""
        inner = math.prod(a.dims[len(indices) :])
        layout = a.layout
        consts = [x for x in indices if isinstance(x, Const)]
        if len(consts) == len(indices):
            first = 0
            for x, size in zip(indices, a.dims, strict=False):
                first = first * size + math.trunc(float(cast(Const, x).value))
            first *= inner
            return [self.static_place(layout, first + k) for k in range(inner)]
        # A run-time leading index: linearize once (STORAGE.md M3).
        lin = self.temp()
        self.emit(Set(lin, 0))
        for x, size in zip(indices, a.dims, strict=False):
            self.emit(_OPS["mul"](lin, lin, size))
            t = self.temp()
            self.emit(_OPS["or"](t, self.operand(x), 0))
            self.emit(_OPS["add"](lin, lin, t))
        if inner != 1:
            self.emit(_OPS["mul"](lin, lin, inner))
        return [self.dynamic_place(layout, lin, k) for k in range(inner)]

    def static_place(self, layout, k: int) -> tuple:
        match layout:
            case Scalar():
                return (Var(element_name(layout, k)),)
            case Memory(block=blk, base=base):
                return (Building(blk), base + k)
            case Keyed(category=c, stride=stride, phase=phase):
                assert self.program.storage is not None
                name = self.program.storage.content[c][stride * k + phase]
                return (THIS, String(name))
        raise CodegenError(f"copy of an array without storage: {layout!r}")

    def dynamic_place(self, layout, lin: Var, k: int) -> tuple:
        t = self.temp()
        match layout:
            case Memory(block=blk, base=base):
                self.emit(_OPS["add"](t, lin, base + k))
                return (Building(blk), t)
            case Keyed(category=c, stride=stride, phase=phase):
                self.emit(_OPS["add"](t, lin, k))
                if stride != 1:
                    self.emit(_OPS["mul"](t, t, stride))
                if phase:
                    self.emit(_OPS["add"](t, t, phase))
                self.emit(lookup.Lookup(LookupCategory(c), t, t))
                self.emit(Sensor(t, t, NAME))
                return (THIS, t)
        raise CodegenError(f"run-time index into {layout!r}")

    def read(self, place: tuple, into: Var | None = None) -> MlogOperand:
        if len(place) == 1:
            return place[0]
        dest = into or self.temp()
        self.emit(memory.Read(dest, place[0], place[1]))
        return dest

    def write(self, place: tuple, value: MValue) -> None:
        if len(place) == 1:
            if value != place[0]:
                self.emit(Set(place[0], value))
        else:
            self.emit(memory.Write(value, place[0], place[1]))

    def copy_array(self, i: CopyArray) -> None:
        src = self.elements(i.src, i.src_indices)
        dst = self.elements(i.dest, i.dest_indices)
        # The checker allows no copy from an array into itself (a sub-array
        # can't be moved out of one), so source and destination don't overlap.
        assert i.src is not i.dest, "copy_array within one array"
        for s, d in zip(src, dst, strict=True):
            if len(d) == 1 and len(s) == 2:
                self.read(s, into=d[0])
            else:
                self.write(d, self.read(s))

    # Calls (§4.1).

    def call(self, c: Call) -> bool:
        callee = self.program.functions[c.function]
        pairs = []
        for p, a in zip(callee.params, c.args, strict=True):
            if isinstance(p, Array) or not self.named(p) or isinstance(a, Undef):
                continue
            pairs.append((self.var(p), self.operand(cast(Operand, a))))
        self.parallel_copy(pairs)
        entry = self.function_label(callee)
        if c.tail:
            self.emit(Set(self.ret(callee), self.ret(self.f)))
            self.emit(flow.Always(entry))
            return True
        back = self.label("ret")
        self.emit(SetLabel(self.ret(callee), back))
        self.emit(flow.Always(entry))
        self.emit(flow.LabelDef(back))
        scalars = [d for d in c.dests if not isinstance(d, Array)]
        for k, d in enumerate(scalars):
            if self.named(d):
                self.emit(Set(self.var(d), Var(f"_r{k}")))
        return False

    def function_label(self, f: Function) -> Label:
        return Label(f"_lfn{self.number[f.name]}")

    # The stack (§5).

    def stack_items(self, s: Save | Restore) -> list[tuple]:
        """What a ``save`` pushes, in order: its values, each element of its
        arrays, then the return address. Each is a place as ``elements``
        gives it: a variable, or a target and an address."""
        items: list[tuple] = [(self.var(v),) for v in s.values]
        for a in s.arrays:
            items += [self.static_place(a.layout, k) for k in range(a.size)]
        if s.ret:
            items.append((self.ret(self.f),))
        return items

    def stack_place(self) -> tuple[MlogOperand, MValue]:
        stack = self.program.stack
        assert stack is not None
        sp = Var("_sp")
        match stack.layout:
            case Memory(block=blk, base=base):
                assert base == 0
                return Building(blk), sp
            case Keyed(category=c, stride=1, phase=0):
                t = Var("_t0")
                self.emit(lookup.Lookup(LookupCategory(c), t, sp))
                self.emit(Sensor(t, t, NAME))
                return THIS, t
        raise AssertionError(stack.layout)

    def save(self, s: Save) -> None:
        stack = self.program.stack
        assert stack is not None
        sp = Var("_sp")
        self.temps = 1  # _t0 is the keyed stack's key
        if s.checked:
            self.to_stop(Cmp.GREATER_THAN, sp, stack.capacity - s.slots)
        for item in self.stack_items(s):
            value = self.read(item)
            target, address = self.stack_place()
            self.emit(_write(value, target, address))
            self.emit(_OPS["add"](sp, sp, 1))

    def restore(self, r: Restore) -> None:
        sp = Var("_sp")
        self.temps = 1
        for item in reversed(self.stack_items(r)):
            self.emit(_OPS["sub"](sp, sp, 1))
            into = item[0] if len(item) == 1 else Var("_t1")
            target, address = self.stack_place()
            self.emit(_read(into, target, address))
            if len(item) == 2:
                self.write(item, into)

    # Mindustry operations.

    def operation(self, op: Operation, dests: list[Value], args: list) -> None:
        """MINDUSTRY.md §5: the table builds the instructions. A unit method
        acts on the bound unit: the checker made sure it is its receiver (W5)."""
        operands: list[object] = []
        for a in args:
            if isinstance(a, Const) and isinstance(a.type, EnumType):
                operands.append(str(a.value))
            else:
                operands.append(self.operand(a))
        names = [self.var(d) if self.named(d) else self.temp() for d in dests]
        names += [self.temp() for _ in range(1 + op.temps - len(names))]
        result = names[0]
        if op.method == "within" and result in operands:
            # The result starts at 0 before the operands are read: give it
            # a temporary, so that it can't overwrite one of them.
            names[0] = self.temp()
        for instruction in op.build(names, operands):
            self.emit(instruction)
        if names[0] != result:
            self.emit(Set(result, names[0]))
        if op.name == "ubind":
            self.bound = names[0] if self.named(dests[0]) else None
        elif op.method == "unbind" or self.bound in names:
            self.bound = None

    def mindustry(self, i: Mindustry) -> None:
        match i:
            case Mindustry(name="print", args=[x]):
                self.emit(text.Print(self.operand(x)))
            case Mindustry(dests=[d], name="builtin", args=[Symbol(name=name)]):
                if self.named(d):
                    self.emit(Set(self.var(d), At(name)))
            case Mindustry(dests=[d], name="lookup", args=[Const(value=c), x]):
                if self.named(d):
                    self.emit(
                        lookup.Lookup(
                            LookupCategory(str(c)), self.var(d), self.operand(x)
                        )
                    )
            case Mindustry(dests=[d], name="sensor", args=[c, Symbol(name=prop)]):
                if self.named(d):
                    self.emit(Sensor(self.var(d), self.operand(c), At(prop)))
            case Mindustry(name="link"):
                pass  # its uses name the block (MINDUSTRY.md W1)
            case Mindustry(dests=dests, name=name, args=args) if name in OPERATIONS:
                self.operation(OPERATIONS[name], dests, args)
            case _:
                raise CodegenError(f"no code for {i.name}")


def _read(dest: Var, target: MlogOperand, address: MValue) -> memory.Read:
    return memory.Read(dest, cast(MemoryTarget, target), cast(MemoryAddress, address))


def _write(value: MValue, target: MlogOperand, address: MValue) -> memory.Write:
    return memory.Write(value, cast(MemoryTarget, target), cast(MemoryAddress, address))


def _number(value: float) -> int | float:
    v = float(value)
    if not math.isfinite(v) or abs(v) >= LONG:
        raise CodegenError(
            f"the constant {value!r} can't be written as an MLOG number literal "
            "(CODEGEN.md §2.1)"
        )
    if v.is_integer() and abs(v) <= 2**53:
        return int(v)
    return v


def _declarations(program: Program) -> list[Instruction]:
    storage = program.storage
    if storage is None or not storage.declared:
        return []
    order = [n for names in storage.content.values() for n in names]
    names = sorted(
        storage.declared,
        key=lambda n: (order.index(n) if n in order else len(order), n),
    )
    out: list[Instruction] = []
    for k in range(0, len(names), 6):
        group: list[MValue] = [ContentName(n) for n in names[k : k + 6]]
        group += [0] * (6 - len(group))
        out.append(draw.Triangle(*group))
    return out


def _resources(program: Program) -> list[str]:
    storage = program.storage
    assert storage is not None
    out = [
        f"memory block {b} ({n} numbers) for arrays" for b, n in storage.memory.items()
    ]
    out += [
        f"content category {c} for keyed arrays" for c in sorted(storage.categories)
    ]
    if storage.declared:
        out.append(f"{len(storage.declared)} keyed names declared")
    stack = program.stack
    if stack is not None:
        match stack.layout:
            case Memory(block=blk):
                out.append(f"stack in memory block {blk}, {stack.capacity} slots")
            case Keyed(category=c):
                out.append(
                    f"stack keyed in content category {c}, {stack.capacity} slots"
                )
    return out


DRAW_BUFFER = 256
TEXT_BUFFER = 400


def _warnings(program: Program) -> list[str]:
    """Buffers the compiler can't always count (MINDUSTRY.md §6)."""
    functions = [("", program.main), *program.functions.items()]
    graph = call_graph(program)

    def ops(f: Function) -> set[str]:
        return {i.name for b in f.blocks for i in b.instrs if isinstance(i, Mindustry)}

    draws = {n: any(o.startswith("draw_") for o in ops(f)) for n, f in functions}
    flushes = {n: "Building.drawflush" in ops(f) for n, f in functions}
    for table in (draws, flushes):
        changed = True
        while changed:
            changed = False
            for n, _ in functions:
                if not table[n] and any(table[c] for c in graph.edges[n]):
                    table[n] = changed = True

    out: list[str] = []
    for name, f in functions:
        where = f"function '{name}'" if name else "the entry point"
        for loop in loops(Dominators(f)):
            names = {
                i.function if isinstance(i, Call) else i.name
                for b in loop.blocks
                for i in b.instrs
                if isinstance(i, (Call, Mindustry))
            }
            drawn = any(n.startswith("draw_") or draws.get(n, False) for n in names)
            flushed = any(
                n == "Building.drawflush" or flushes.get(n, False) for n in names
            )
            if drawn and not flushed:
                out.append(
                    f"{where}: a loop draws without a drawflush; the draw buffer "
                    f"holds {DRAW_BUFFER} commands"
                )
                break
        for b in f.blocks:
            printed = 0
            for i in b.instrs:
                if isinstance(i, Call) or (
                    isinstance(i, Mindustry) and i.name == "Building.printflush"
                ):
                    printed = 0
                elif (
                    isinstance(i, Mindustry)
                    and i.name == "print"
                    and isinstance(i.args[0], Const)
                    and isinstance(i.args[0].value, str)
                ):
                    printed += len(i.args[0].value)
                    if printed > TEXT_BUFFER:
                        out.append(
                            f"{where}: more than {TEXT_BUFFER} characters are "
                            "printed before a printflush; the text buffer holds "
                            f"{TEXT_BUFFER}"
                        )
                        break
    return out


def _reachable(program: Program) -> list[Function]:
    graph = call_graph(program)
    seen = {""}
    work = [""]
    while work:
        for callee in graph.edges[work.pop()]:
            if callee not in seen:
                seen.add(callee)
                work.append(callee)
    return [f for name, f in program.functions.items() if name in seen]


def _binders(program: Program) -> set[str]:
    """Functions with a ``ubind``, or that call one (MINDUSTRY.md W5)."""
    graph = call_graph(program)
    functions = {"": program.main, **program.functions}
    binders: set[str] = set()
    changed = True
    while changed:
        changed = False
        for name in graph.postorder:
            if name in binders or name not in functions:
                continue
            if any(c in binders for c in graph.edges.get(name, ())) or any(
                isinstance(i, Mindustry) and i.name == "ubind"
                for b in functions[name].blocks
                for i in b.instrs
            ):
                binders.add(name)
                changed = True
    return binders


def _drop_dead_copies(out: list[Instruction | flow.LabelDef]) -> None:
    """Leave out ``set _vN x`` when no line reads ``_vN``, repeating until
    none is left. A value's name is read only by the lines that name it
    (STORAGE.md §7), so this looks at the whole program: an argument a
    callee never reads, such as a unit it only controls (MINDUSTRY.md W5),
    or ``set v @unit`` when every use read ``@unit``. A removed line becomes
    a label nothing jumps to, so the lines are counted the same way."""

    def read(i: Instruction) -> list[str]:
        if isinstance(i, SetLabel):
            return []
        tokens = i.to_mlog().split()
        return tokens[2:] if isinstance(i, Set) else tokens[1:]

    while True:
        names: set[str] = set()
        for i in out:
            if not isinstance(i, flow.LabelDef):
                names.update(read(i))
        dead = [
            k
            for k, i in enumerate(out)
            if isinstance(i, Set)
            and isinstance(i.dest, Var)
            and i.dest.name.startswith("_v")
            and i.dest.name not in names
        ]
        if not dead:
            return
        for k in dead:
            out[k] = flow.LabelDef(Label(f"_ldead{k}"))


def _drop_final_end(out: list[Instruction]) -> bool:
    """Leave out a final ``end``: past the last line, MLOG starts over just
    the same. A jump to it goes to line 0 instead, unless something already
    jumps to line 0, which would then be ambiguous (CODEGEN.md G8)."""
    if len(out) < 2 or not isinstance(out[-1], flow.End):
        return False
    if any(
        (isinstance(i, flow.Jump) and i.address == 0)
        or (isinstance(i, SetLabel) and i.line == 0)
        for i in out
    ):
        return False
    last = len(out) - 1
    for i in out:
        if isinstance(i, flow.Jump) and i.address == last:
            i.address = 0
        elif isinstance(i, SetLabel) and i.line == last:
            i.line = 0
    out.pop()
    return True


def _resolve(items: list[Instruction | flow.LabelDef]) -> list[Instruction]:
    lines: dict[Label, int] = {}
    out: list[Instruction] = []
    for i in items:
        if isinstance(i, flow.LabelDef):
            lines[i.label] = len(out)
        else:
            out.append(i)
    for i in out:
        if isinstance(i, flow.Jump) and isinstance(i.address, Label):
            i.address = lines[i.address]
        elif isinstance(i, SetLabel):
            i.line = lines[i.label]
    return out


def generate(
    program: Program, declare_unreached: bool = False, check_limit: bool = True
) -> Output:
    """MLOG for ``program`` after storage selection and call planning."""
    if program.storage is None:
        raise ValueError("code generation runs after storage selection and planning")
    names = name_values(program)
    em = _Emitter(program, names)
    sizes: dict[str, int] = {}

    spans: list[tuple[str, int, int]] = []

    def counted(name: str, start: int) -> None:
        spans.append((name, start, len(em.out)))

    declarations = _declarations(program)
    if declarations and not declare_unreached:
        # The first run only: later runs would draw the previous run's
        # values (MINDUSTRY.md §6).
        past = em.label("decl")
        start = len(em.out)
        em.out.append(flow.NotEqual(past, DECLARED, 0))
        em.out.extend(declarations)
        em.out.append(Set(DECLARED, 1))
        em.out.append(flow.LabelDef(past))
        counted("(declarations)", start)
    start = len(em.out)
    executed: dict[str, int] = {}
    em.function(program.main)
    counted("", start)
    for f in _reachable(program):
        start = len(em.out)
        em.emit(flow.LabelDef(em.function_label(f)))
        em.function(f)
        counted(f.name, start)
    if em.stop_used:
        em.emit(flow.LabelDef(em.stop))
        em.emit(flow.Stop())
        sizes["(stop)"] = 1
    if declarations and declare_unreached:
        start = len(em.out)
        em.out.extend(declarations)
        counted("(declarations)", start)
    _drop_dead_copies(em.out)
    for name, start, end in spans:
        sizes[name] = sum(
            1 for i in em.out[start:end] if not isinstance(i, flow.LabelDef)
        )
        if not name.startswith("("):
            executed[name] = em.executed_in(start, end)
    instructions = _resolve(em.out)
    restarts = _drop_final_end(instructions)
    if restarts:
        sizes[""] -= 1
        executed[""] -= 1
    output = Output(
        instructions,
        sizes,
        dict(program.inlined),
        executed,
        _resources(program),
        _warnings(program),
        restarts,
    )
    for i in output.instructions:
        i.to_mlog()  # final validation: every operand serializes
    if check_limit and output.lines > LIMIT:
        raise CodegenError(
            f"the program needs {output.lines} instructions, more than the "
            f"{LIMIT} a processor holds\n{output.report()}"
        )
    return output


__all__ = ("LIMIT", "CodegenError", "Output", "generate", "serialize")
