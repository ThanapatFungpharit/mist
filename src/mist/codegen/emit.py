"""IR to MLOG (CODEGEN.md).

The program must have been through storage selection and call planning.
Each IR instruction becomes a fixed MLOG sequence (G3); blocks are laid out
in reverse postorder (G4); labels are resolved to line numbers (G1).
"""

from __future__ import annotations

import math
from collections import Counter
from collections.abc import Iterable
from dataclasses import dataclass, field
from functools import partial
from itertools import repeat
from typing import Literal, Self, cast, override

from mist import world
from mist.calls.bound import stacked_returns
from mist.calls.graph import call_graph
from mist.calls.remote import CALL, WAIT
from mist.codegen.dispatch import Arm, Dispatch, Dispatches
from mist.instructions import draw, flow, lookup, memory, op, text
from mist.instructions.block import Sensor
from mist.instructions.common import Instruction
from mist.instructions.draw.model import Draw
from mist.instructions.operands import (
    COUNTER,
    NAME,
    THIS,
    Building,
    ContentName,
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
from mist.instructions.set import Set, StrictEqual
from mist.ir.interp import table_element
from mist.ir.nodes import (
    Address,
    Array,
    Bank,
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
    Instr,
    Jump,
    Key,
    Keyed,
    Layout,
    Load,
    Memory,
    Mindustry,
    Op,
    Operand,
    OpKind,
    Program,
    Range,
    Restore,
    Return,
    Save,
    Scalar,
    Slot,
    Spanned,
    Store,
    Symbol,
    Table,
    TableName,
    TextRead,
    Undef,
    Unreachable,
    Value,
)
from mist.numbers import Number
from mist.opt.cfg import Conditions, _known
from mist.opt.dom import Dominators, loops
from mist.opt.freq import Probabilities, program_frequencies, solve
from mist.opt.ranges import constant_range, integral_values
from mist.opt.util import predecessors
from mist.processors import Helper, Kind
from mist.semantics.mindustry import (
    EXPORT_READ,
    EXPORT_WRITE,
    OPERATIONS,
    TEAM_OF,
    Operation,
)
from mist.semantics.types import STR, EnumType
from mist.storage.names import Names, element_name, name_values

LIMIT = 1000
"""Instructions in one processor (DOCS §6.1)."""

CODE_MAX = 100 * 1024
"""The most characters of code a processor takes (``LogicBlock.maxByteLen``,
build 160; generated code is ASCII, a byte each)."""

LONG = 2.0**63


class CodegenError(Exception):
    pass


# Operands the instruction layer has no class for.


@dataclass(frozen=True, slots=True)
class At(MlogOperand):
    """A built-in variable or content constant: ``@tick``, ``@copper``."""

    name: str

    @override
    def to_mlog(self) -> Mlog:
        return f"@{self.name}"


class SetLabel(Instruction):
    """``set dest <line>``: a return address (DOCS §7.3)."""

    __slots__ = ("dest", "label", "line")

    def __init__(self, dest: Var, label: Label):
        self.dest = dest
        self.label = label
        self.line: int | None = None

    @override
    def copy(self) -> Self:
        new = type(self)(self.dest, self.label)
        new.line = self.line
        return new

    @override
    def to_mlog(self) -> Mlog:
        assert self.line is not None, "unresolved label"
        return f"set {serialize_dest(self.dest)} {self.line}"


class PushLabel(Instruction):
    """``write <line> target address``: push a return address (CALLS.md C5,
    returns on the stack)."""

    __slots__ = ("address", "label", "line", "target")

    def __init__(self, label: Label, target: MlogOperand, address: MValue):
        self.label = label
        self.target = target
        self.address = address
        self.line: int | None = None

    @override
    def copy(self) -> Self:
        new = type(self)(self.label, self.target, self.address)
        new.line = self.line
        return new

    @override
    def to_mlog(self) -> Mlog:
        assert self.line is not None, "unresolved label"
        return f"write {self.line} {serialize(self.target)} {serialize(self.address)}"


class PopReturn(Instruction):
    """``read @counter target address``: return to the address on top of
    the stack, which only ``PushLabel`` wrote."""

    __slots__ = ("address", "target")

    def __init__(self, target: MlogOperand, address: MValue):
        self.target = target
        self.address = address

    @override
    def copy(self) -> Self:
        return type(self)(self.target, self.address)

    @override
    def to_mlog(self) -> Mlog:
        return f"read @counter {serialize(self.target)} {serialize(self.address)}"


class TableJump(Instruction):
    """``op add @counter <index> <line + offset>``: into a ``@counter``
    table at ``label`` (STORAGE.md §5.7)."""

    __slots__ = ("index", "label", "line", "offset")

    def __init__(self, index: Var, label: Label, offset: int):
        self.index = index
        self.label = label
        self.offset = offset
        self.line: int | None = None

    @override
    def copy(self) -> Self:
        new = type(self)(self.index, self.label, self.offset)
        new.line = self.line
        return new

    @override
    def to_mlog(self) -> Mlog:
        assert self.line is not None, "unresolved label"
        return f"op add @counter {serialize(self.index)} {self.line + self.offset}"


def characters(codes: Iterable[int]) -> str:
    """A string literal's contents, with these character codes: printable
    ASCII as it is, the rest as ``\\uXXXX`` (``LAssembler.unescape``)."""
    return "".join(
        chr(n) if 32 <= n < 127 and chr(n) not in '"\\{' else f"\\u{n:04x}"
        for n in codes
    )


class TableRead(Instruction):
    """``read @counter "<lines>" index``: jump to the line whose number is
    the character at ``index`` of the string (build 160's ``ReadI`` on a
    string). Out of range, the read gives NaN and execution falls through
    (research/OPTIMIZER-RESEARCH.md §1.2): ``falls`` says whether the index
    may be (G4, ``mist.codegen.dispatch``)."""

    __slots__ = ("falls", "index", "labels", "lines")

    def __init__(self, index: MValue, labels: list[Label], falls: bool = False):
        self.index = index
        self.labels = labels
        self.falls = falls
        self.lines: list[int] | None = None

    @override
    def copy(self) -> Self:
        new = type(self)(self.index, self.labels, self.falls)
        new.lines = self.lines
        return new

    def text(self) -> str:
        assert self.lines is not None, "unresolved label"
        return characters(self.lines)

    @override
    def to_mlog(self) -> Mlog:
        return f'read @counter "{self.text()}" {serialize(self.index)}'


class TextLookup(Instruction):
    """``read dest "<codes>" index``: the code of a character of a constant
    string, ``null`` past its ends (STORAGE.md §5.8). ``text`` is the codes,
    or a variable that holds the string (``SetText``)."""

    __slots__ = ("dest", "index", "text")

    def __init__(self, dest: Var, text: tuple[int, ...] | Var, index: MValue):
        self.dest, self.text, self.index = dest, text, index

    @override
    def copy(self) -> Self:
        return type(self)(self.dest, self.text, self.index)

    @override
    def to_mlog(self) -> Mlog:
        held = self.text
        source = held.to_mlog() if isinstance(held, Var) else f'"{characters(held)}"'
        return f"read {serialize_dest(self.dest)} {source} {serialize(self.index)}"


class SetText(Instruction):
    """``set dest "<codes>"``: hold a constant string read in several
    places, once, on the first run."""

    __slots__ = ("codes", "dest")

    def __init__(self, dest: Var, codes: tuple[int, ...]):
        self.dest, self.codes = dest, codes

    @override
    def copy(self) -> Self:
        return type(self)(self.dest, self.codes)

    @override
    def to_mlog(self) -> Mlog:
        return f'set {serialize_dest(self.dest)} "{characters(self.codes)}"'


class Declaring(Instruction):
    """A line that also declares keyed names in operands it leaves unused,
    written after its own (CODEGEN.md G16). Only the final, numbered lines
    hold one: nothing reads its operands after that."""

    __slots__ = ("line", "names")

    def __init__(self, line: Instruction, names: tuple[str, ...]):
        assert len(names) <= unused_operands(line)
        self.line, self.names = line, names

    @override
    def copy(self) -> Self:
        return type(self)(self.line.copy(), self.names)

    @override
    def to_mlog(self) -> Mlog:
        return " ".join([self.line.to_mlog(), *self.names])


def unused_operands(line: Instruction) -> int:
    """How many operands the game reads for ``line`` that it writes none
    of, at the end of the line (CODEGEN.md G16): the two values of
    ``jump … always``, the second operand of a unary ``op``, and what a
    ``draw`` leaves of its six. The game names every operand of every line
    when it loads the program, used or not."""
    if type(line) is flow.Always:
        return 2
    if isinstance(line, op.UnaryOp):
        return 1
    if isinstance(line, Draw):
        return 6 - len(line.operands())
    return 0


class Select(Instruction):
    """``select dest <cmp> a b x y``: ``dest = a <cmp> b ? x : y`` (build
    160's ``SelectI``)."""

    __slots__ = ("a", "b", "cmp", "dest", "x", "y")

    def __init__(self, dest: Var, cmp: Cmp, a: MValue, b: MValue, x: MValue, y: MValue):
        self.dest, self.cmp, self.a, self.b, self.x, self.y = dest, cmp, a, b, x, y

    @override
    def copy(self) -> Self:
        return type(self)(self.dest, self.cmp, self.a, self.b, self.x, self.y)

    @override
    def to_mlog(self) -> Mlog:
        args = " ".join(serialize(v) for v in (self.a, self.b, self.x, self.y))
        return f"select {serialize_dest(self.dest)} {self.cmp.value} {args}"


_JUMPS: dict[Cmp, type[flow.Jump]] = {
    Cmp.EQUAL: flow.Equal,
    Cmp.NOT_EQUAL: flow.NotEqual,
    Cmp.LESS_THAN: flow.LessThan,
    Cmp.LESS_THAN_EQ: flow.LessThanEq,
    Cmp.GREATER_THAN: flow.GreaterThan,
    Cmp.GREATER_THAN_EQ: flow.GreaterThanEq,
}

ROTATE_MAX = 16
"""The most header instructions copied to put a loop's test at the bottom.
A size-for-speed trade (DOCS §8.1): a program it pushes past the limit is
generated again without it."""


def _surely(cmp: Cmp, x: object, y: object) -> bool:
    """Whether ``x cmp y`` holds, both being numbers in MLOG."""
    if not all(isinstance(v, (int, float)) and not isinstance(v, bool) for v in (x, y)):
        return False
    assert isinstance(x, (int, float)) and isinstance(y, (int, float))
    match cmp:
        case Cmp.LESS_THAN:
            return x < y
        case Cmp.LESS_THAN_EQ:
            return x <= y
        case Cmp.GREATER_THAN:
            return x > y
        case Cmp.GREATER_THAN_EQ:
            return x >= y
        case _:  # equality is approximate in MLOG: left alone
            return False


def _close(a: float, b: float) -> bool:
    return abs(a - b) <= 1e-9 * max(abs(a), abs(b), 1.0)


def _decided(cmp: Cmp, left: object, right: object) -> bool | None:
    """Whether ``left cmp right`` always or never holds, from the operands'
    proven ranges (a value with a range is never ``null``); ``None`` when
    unknown. Equality is left alone: MLOG's ``equal`` is approximate."""
    a = (
        constant_range(left)
        if isinstance(left, Const)
        else getattr(left, "range", None)
    )
    b = (
        constant_range(right)
        if isinstance(right, Const)
        else getattr(right, "range", None)
    )
    if not isinstance(a, Range) or not isinstance(b, Range):
        return None
    match cmp:
        case Cmp.LESS_THAN:
            return True if a.hi < b.lo else False if a.lo >= b.hi else None
        case Cmp.LESS_THAN_EQ:
            return True if a.hi <= b.lo else False if a.lo > b.hi else None
        case Cmp.GREATER_THAN:
            return True if a.lo > b.hi else False if a.hi <= b.lo else None
        case Cmp.GREATER_THAN_EQ:
            return True if a.lo >= b.hi else False if a.hi < b.lo else None
    return None


def _rotatable(i: object) -> bool:
    """Whether a header instruction may be copied to the bottom of its
    loop: running a copy instead of the header changes nothing, except for
    calls (return labels, saves) and unit binding (MINDUSTRY.md W5), which
    the emitter tracks along the code."""
    if isinstance(i, (Call, Save, Restore)):
        return False
    return not (isinstance(i, Mindustry) and i.name in ("ubind", "unbind"))


_OPS: dict[str, type] = {
    keyword: cls
    for cls in vars(op).values()
    if isinstance(cls, type)
    and isinstance(keyword := getattr(cls, "keyword", None), str)
}


def function_label(program: Program, name: str) -> Label:
    """The label of the function ``name``'s first line."""
    names = [program.main.name, *program.functions]
    return Label(f"_lfn{names.index(name)}")


type MValue = MlogOperand | int | float | None
type Place = tuple[Var] | tuple[MemoryTarget, MemoryAddress]
"""Where a value lives: a variable, or a memory target and an address."""
type FillStorage = tuple[Literal["mem", "key"], str] | tuple[Literal["table"], Table]
"""The storage a run of stores fills (``Emitter.fill_place``): a memory block,
a content category, or a table."""


class _Copy:
    """A loop test copied to the bottom of its loop (G4), as a node of the
    flow that weighs lines (G11)."""

    __slots__ = ("header",)

    def __init__(self, header: Block):
        self.header = header


type Node = Block | _Copy
type Flow = tuple[Node | None, float]
"""How often lines run: a node's runs times a factor (G11)."""


UNIT_AT = At("unit")

DECLARED = Var("_decl")
# A table call's arguments and result (STORAGE.md §5.7).
TABLE_INDEX = Var("_tbi")
TABLE_ENTRY = Var("_tbe")
TABLE_RETURN = Var("_tbr")
TABLE_NAME = Var("_tbn")
"""Set once the keyed declarations have run (MINDUSTRY.md §6)."""


@dataclass
class Output:
    """Generated MLOG and its size report (CODEGEN.md G6)."""

    instructions: list[Instruction]
    sizes: dict[str, int]
    """Lines per function (the entry function is ``""``), plus
    ``"(declarations)"`` and ``"(stop)"`` when present."""
    inlined: dict[str, tuple[int, int]] = field(default_factory=dict)
    executed: dict[str, float] = field(default_factory=dict)
    """An estimate of the instructions each function executes per run of
    the program: each line weighted by how often its block runs
    (``mist.opt.freq``, G11), calls included."""
    resources: list[str] = field(default_factory=list)
    """What the program needs besides instructions: memory blocks, content
    categories for keyed arrays, the stack."""
    warnings: list[str] = field(default_factory=list)
    """Buffers that may overflow (MINDUSTRY.md §6)."""
    restarts_at_zero: bool = False
    """Whether the final ``end`` was left out: every jump to line 0 then
    starts the program over (CODEGEN.md G8)."""
    estimate: float = 0.0
    """The estimated instructions the whole program runs per run (G11),
    what each tail-duplicated copy saves included: ``executed`` weighs a
    copy's lines without taking them off the lines it copies."""
    helpers: tuple[tuple[Helper, Output], ...] = ()
    """The program of each helper processor that runs functions for this
    one, with the processor it runs on (CALLS.md C8)."""
    selectable: bool = False
    """Whether a ``select``, which needs the build guard, could replace some
    jump (G17)."""
    processor: Kind | None = None
    """The kind of processor this program is for, with ``#[parallel(…)]``."""
    ticks: float = 0.0
    """With helpers, the estimated ticks per run of the program (C8)."""

    @property
    def text(self) -> str:
        return "".join(i.to_mlog() + "\n" for i in self.instructions)

    @property
    def lines(self) -> int:
        return len(self.instructions)

    def report(self) -> str:
        rows = [
            f"{self.lines} of {LIMIT} instructions",
            "  lines  executed  function (executed: estimated per run, G11)",
        ]
        for name, n in sorted(self.sizes.items(), key=lambda x: -x[1]):
            run = self.executed.get(name)
            shown = f"{run:8.1f}" if run is not None else " " * 8
            rows.append(f"  {n:5}  {shown}  {name or '(entry)'}")
        for name, (sites, size) in sorted(self.inlined.items()):
            rows.append(
                f"  inlined {name}: {sites} call site(s), {size} IR instructions"
            )
        rows += [f"  {r}" for r in self.resources]
        if self.processor is not None:
            rows.append(f"  runs on a {self.processor} processor")
        if self.helpers:
            rows.append(f"  {self.ticks:.1f} ticks per run, estimated (CALLS.md C8)")
        for helper, output in self.helpers:
            rows.append(f"{helper.name} ({helper.kind} processor):")
            rows += [f"  {r}" for r in output.report().splitlines()]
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
        self.stacked = stacked_returns(program)
        """Functions whose return addresses live on the stack."""
        self.ret_reserved = False
        """Whether a ``save`` just counted the next call's return address."""
        self.stop = Label("_lstop")
        self.stop_used = False
        self.temps = 0
        self.once: set[int] = set()
        """Stores already emitted in the first-run block (``_constant_inits``),
        by ``id``."""
        self.loop_fills = False
        self.rotate = True
        self.rotating = False
        """Initialize runs of equal stores as loops (``fill``): set when the
        program would not fit otherwise (DECISIONS.md V8, "Later")."""
        self.fills = 0
        """How many runs became loops."""
        self._content_index: dict[str, dict[str, int]] = {}
        self.weights: dict[Label, float] = {}
        """Each block label's weight in ``Output.executed``: how often the
        block runs per run of the program (G11)."""
        self.frequency: dict[Function, dict[Block, float]] = {}
        """How often each block runs per run of the program (G11)."""
        self.probability: dict[Function, Probabilities] = {}
        """Each function's edge probabilities (G11)."""
        self.flow: Flow = (None, 1.0)
        """How often the lines being emitted run: a block's actual runs
        times a factor, resolved when the function is done (G11)."""
        self.pending: dict[Label, Flow] = {}
        """Each edge's label, with how often its lines run."""
        self.redirects: list[tuple[Node, Edge, Block, float]] = []
        """Edges whose jump goes past a branch it settles (``destination``):
        the block it leaves, the edge, where it goes, and its chance."""
        self.copies: list[tuple[_Copy, Block, float]] = []
        """Loop tests copied to the bottom (G4), each with the block whose
        edge to the header it takes and that edge's chance."""
        self.call_drift = 0
        """Blocks with a call whose frequency a redirect changed, leaving the
        callee's estimate stale: never, so far. Code generation doesn't read
        it; ``tests/test_conserve.py`` asserts it stays 0."""
        self.stops: list[Flow] = []
        """The flow sure to reach ``stop``, in this function."""
        self.stop_weight = 0.0
        """How often ``stop`` runs."""
        self.depth_of: dict[Label, int] = {}
        """Each block label's loop depth. Code generation doesn't read it:
        ``research/estimate/accuracy.py`` compares the estimate against the
        ``10^d`` weights it replaced (CODEGEN.md G11)."""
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
        self.fused: set[int] = set()
        """Reads of a constant string already emitted, as their own bounds
        check, by ``id`` (``check_read``)."""
        self.texts = _held_texts(program)
        """The variable that holds each constant string read in more than
        one place, or too long to repeat."""
        self.tables: dict[Table, Label] = {}
        """The ``@counter`` table of each table array a lookup uses."""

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
        # A stack that overflows, or an index out of range, never happens by
        # the estimate, unless the jump is sure to be taken (G11).
        if cmp is None or _surely(cmp, x, y):
            self.stops.append(self.flow)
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
        self.dom = dom
        self.conditions = Conditions(dom)
        order = dom.rpo
        self.dispatches = _dispatches(self.program, f, self.preds, order)
        depth = {b: 0 for b in order}
        found = loops(dom)
        self.loop_of = {loop.header: loop for loop in found}
        for loop in found:
            for b in loop.blocks:
                depth[b] += 1
        self.block_labels = {b: self.label("b") for b in order}
        self.depth = depth
        self.absorbed = {t for d in self.dispatches.values() for t in d.tests}
        """Tests that a dispatch makes: they have no code of their own, so
        nothing may jump to one."""
        for n, b in enumerate(order):
            self.current = b
            self.next = order[n + 1] if n + 1 < len(order) else None
            self.emit(flow.LabelDef(self.block_labels[b]))
            self.flow = (b, 1.0)
            if b not in self.absorbed:
                self.block(b)
        # Each line weighs as often as it runs (Output.executed).
        runs = self.solved(order)
        for b in order:
            label = self.block_labels[b]
            self.weights[label] = runs[b]
            self.depth_of[label] = depth[b]
        for label, (node, factor) in self.pending.items():
            if node is not None and node in runs:
                self.weights[label] = runs[node] * factor
        self.stop_weight += sum(
            runs[node] * factor
            for node, factor in self.stops
            if node is not None and node in runs
        )
        self.pending = {}
        self.copies = []
        self.redirects = []
        self.stops = []

    def solved(self, order: list[Block]) -> dict[Node, float]:
        """How often each block, and each loop test copied to the bottom
        (G4), runs: the estimate's frequencies, solved again along the
        edges as they were emitted (``mist.opt.freq.solve``, G11). A copy
        takes its back edge from the header, with the header's chances;
        a jump past a branch it settles takes its chance to where it goes."""
        runs = self.frequency.get(self.f, {})
        if not runs or not order:
            return {b: 10.0 ** self.depth.get(b, 0) for b in order}
        if not self.copies and not self.redirects:
            return {b: runs.get(b, 0.0) for b in order}
        given = self.probability.get(self.f, {})
        probs: dict[Node, dict[Node, float]] = {
            b: {k: p for k, p in d.items()} for b, d in given.items()
        }

        def move(source: Node, old: Node, new: Node, chance: float) -> None:
            d = probs.setdefault(source, {})
            left = d.get(old, 0.0) - chance
            if left > 1e-12:
                d[old] = left
            else:
                d.pop(old, None)
            d[new] = d.get(new, 0.0) + chance

        for copy, latch, chance in self.copies:
            probs[copy] = {k: p for k, p in given.get(copy.header, {}).items()}
            move(latch, copy.header, copy, chance)
        for source, e, target, chance in self.redirects:
            move(source, e.target, target, chance)
        nodes: list[Node] = [*order, *(c for c, _, _ in self.copies)]
        solved = solve(nodes, probs, order[0], runs.get(order[0], 1.0))
        for b in order:
            if any(isinstance(i, Call) for i in b.instrs) and not _close(
                solved.get(b, 0.0), runs.get(b, 0.0)
            ):
                self.call_drift += 1
        return solved

    def executed_in(self, start: int, end: int) -> float:
        """The estimate of ``Output.executed`` for the lines in a span."""
        total = 0.0
        weight: float = 1.0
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
        skip_to = 0
        for n, i in enumerate(b.instrs):
            if n < skip_to:
                continue
            self.temps = 0
            if id(i) in self.once:
                continue
            if self.loop_fills and isinstance(i, Store):
                end = self.fill(b.instrs, n)
                if end is not None:
                    skip_to = end
                    continue
            if isinstance(i, Check) and self.check_read(b.instrs, n):
                continue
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

    def test_at_bottom(self, e: Edge) -> bool:
        """Emit, in place of ``jump <header>`` on a loop's back edge, a copy
        of the header's test that jumps back into the loop (G4). Each pass
        then runs one jump instead of two. The header stays where it is, so
        the first test, and a loop that runs zero times, are unchanged; the
        copy runs the same instructions the header would, once, after the
        same edge copies, so ``break``, ``continue`` and nested loops see
        what they would have. A header of at most ``ROTATE_MAX``
        instructions is copied, unless it calls or binds a unit
        (``_rotatable``); its other effects run as often as before, since
        the copy runs in place of the header. Returns whether it was
        emitted."""
        h = e.target
        loop = self.loop_of.get(h)
        t = h.terminator
        if (
            self.rotating
            or not self.rotate
            or loop is None
            or self.current not in loop.blocks
            or not isinstance(t, Branch)
            or h in self.dispatches
            or len(h.instrs) > ROTATE_MAX
            or not all(_rotatable(i) for i in h.instrs)
        ):
            return False
        inside = [x for x in (t.then, t.otherwise) if x.target in loop.blocks]
        if len(inside) != 1 or self.edge_copies(inside[0]):
            return False
        (stay,) = inside
        leave = t.otherwise if stay is t.then else t.then
        cmp = t.cmp if stay is t.then else t.cmp.negate()
        saved = self.current
        saved_bound = self.bound
        self.rotating = True
        self.current = h
        # The copy is emitted as the header is: with no unit known bound.
        self.bound = None
        for n, i in enumerate(h.instrs):
            self.temps = 0
            if not (isinstance(i, Check) and self.check_read(h.instrs, n)):
                self.instr(i)
        self.temps = 0
        self.bound = saved_bound
        self.emit(
            _JUMPS[cmp](
                self.block_labels[stay.target],
                self.operand(t.left),
                self.operand(t.right),
            )
        )
        # The copy runs as often as the back edge is taken, in place of the
        # header; the way out of it, as often as that leaves (G11).
        copy = _Copy(h)
        latch, chance = self.flow
        if isinstance(latch, Block):
            self.copies.append((copy, latch, chance))
        leaves = self.probability.get(self.f, {}).get(h, {}).get(leave.target, 0.0)
        self.weigh((copy, leaves))
        self.take(leave)
        self.current = saved
        self.rotating = False
        return True

    def destination(self, e: Edge) -> Block:
        """Where a jump along ``e`` goes once its copies are made: past a
        block that only branches, when the branch's condition is settled
        where ``e`` leaves (``mist.opt.cfg._known``) and the side it takes
        needs no copies. The IR can't skip such a block when its parameters
        are used further on; in MLOG they are only the copies on ``e``."""
        target = e.target
        u = target.terminator
        if (
            target.instrs
            or not isinstance(u, Branch)
            or u.then.target is u.otherwise.target
        ):
            return target
        if any(isinstance(x, Value) and x in target.params for x in (u.left, u.right)):
            # A test of the block's parameters: settled when the ranges of
            # what ``e`` passes decide it (O10).
            passed: dict[Operand, Operand] = dict(
                zip(target.params, e.args, strict=True)
            )
            holds = _decided(
                u.cmp, passed.get(u.left, u.left), passed.get(u.right, u.right)
            )
        else:
            holds = _known(self.current, e, u, self.conditions, self.preds)
        if holds is None:
            return target
        side = u.then if holds else u.otherwise
        if (
            self.edge_copies(side)
            or side.target is target
            or side.target in self.absorbed
        ):
            return target
        return side.target

    def edge_weight(self, b: Block, e: Edge) -> Flow:
        """How often the edge ``e`` out of ``b`` is taken, for each run of
        ``b``'s own lines (G11)."""
        p = self.probability.get(self.f, {}).get(b, {}).get(e.target, 1.0)
        t = b.terminator
        if isinstance(t, Branch) and t.then.target is t.otherwise.target:
            p /= 2  # both sides into one block: each its half
        return (b, p)

    def weigh(self, weight: Flow, label: Label | None = None) -> None:
        """Start lines that run ``weight`` times: the lines of one edge of
        a branch run only as often as it is taken (G11)."""
        if label is None:
            label = self.label("w")
            self.emit(flow.LabelDef(label))
        self.pending[label] = weight
        self.flow = weight

    def to(self, e: Edge, weight: Flow) -> Block:
        """Where a jump along ``e`` goes (``destination``); a branch it
        jumps past runs that much less often (G11)."""
        target = self.destination(e)
        if target is not e.target:
            self.redirect(e, target, weight)
        return target

    def redirect(self, e: Edge, target: Block, weight: Flow) -> None:
        """The flow ``weight`` along ``e`` goes to ``target`` instead (G11)."""
        source, chance = weight
        if source is not None:
            self.redirects.append((source, e, target, chance))

    def take(self, e: Edge) -> None:
        self.parallel_copy(self.edge_copies(e))
        if e.target is not self.next and self.test_at_bottom(e):
            return
        # Falling through into a branch costs no more than jumping past it,
        # and jumping would add a line.
        self.goto(e.target if e.target is self.next else self.to(e, self.flow))

    def dispatch(self, b: Block) -> bool:
        """Emit the tests of one value starting at ``b`` as one
        ``read @counter`` (``mist.codegen.dispatch``), on build 160. The arm
        for values past the string comes right after it; then each arm
        whose edge has copies gets lines of its own. Returns whether it was
        emitted."""
        found = self.dispatches.get(b)
        if found is None:
            return False
        index = self.operand(found.value)
        if found.content:
            at = self.temp()
            self.emit(Sensor(at, index, At("id")))
            index = at
        elif found.offset:
            at = self.temp()
            self.emit(_OPS["sub"](at, index, found.offset))
            index = at
        later: dict[int, tuple[Label, Arm]] = {}
        """The arms with lines of their own, by their edge's ``id``."""
        labels: dict[int, Label] = {}

        def label_for(arm: Arm) -> Label:
            source, e = arm
            if id(e) not in labels:
                if self.edge_copies(e):
                    labels[id(e)] = self.label("case")
                    later[id(e)] = (labels[id(e)], arm)
                else:
                    target = self.to(e, self.edge_weight(source, e))
                    labels[id(e)] = self.block_labels[target]
            return labels[id(e)]

        table = [label_for(arm) for arm in found.table]
        if found.absent is not None:
            # ``null`` and content without an index read as index 0 too:
            # that arm tests for the content itself.
            first = self.label("first")
            absent, table[0] = label_for(found.absent), first
        # No arm falls through: others may follow it.
        saved, self.next = self.next, None
        self.emit(TableRead(index, table, falls=found.outside is not None))
        if found.outside is not None:
            source, e = found.outside
            own = later.pop(id(e), None)
            self.weigh(self.edge_weight(source, e), own[0] if own else None)
            if own:
                self.emit(flow.LabelDef(own[0]))
            self.take(e)
        if found.absent is not None:
            assert found.first is not None
            self.emit(flow.LabelDef(first))
            self.weigh(self.edge_weight(*found.table[0]), first)
            self.emit(flow.NotEqual(absent, self.operand(found.value), At(found.first)))
            own = later.pop(id(found.table[0][1]), None)
            if own:
                self.emit(flow.LabelDef(own[0]))
            self.take(found.table[0][1])
        for lb, (source, e) in later.values():
            self.emit(flow.LabelDef(lb))
            self.weigh(self.edge_weight(source, e), lb)
            self.take(e)
        self.next = saved
        return True

    def terminator(self, b: Block) -> None:
        t = b.terminator
        if isinstance(t, Branch) and self.dispatch(b):
            return
        match t:
            case Jump(edge=e):
                self.take(e)
            case Branch(cmp=cmp, left=left, right=right, then=then, otherwise=other):
                x, y = self.operand(left), self.operand(right)
                then_copies = bool(self.edge_copies(then))
                other_copies = bool(self.edge_copies(other))
                # A fall-through stays one; a jump that is emitted anyway
                # goes past a branch it would only repeat.
                to_then = (
                    then.target if then.target is self.next else self.destination(then)
                )
                to_other = self.destination(other)
                if not then_copies and not other_copies and to_then is self.next:
                    to_other = self.to(other, self.edge_weight(b, other))
                    if then.target is not self.next:
                        self.redirect(then, to_then, self.edge_weight(b, then))
                    self.emit(_JUMPS[cmp.negate()](self.block_labels[to_other], x, y))
                elif not then_copies:
                    if then.target is not self.next:
                        to_then = self.to(then, self.edge_weight(b, then))
                    self.emit(_JUMPS[cmp](self.block_labels[to_then], x, y))
                    self.weigh(self.edge_weight(b, other))
                    self.take(other)
                elif not other_copies:
                    to_other = self.to(other, self.edge_weight(b, other))
                    self.emit(_JUMPS[cmp.negate()](self.block_labels[to_other], x, y))
                    self.weigh(self.edge_weight(b, then))
                    self.take(then)
                else:
                    side = self.label()
                    self.emit(_JUMPS[cmp](side, x, y))
                    self.weigh(self.edge_weight(b, other))
                    self.parallel_copy(self.edge_copies(other))
                    self.emit(flow.Always(self.block_labels[other.target]))
                    self.emit(flow.LabelDef(side))
                    self.weigh(self.edge_weight(b, then), side)
                    self.take(then)
            case Return(values=values):
                scalars = [v for v in values if not isinstance(v, Array)]
                for k, v in enumerate(scalars):
                    self.emit(Set(Var(f"_r{k}"), self.operand(v)))
                if self.f.name in self.stacked:
                    self.emit(_OPS["sub"](Var("_sp"), Var("_sp"), 1))
                    self.emit(PopReturn(*self.stack_place()))
                else:
                    self.emit(Set(COUNTER, self.ret(self.f)))
            case End():
                self.emit(flow.End())
            case Unreachable():
                pass
            case _:
                raise AssertionError(t)

    # Instructions (G3). Returns True after a tail call.

    def instr(self, i: Instr) -> bool:
        match i:
            case Copy(dest=d, src=s):
                if self.named(d) and not isinstance(s, Undef):
                    src = self.operand(s)
                    if src != self.var(d):
                        self.emit(Set(self.var(d), src))
            case Op(dest=d, kind=kind, args=args):
                if self.named(d):
                    self.op(d, kind, args)
            case Check():
                self.check(i)
            case TextRead(dest=d, codes=codes, index=x):
                if self.named(d) and id(i) not in self.fused:
                    self.text_read(self.var(d), codes, x)
            case Slot() | Address() | Key():
                pass
            case Bank(dest=d, part=x, layout=layout):
                if self.named(d):
                    self.bank(self.var(d), self.operand(x), layout)
            case TableName(dest=d, index=x, layout=layout):
                if self.named(d):
                    self.table_name(self.var(d), self.operand(x), layout)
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
            case OpKind.OR:
                # Booleans are 1 or 0 (IR.md I2): `or` of the bits.
                self.emit(_OPS["or"](dest, a[0], a[1]))
            case _ if len(a) == 1:
                self.emit(_OPS[kind.value](dest, a[0]))
            case _:
                self.emit(_OPS[kind.value](dest, a[0], a[1]))

    def text_read(self, dest: Var, codes: tuple[int, ...], index: Operand) -> None:
        """Read a constant string (STORAGE.md §5.8)."""
        if isinstance(index, Const):
            k = int(index.value)
            self.emit(Set(dest, codes[k] if 0 <= k < len(codes) else None))
            return
        self.emit(TextLookup(dest, self.texts.get(codes, codes), self.operand(index)))

    def check_read(self, instrs: list[Instr], n: int) -> bool:
        """Emit the bounds check ``instrs[n]`` and the read of a constant
        string it guards, right after it, as the read and one jump: past
        either end of the string the read gives ``null``, and every
        character is a number. ``read`` truncates its index as the check's
        two jumps allow for (-1 < i < size). Only where the check needs both
        jumps. Returns whether it was emitted."""
        check, i = instrs[n], instrs[n + 1] if n + 1 < len(instrs) else None
        assert isinstance(check, Check)
        x = check.index
        if (
            not isinstance(i, TextRead)
            or i.index is not x
            or not isinstance(x, Value)
            or len(i.codes) != check.size
            or not self.named(i.dest)
            or not (check.low and check.high)
            or (x.range is not None and (x.range.lo > -1 or x.range.hi < check.size))
        ):
            return False
        dest = self.var(i.dest)
        self.text_read(dest, i.codes, x)
        self.stop_used = True
        self.emit(flow.StrictEqual(self.stop, dest, None))
        self.fused.add(id(i))
        return True

    def check(self, check: Check) -> None:
        index, size = check.index, check.size
        lo_ok = hi_ok = False
        if isinstance(index, Const):
            v = float(index.value)
            lo_ok, hi_ok = v > -1, v < size
        elif isinstance(index, Value) and index.range is not None:
            lo_ok, hi_ok = index.range.lo > -1, index.range.hi < size
        x = self.operand(index)
        if check.low and not lo_ok:
            self.to_stop(Cmp.LESS_THAN_EQ, x, -1)
        if check.high and not hi_ok:
            self.to_stop(Cmp.GREATER_THAN_EQ, x, size)

    # Element access (§3.2).

    def place(self, e: Value) -> tuple[MlogOperand, MValue | None]:
        """Where element reference ``e`` points: a variable (and ``None``), or
        a ``read``/``write`` target and its address."""
        match self.elems[e]:
            case Slot(array=a, index=k):
                assert isinstance(a.layout, Scalar)
                return Var(element_name(a.layout, k)), None
            case Address(block=str() as blk, offset=o):
                return Building(blk), self.operand(o)
            case Address(block=Value() as held, offset=o):
                return cast(MlogOperand, self.operand(held)), self.operand(o)
            case Key(name=Const(value=str() as name)) if not name.startswith("_"):
                # The variable the key names (STORAGE.md §5.3). Not a table
                # element's (§5.7): the line rewrites take a name with ``_``
                # as reached only by name, and a table call reaches it too.
                return ContentName(name), None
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

    # Runs of equal stores as loops (DECISIONS.md V8, "Later").

    def fill_place(self, e: Value) -> tuple[FillStorage, int, int] | None:
        """For an element at a constant place in memory or keyed storage:
        what identifies its storage, its position there, and the step
        between consecutive elements."""
        match self.elems.get(e):
            case Address(block=str() as blk, offset=Const(value=o)) if isinstance(
                o, (int, float)
            ) and not isinstance(o, bool):
                return ("mem", blk), math.trunc(o), 1
            case Key(name=Const(value=str() as name), array=a) if a is not None and (
                isinstance(a.layout, Keyed)
            ):
                c = a.layout.category
                assert self.program.storage is not None
                index = self._content_index.get(c)
                if index is None:
                    table = self.program.storage.content[c]
                    index = {x: k for k, x in enumerate(table)}
                    self._content_index[c] = index
                if name not in index:
                    return None
                return ("key", c), index[name], a.layout.stride
            case Key(name=Const(value=str() as name), array=a) if a is not None and (
                isinstance(a.layout, Table)
            ):
                index = self._content_index.get(name_key := f"table{a.layout.id}")
                if index is None:
                    assert self.program.storage is not None
                    content = self.program.storage.content
                    index = {
                        str(table_element(a.layout, k, content)): k
                        for k in range(a.layout.size)
                    }
                    self._content_index[name_key] = index
                if name not in index:
                    return None
                return ("table", a.layout), index[name], 1
        return None

    def fill(self, instrs: list[Instr], start: int) -> int | None:
        """Emit the run of stores of one value into consecutive elements that
        starts at ``instrs[start]`` as a loop, if that is shorter. Returns
        where the run ends, or ``None`` to emit the store as it is."""
        first = instrs[start]
        assert isinstance(first, Store)
        head = self.fill_place(first.elem)
        if head is None:
            return None
        where, position, step = head
        value = self.operand(first.value)
        last, n, count = position, start + 1, 1
        end = n
        while n < len(instrs):
            i = instrs[n]
            if isinstance(i, (Slot, Address, Key)):
                n += 1  # emit nothing
                continue
            if not isinstance(i, Store):
                break
            v = self.operand(i.value)
            place = self.fill_place(i.elem)
            if (
                place is None
                or type(v) is not type(value)
                or v != value
                or place[0] != where
                or place[1] != last + step
                or place[2] != step
            ):
                break
            last, count, n = place[1], count + 1, n + 1
            end = n
        loop_lines = {"mem": 4, "key": 6, "table": 10}[where[0]]
        if count <= loop_lines:
            return None
        self.fills += 1
        t = self.temp()
        self.emit(Set(t, position))
        top = self.label("fill")
        self.emit(flow.LabelDef(top))
        if where[0] == "mem":
            self.emit(memory.Write(value, Building(where[1]), t))
        elif where[0] == "table":
            k = self.temp()
            self.table_name(k, t, where[1])
            self.emit(memory.Write(value, THIS, k))
        else:
            k = self.temp()
            self.emit(lookup.Lookup(LookupCategory(where[1]), k, t))
            self.emit(Sensor(k, k, NAME))
            self.emit(memory.Write(value, THIS, k))
        self.emit(_OPS["add"](t, t, step))
        self.emit(flow.LessThanEq(top, t, last))
        after = self.label("filled")
        self.emit(flow.LabelDef(after))
        weight = self.frequency.get(self.f, {}).get(
            self.current, 10.0 ** self.depth[self.current]
        )
        self.weights[top] = weight * count
        self.weights[after] = weight
        depth = self.depth[self.current]
        self.depth_of[top], self.depth_of[after] = depth + 1, depth
        return end

    # Whole-array copies (§3.3).

    def elements(self, a: Array, indices: list[Operand]) -> list[Place]:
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

    def bank(self, dest: Var, part: MValue, layout: Spanned) -> None:
        """``dest`` = the block holding part ``part`` of a spanned array: its
        entry in the array's table (``Spanned``)."""
        address = part
        if layout.table_base:
            address = self.temp()
            self.emit(_OPS["add"](address, part, layout.table_base))
        self.emit(_read(dest, Building(layout.table), address))

    def table_name(self, dest: Var, index: MValue, layout: Table) -> None:
        """``dest`` = the name of element ``index`` of a table array: from
        ``lookup`` and ``sensor`` for a hybrid's keyed elements, else from a
        call into the array's ``@counter`` table (STORAGE.md §5.7)."""
        done = None
        if layout.prefix >= layout.size:
            # Every element keyed: the bounds check leaves no table side.
            assert layout.keyed is not None
            self.emit(lookup.Lookup(LookupCategory(layout.keyed), dest, index))
            self.emit(Sensor(dest, dest, NAME))
            return
        if layout.prefix:
            assert layout.keyed is not None
            done, tab = self.label("tdone"), self.label("tab")
            self.emit(flow.GreaterThanEq(tab, index, layout.prefix))
            self.emit(lookup.Lookup(LookupCategory(layout.keyed), dest, index))
            self.emit(Sensor(dest, dest, NAME))
            self.emit(flow.Always(done))
            self.emit(flow.LabelDef(tab))
        start = self.tables.setdefault(layout, self.label("table"))
        back = self.label("tret")
        self.emit(Set(TABLE_INDEX, index))
        # and with -2 truncates the index and finds its pair's entry.
        self.emit(_OPS["and"](TABLE_ENTRY, index, -2))
        self.emit(SetLabel(TABLE_RETURN, back))
        self.emit(TableJump(TABLE_ENTRY, start, -layout.prefix))
        self.emit(flow.LabelDef(back))
        self.emit(Set(dest, TABLE_NAME))
        if done is not None:
            self.emit(flow.LabelDef(done))

    def tables_code(self) -> None:
        """Each table used: an entry of two lines per two elements, which
        selects the name of one, then returns."""
        for layout, start in self.tables.items():
            self.emit(flow.LabelDef(start))
            for k in range(layout.prefix, layout.size, 2):
                first = String(f"_a{layout.id}_{k}")
                if k + 1 < layout.size:
                    second = String(f"_a{layout.id}_{k + 1}")
                    self.emit(
                        Select(
                            TABLE_NAME, Cmp.LESS_THAN, TABLE_INDEX, k + 1, first, second
                        )
                    )
                else:
                    self.emit(Set(TABLE_NAME, first))
                self.emit(Set(COUNTER, TABLE_RETURN))

    def static_place(self, layout: Layout | None, k: int) -> Place:
        match layout:
            case Scalar():
                return (Var(element_name(layout, k)),)
            case Memory(block=blk, base=base):
                return (Building(blk), base + k)
            case Spanned(blocks=blocks, capacity=c):
                return (Building(blocks[k // c]), k % c)
            case Keyed(category=c, stride=stride, phase=phase):
                assert self.program.storage is not None
                name = self.program.storage.content[c][stride * k + phase]
                return (THIS, String(name))
            case Table():
                assert self.program.storage is not None
                name = table_element(layout, k, self.program.storage.content)
                assert name is not None
                return (THIS, String(name))
        raise CodegenError(f"copy of an array without storage: {layout!r}")

    def dynamic_place(self, layout: Layout | None, lin: Var, k: int) -> Place:
        t = self.temp()
        match layout:
            case Spanned(capacity=c):
                self.emit(_OPS["add"](t, lin, k))
                held = self.temp()
                self.emit(_OPS["shr"](held, t, c.bit_length() - 1))
                self.bank(held, held, layout)
                self.emit(_OPS["and"](t, t, c - 1))
                return (held, t)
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
            case Table():
                self.emit(_OPS["add"](t, lin, k))
                self.table_name(t, t, layout)
                return (THIS, t)
        raise CodegenError(f"run-time index into {layout!r}")

    def read(self, place: Place, into: Var | None = None) -> MlogOperand:
        if len(place) == 1:
            return place[0]
        dest = into or self.temp()
        self.emit(memory.Read(dest, place[0], place[1]))
        return dest

    def write(self, place: Place, value: MValue) -> None:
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
        reserved, self.ret_reserved = self.ret_reserved, False
        sp = Var("_sp")
        mine = self.f.name in self.stacked
        theirs = callee.name in self.stacked
        if c.tail:
            if mine and not theirs:
                # Hand the address on top of the stack to the callee.
                self.emit(_OPS["sub"](sp, sp, 1))
                target, address = self.stack_place()
                self.emit(_read(self.ret(callee), target, address))
            elif theirs and not mine:
                self.push_return(self.ret(self.f))
            elif not theirs:
                self.emit(Set(self.ret(callee), self.ret(self.f)))
            self.emit(flow.Always(entry))
            return True
        back = self.label("ret")
        if theirs:
            if not reserved:
                self.check_room(1)
            target, address = self.stack_place()
            self.emit(PushLabel(back, target, address))
            self.emit(_OPS["add"](sp, sp, 1))
        else:
            self.emit(SetLabel(self.ret(callee), back))
        self.emit(flow.Always(entry))
        self.emit(flow.LabelDef(back))
        scalars = [d for d in c.dests if not isinstance(d, Array)]
        for k, d in enumerate(scalars):
            if self.named(d):
                self.emit(Set(self.var(d), Var(f"_r{k}")))
        return False

    def check_room(self, slots: int) -> None:
        stack = self.program.stack
        assert stack is not None
        self.to_stop(Cmp.GREATER_THAN, Var("_sp"), stack.capacity - slots)

    def push_return(self, address: Var) -> None:
        """Push a return address held in a variable (a tail call from a
        function that keeps it in a register)."""
        sp = Var("_sp")
        self.check_room(1)
        target, place = self.stack_place()
        self.emit(_write(address, target, place))
        self.emit(_OPS["add"](sp, sp, 1))

    def function_label(self, f: Function) -> Label:
        return function_label(self.program, f.name)

    # The stack (§5).

    def stack_items(self, s: Save | Restore) -> list[Place]:
        """What a ``save`` pushes, in order: its values, each element of its
        arrays, then the return address. Each is a place as ``elements``
        gives it: a variable, or a target and an address."""
        items: list[Place] = [(self.var(v),) for v in s.values]
        for a in s.arrays:
            items += [self.static_place(a.layout, k) for k in range(a.size)]
        if s.ret and self.f.name not in self.stacked:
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
        # With returns on the stack, the call pushes the return address
        # this save counted (``slots``).
        self.ret_reserved = s.ret and self.f.name in self.stacked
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

    def operation(self, op: Operation, dests: list[Value], args: list[Operand]) -> None:
        """MINDUSTRY.md §5: the table builds the instructions. A unit method
        acts on the bound unit: the checker made sure it is its receiver (W5)."""
        operands: list[object] = []
        for a in args:
            if isinstance(a, Const) and isinstance(a.type, EnumType):
                operands.append(str(a.value))
            else:
                operands.append(self.operand(a))
        names = [self.var(d) if self.named(d) else self.temp() for d in dests]
        names += [self.temp() for _ in repeat(None, 1 + op.temps - len(names))]
        result = names[0]
        if op.starts and result in operands:
            # The result is set before the operands are read: give it a
            # temporary, so that it can't overwrite one of them.
            names[0] = self.temp()
        for instruction in op.build(names, operands):
            self.emit(instruction)
        if names[0] != result:
            self.emit(Set(result, names[0]))
        if op.name == "ubind":
            self.bound = names[0] if self.named(dests[0]) else None
        elif op.method == "unbind" or self.bound in names:
            self.bound = None

    def wait_for(self, processor: Operand, stops: bool) -> None:
        """Wait until a helper processor sets its ``mistcall`` back to 0
        (CALLS.md C7): a loop of a ``read`` and a ``jump``, while it is
        above 0. With ``stops``, the function may stop the helper, which then
        sets it to -1: this program stops too. The loop's weight is one
        pass, as if the helper were done: how long it takes isn't known."""
        t = self.temp()
        top, after = self.label("wait"), self.label("waited")
        self.emit(flow.LabelDef(top))
        target = self.operand(processor)
        assert isinstance(target, Var), target  # a link (W1)
        self.emit(_read(t, target, String(CALL)))
        self.emit(flow.GreaterThan(top, t, 0))
        if stops:
            self.to_stop(Cmp.LESS_THAN, t, 0)
        self.emit(flow.LabelDef(after))
        weight = self.frequency.get(self.f, {}).get(
            self.current, 10.0 ** self.depth[self.current]
        )
        self.weights[top] = self.weights[after] = weight
        depth = self.depth[self.current]
        self.depth_of[top], self.depth_of[after] = depth + 1, depth

    def mindustry(self, i: Mindustry) -> None:
        match i:
            case Mindustry(name="print", args=[x]):
                self.emit(text.Print(self.operand(x)))
            case Mindustry(dests=[d], name="builtin", args=[Symbol(name=name)]):
                if self.named(d):
                    self.emit(Set(self.var(d), At(name)))
            case Mindustry(dests=[d], name="rand", args=[x]):
                if self.named(d):
                    self.emit(op.Rand(self.var(d), self.operand(x)))
            case Mindustry(dests=[d], name="lookup", args=[Const(value=c), x]):
                if self.named(d):
                    self.emit(
                        lookup.Lookup(
                            LookupCategory(str(c)), self.var(d), self.operand(x)
                        )
                    )
            case Mindustry(dests=[d], name=name, args=[x]) if name == TEAM_OF:
                if self.named(d):
                    # A `lookup` of null is one of 0, @derelict.
                    number, t = self.operand(x), self.temp()
                    self.emit(lookup.Lookup(LookupCategory.TEAM, t, number))
                    self.emit(StrictEqual(self.var(d), number, None, None, t))
            case Mindustry(dests=[d], name="sensor", args=[c, Symbol(name=prop)]):
                if self.named(d):
                    self.emit(Sensor(self.var(d), self.operand(c), At(prop)))
            case Mindustry(name="link"):
                pass  # its uses name the block (MINDUSTRY.md W1)
            case Mindustry(name=name, args=[processor, Const(value=stops)]) if (
                name == WAIT
            ):
                self.wait_for(processor, bool(stops))
            case Mindustry(dests=[d], name=name, args=[Const(value=var)]) if (
                name == EXPORT_READ
            ):
                # The exported variable itself, under its own name (W6).
                if self.named(d):
                    self.emit(Set(self.var(d), Var(str(var))))
            case Mindustry(name=name, args=[Const(value=var), x]) if (
                name == EXPORT_WRITE
            ):
                self.emit(Set(Var(str(var)), self.operand(x)))
            case Mindustry(dests=dests, name=name, args=args) if name in OPERATIONS:
                self.operation(OPERATIONS[name], dests, args)
            case _:
                raise CodegenError(f"no code for {i.name}")


TEXT_REPEAT = 64
"""The longest string written where it is read: a longer one, or one read
in several places, is held in a variable, as tail duplication may copy the
line and the game limits the code's length (``CODE_MAX``)."""


def _text_reads(program: Program) -> list[TextRead]:
    return [
        i
        for f in [program.main, *program.functions.values()]
        for b in f.blocks
        for i in b.instrs
        if isinstance(i, TextRead)
    ]


def _held_texts(program: Program) -> dict[tuple[int, ...], Var]:
    """The variable of each constant string that is held in one."""
    reads = Counter(
        i.codes for i in _text_reads(program) if not isinstance(i.index, Const)
    )
    held = [c for c, n in reads.items() if n > 1 or len(c) > TEXT_REPEAT]
    return {codes: Var(f"_s{k}") for k, codes in enumerate(held)}


def _read(dest: Var, target: MlogOperand, address: MValue) -> memory.Read:
    return memory.Read(dest, cast(MemoryTarget, target), cast(MemoryAddress, address))


def _write(value: MValue, target: MlogOperand, address: MValue) -> memory.Write:
    return memory.Write(value, cast(MemoryTarget, target), cast(MemoryAddress, address))


def _number(value: Number) -> Number:
    v = float(value)
    if not math.isfinite(v) or abs(v) >= LONG:
        raise CodegenError(
            f"the constant {value!r} can't be written as an MLOG number literal "
            "(CODEGEN.md §2.1)"
        )
    if v.is_integer() and abs(v) <= 2**53:
        return int(v)
    return v


def _dispatches(
    program: Program, f: Function, preds: dict[Block, list[Block]], order: list[Block]
) -> dict[Block, Dispatch]:
    """The dispatches of ``f``, on build 160, by the block each starts in."""
    storage = program.storage
    if storage is None or not storage.keeps_object:
        return {}
    integral = integral_values(f)
    return Dispatches(preds, integral, program.enums, storage.content).all(order)


def _dispatches_any(program: Program) -> bool:
    return any(
        _dispatches(program, f, predecessors(f), Dominators(f).rpo)
        for f in [program.main, *program.functions.values()]
    )


def _needs_build_160(program: Program) -> bool:
    """Whether the program relies on memory that keeps objects or ``null``
    (CODEGEN.md G9): a spanned array, an array or a stack value that memory
    holding numbers only would have refused; or a ``@counter`` table, whose
    entries use ``select`` (STORAGE.md §5.7), as a sensed ``Team`` does
    (MINDUSTRY.md W3)."""
    storage = program.storage
    if storage is None:
        return False
    stack = program.stack
    tables = any(
        isinstance(i, TableName) and i.layout.prefix < i.layout.size
        for f in [program.main, *program.functions.values()]
        for b in f.blocks
        for i in b.instrs
    )
    teams = any(
        isinstance(i, Mindustry) and i.name == TEAM_OF
        for f in [program.main, *program.functions.values()]
        for b in f.blocks
        for i in b.instrs
    )
    return (
        bool(storage.spans)
        or storage.objects
        or (stack is not None and stack.objects)
        or tables
        or teams
        or bool(_text_reads(program))
        or _dispatches_any(program)
    )


def _constant_inits(program: Program) -> list[tuple[Store, str]]:
    """The initialization of keyed arrays nothing else writes: stores of
    constants to constant keys in the entry block of the program. Processor
    variables keep their values from run to run, so these run once, in the
    first-run block with the declarations. Memory blocks are left out: they
    outlive the program and other processors can write them."""
    keys: dict[Value, Key] = {}
    addresses: dict[Value, Address] = {}
    stores: list[tuple[Function, Block, Store]] = []
    others: set[Keyed] = set()
    functions = [program.main, *program.functions.values()]
    for f in functions:
        for b in f.blocks:
            for i in b.instrs:
                match i:
                    case Key():
                        keys[i.dest] = i
                    case Address():
                        addresses[i.dest] = i
                    case Store():
                        stores.append((f, b, i))
                    case CopyArray(dest=d) if isinstance(d.layout, Keyed):
                        others.add(d.layout)
                    case Save() | Restore():
                        others.update(
                            a.layout for a in i.arrays if isinstance(a.layout, Keyed)
                        )
    main = program.main
    entry = main.blocks[0]
    if predecessors(main).get(entry, []):
        return []
    found: list[tuple[Store, str, Keyed]] = []
    for f, b, i in stores:
        k = keys.get(i.elem)
        if k is None or k.array is None or not isinstance(k.array.layout, Keyed):
            continue
        layout = k.array.layout
        if (
            f is main
            and b is entry
            and isinstance(k.name, Const)
            and isinstance(k.name.value, str)
            and isinstance(i.value, Const)
        ):
            found.append((i, k.name.value, layout))
        else:
            others.add(layout)
    names = [n for _, n, _ in found]
    twice = {n for n in names if names.count(n) > 1}
    return [(i, n) for i, n, layout in found if layout not in others and n not in twice]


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
    out += [
        f"array {name} packed: {n} bools in {w} numbers (slower to access)"
        for name, n, w in storage.packed
    ]
    out += [f"array {name} in a string: {n} constants" for name, n in storage.texts]
    out += [
        f"array spanning memory blocks {', '.join(s.blocks)}, its table in {s.table}"
        for s in storage.spans
    ]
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
    flushes = {n: "Building.draw_flush" in ops(f) for n, f in functions}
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
                n == "Building.draw_flush" or flushes.get(n, False) for n in names
            )
            if drawn and not flushed:
                out.append(
                    f"{where}: a loop draws without a draw_flush; the draw buffer "
                    f"holds {DRAW_BUFFER} commands"
                )
                break
        for b in f.blocks:
            printed = 0
            for i in b.instrs:
                if isinstance(i, Call) or (
                    isinstance(i, Mindustry) and i.name == "Building.print_flush"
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


def _format_safe(program: Program) -> bool:
    """Whether prints may be merged through ``format`` (G10): on build 160,
    when no printed text can hold a placeholder, ``{`` followed by a digit
    and ``}``: no constant printed contains ``{``, and no string value is
    printed (other values print as numbers or names)."""
    storage = program.storage
    if storage is None or not storage.keeps_object:
        return False
    for f in [program.main, *program.functions.values()]:
        for b in f.blocks:
            for i in b.instrs:
                if isinstance(i, Mindustry) and i.name == "print":
                    (x,) = i.args
                    if isinstance(x, Const):
                        if isinstance(x.value, str) and "{" in x.value:
                            return False
                    elif getattr(x, "type", None) == STR:
                        return False
    return True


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


def _referenced_labels(out: list[Instruction | flow.LabelDef]) -> set[Label]:
    """The labels some line jumps to or takes the number of."""
    found: set[Label] = set()
    for i in out:
        if isinstance(i, flow.Jump) and isinstance(i.address, Label):
            found.add(i.address)
        elif isinstance(i, (SetLabel, TableJump, PushLabel)):
            found.add(i.label)
        elif isinstance(i, TableRead):
            found.update(i.labels)
    return found


_OPENING_KINDS = frozenset(("set", "op", "draw", "jump"))
"""The instructions that may open every run and still count as declaring
the names they name, before any access (CODEGEN.md G16)."""


def _words(i: Instruction) -> list[str]:
    """The tokens of ``i``'s line. Its own function for mypyc, which recurses
    without end on the call where ``i`` is narrowed to several classes."""
    return world.tokens(i.to_mlog())


def _declare_in_place(
    out: list[Instruction | flow.LabelDef],
    declarations: list[Instruction],
    first_run: tuple[flow.Jump, Set] | None,
    unreached: bool,
) -> dict[int, tuple[str, ...]]:
    """Leave out the ``draw triangle`` declarations of names other lines
    already name, and put the rest in operands lines leave unused
    (CODEGEN.md G16). Returns the names each such line takes, by ``id``;
    ``Declaring`` writes them once the lines are numbered.

    With the declarations after the program (``unreached``), any line
    declares, as the triangles there do without running (STORAGE.md §8.3).
    Otherwise only the lines every run starts with, after the first-run
    block, before any line a jump reaches or that reads or writes by name:
    they run before any access, as the first-run triangles do (G7). When no
    triangle is left and the first-run block holds nothing else, it goes,
    with its ``_decl`` guard (MINDUSTRY.md §6)."""
    from mist.codegen.post import Raw

    triangles = {id(i) for i in declarations}
    names = [
        n.name
        for i in declarations
        if isinstance(i, draw.Triangle)
        for n in i.operands()
        if isinstance(n, ContentName)
    ]
    referenced = _referenced_labels(out)
    lines: list[Instruction] = []
    block: list[Instruction | flow.LabelDef] = []
    if unreached:
        lines = [
            i
            for i in out
            if not isinstance(i, flow.LabelDef) and id(i) not in triangles
        ]
    elif first_run is not None and any(i is first_run[0] for i in out):
        guard, _ = first_run
        assert isinstance(guard.address, Label)
        start = next(k for k, i in enumerate(out) if i is guard)
        past = next(
            k
            for k, i in enumerate(out)
            if isinstance(i, flow.LabelDef) and i.label == guard.address
        )
        block = out[start:past]
        if not any(isinstance(i, memory.Write) and i.target == THIS for i in block):
            # The first run writes keyed names by key before these lines
            # run: those names stay declared in the block.
            for i in out[past + 1 :]:
                if isinstance(i, flow.LabelDef):
                    if i.label in referenced:
                        break
                    continue
                # A line the MLOG rewrites made (``Raw``) counts by its
                # instruction, as the line it replaced would.
                kind = i.tokens[0] if isinstance(i, Raw) else None
                if kind is None and not isinstance(i, (Set, op.Op, Draw, flow.Jump)):
                    break
                if kind is not None and kind not in _OPENING_KINDS:
                    break
                words = _words(i)
                lines.append(i)
                if isinstance(i, flow.Jump) or kind == "jump" or "@counter" in words:
                    break
    named = {
        t
        for i in lines
        # Return addresses and tables name lines, not variables.
        if not isinstance(i, (SetLabel, PushLabel, TableJump, TableRead))
        for t in world.operands(world.tokens(i.to_mlog()))
    }
    left = [n for n in names if n not in named]
    if len(left) == len(names) and not any(unused_operands(i) for i in lines):
        return {}
    hosts: dict[int, tuple[str, ...]] = {}
    for i in lines:
        free = unused_operands(i)
        if free and left:
            hosts[id(i)] = tuple(left[:free])
            left = left[free:]
    kept: list[Instruction] = [
        draw.Triangle(
            *[ContentName(n) for n in left[k : k + 6]],
            *[0] * (6 - len(left[k : k + 6])),
        )
        for k in range(0, len(left), 6)
    ]
    at = next(k for k, i in enumerate(out) if id(i) in triangles)
    out[:] = [i for i in out if id(i) not in triangles]
    out[at:at] = kept
    if not kept and first_run is not None and not unreached:
        guard, done = first_run
        rest = [
            i
            for i in block
            if not isinstance(i, flow.LabelDef)
            and i is not guard
            and i is not done
            and id(i) not in triangles
        ]
        if not rest:
            out[:] = [i for i in out if i is not guard and i is not done]
    return hosts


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
        if isinstance(i, PushLabel):
            return [serialize(i.target), serialize(i.address)]
        if isinstance(i, (TableJump, TableRead)):
            return [serialize(i.index)]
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
    last = len(out) - 1
    if any(isinstance(i, TableRead) and last in (i.lines or ()) for i in out):
        return False
    if any(
        (isinstance(i, flow.Jump) and i.address == 0)
        or (isinstance(i, (SetLabel, PushLabel)) and i.line == 0)
        or (isinstance(i, TableRead) and 0 in (i.lines or ()))
        for i in out
    ):
        return False
    last = len(out) - 1
    for i in out:
        if isinstance(i, flow.Jump) and i.address == last:
            i.address = 0
        elif isinstance(i, (SetLabel, PushLabel)) and i.line == last:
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
        elif isinstance(i, (SetLabel, TableJump, PushLabel)):
            i.line = lines[i.label]
        elif isinstance(i, TableRead):
            i.lines = [lines[x] for x in i.labels]
    return out


def _may_select(program: Program) -> bool:
    """Whether the program may rely on build 160 (STORAGE.md §8.4)."""
    return program.storage is not None and program.storage.keeps_object


def generate(
    program: Program,
    declare_unreached: bool = True,
    check_limit: bool = True,
    duplicate: bool = True,
) -> Output:
    """MLOG for ``program`` after storage selection and call planning.

    A program past the limit is generated again with runs of equal stores,
    such as an array's initialization, as loops: they run slower, so this
    is only done when the program wouldn't fit otherwise, and the report
    says so (DECISIONS.md V8, "Later")."""
    # Without ``duplicate``, tail duplication is left out: a quick draft.
    if program.storage is None:
        raise ValueError("code generation runs after storage selection and planning")
    # Loop tests at the bottom usually run fewer instructions, but not
    # always (a test split over several branches, an exit placed in the
    # middle): both layouts are generated, and the one estimated to run
    # fewer instructions is kept among those that fit (DOCS §8.1). Stores
    # become loops only when neither fits.
    from mist.parallel import parallel_map

    def fits(c: Output) -> bool:
        return c.lines <= LIMIT and len(c.text) <= CODE_MAX

    for fills in (False, True):
        # Each layout on a thread of its own (mist.parallel); on a tie, the
        # test at the top: tail duplication has then already saved what the
        # copy at the bottom would.
        candidates = parallel_map(
            partial(
                _generate,
                program,
                declare_unreached,
                fills,
                post_duplicate=duplicate,
            ),
            (False, True),
        )
        if any(c.selectable for c in candidates):
            # A ``select`` needs build 160, and the guard costs a step a run
            # (G9, G17): both programs are made, and the estimate chooses.
            candidates += parallel_map(
                partial(
                    _generate,
                    program,
                    declare_unreached,
                    fills,
                    post_duplicate=duplicate,
                    select=True,
                ),
                (False, True),
            )
        fitting = [c for c in candidates if fits(c)]
        if not fitting and any(c.lines <= LIMIT for c in candidates):
            # Too many characters: copied lines may repeat long strings.
            candidates = [
                _generate(program, declare_unreached, fills, post_duplicate=False)
            ]
            fitting = [c for c in candidates if fits(c)]
        output = min(
            fitting or candidates,
            key=lambda c: (c.estimate, c.lines),
        )
        if fitting:
            break
    if check_limit and output.lines > LIMIT:
        raise CodegenError(
            f"the program needs {output.lines} instructions, more than the "
            f"{LIMIT} a processor holds\n{output.report()}"
        )
    if check_limit and len(output.text) > CODE_MAX:
        raise CodegenError(
            f"the program needs {len(output.text)} characters of code, more than "
            f"the {CODE_MAX} a processor takes\n{output.report()}"
        )
    return output


def _generate(
    program: Program,
    declare_unreached: bool,
    loop_fills: bool,
    rotate: bool = True,
    post_duplicate: bool = True,
    select: bool = False,
) -> Output:
    names = name_values(program)
    em = _Emitter(program, names)
    runs, blocks = program_frequencies(program)
    for name, f in [("", program.main), *program.functions.items()]:
        freq, probs = blocks[name]
        em.frequency[f] = {b: runs[name] * x for b, x in freq.items()}
        em.probability[f] = probs
    em.loop_fills = loop_fills
    em.rotate = rotate
    sizes: dict[str, int] = {}

    counted_spans: list[tuple[str, flow.LabelDef, flow.LabelDef]] = []

    def counted(name: str, start: int) -> None:
        # Markers, not indices: the MLOG optimizer inserts and removes lines.
        n = len(counted_spans)
        begin = flow.LabelDef(Label(f"_lspan{n}"))
        end = flow.LabelDef(Label(f"_lspanend{n}"))
        em.out.insert(start, begin)
        em.out.append(end)
        counted_spans.append((name, begin, end))

    declarations = _declarations(program)
    first_run_lines: tuple[flow.Jump, Set] | None = None
    spans = program.storage.spans if program.storage is not None else ()
    guarded = select or _needs_build_160(program)
    # Past the limit, the stores stay where they are, to become loops.
    inits = [] if loop_fills else _constant_inits(program)
    # A first-run block costs its guard on every run: it pays for constant
    # stores of two or more (G7).
    first_run = (
        bool(declarations and not declare_unreached) or guarded or len(inits) > 1
    )
    if first_run:
        # The first run only: later runs would draw the previous run's
        # values (MINDUSTRY.md §6).
        past = em.label("decl")
        start = len(em.out)
        first_run_lines = (flow.NotEqual(past, DECLARED, 0), Set(DECLARED, 1))
        em.out.append(first_run_lines[0])
        if guarded:
            # Memory that keeps objects, or null: on another build, wait
            # here instead of running wrong (G9).
            guard = em.label("guard")
            em.out.append(flow.LabelDef(guard))
            assert program.storage is not None
            blocks = len(program.storage.content.get("block", ()))
            em.out.append(flow.NotEqual(guard, At("blockCount"), blocks))
            for codes, held in em.texts.items():
                em.out.append(SetText(held, codes))
            for layout in spans:
                for k, blk in enumerate(layout.blocks):
                    em.out.append(
                        memory.Write(
                            Building(blk), Building(layout.table), layout.table_base + k
                        )
                    )
        if not declare_unreached:
            em.out.extend(declarations)
        for store, name in inits:
            em.out.append(memory.Write(em.operand(store.value), THIS, String(name)))
            em.once.add(id(store))
        em.out.append(first_run_lines[1])
        em.out.append(flow.LabelDef(past))
        counted("(declarations)", start)
    start = len(em.out)
    executed: dict[str, float] = {}
    em.function(program.main)
    counted("", start)
    for f in _reachable(program):
        start = len(em.out)
        em.emit(flow.LabelDef(em.function_label(f)))
        em.function(f)
        counted(f.name, start)
    if em.tables:
        # After every function: only a table call reaches them.
        start = len(em.out)
        em.tables_code()
        counted("(tables)", start)
    if em.stop_used:
        em.emit(flow.LabelDef(em.stop))
        em.weights[em.stop] = em.stop_weight
        if program.helper:
            # The processor waiting for this one stops too (CALLS.md C7).
            em.emit(Set(Var(CALL), -1))
            sizes["(stop)"] = 1
        em.emit(flow.Stop())
        sizes["(stop)"] = sizes.get("(stop)", 0) + 1
    if declarations and declare_unreached:
        start = len(em.out)
        # Never run: they weigh nothing, so tail duplication and the flow
        # checks don't count them (CODEGEN.md G7).
        unreached = em.label("decl")
        em.emit(flow.LabelDef(unreached))
        em.weights[unreached] = 0.0
        em.out.extend(declarations)
        counted("(declarations)", start)
    from mist.codegen.post import Content, optimize_mlog, selectable

    _drop_dead_copies(em.out)
    could_select = not guarded and _may_select(program) and selectable(em.out)
    estimate = optimize_mlog(
        em.out,
        LIMIT,
        em.weights,
        duplicate=post_duplicate,
        keep={id(i) for i in declarations},
        use_format=_format_safe(program),
        content=(
            # The table and keyed names storage selection chose (STORAGE.md M5).
            Content(program.storage.content, program.storage.declared)
            if program.storage is not None
            else None
        ),
        words=program.storage.words if program.storage is not None else frozenset(),
        select=guarded,
    )
    could_select = could_select or (
        not guarded and _may_select(program) and selectable(em.out)
    )
    hosts = (
        _declare_in_place(em.out, declarations, first_run_lines, declare_unreached)
        if declarations
        else {}
    )
    for name, begin, finish in counted_spans:
        start = next(k for k, i in enumerate(em.out) if i is begin)
        end = next(k for k, i in enumerate(em.out) if i is finish)
        sizes[name] = sum(
            1 for i in em.out[start:end] if not isinstance(i, flow.LabelDef)
        )
        if not name.startswith("("):
            executed[name] = em.executed_in(start, end)
    if sizes.get("(declarations)") == 0:
        del sizes["(declarations)"]  # all in other lines (G16)
    instructions = _resolve(em.out)
    restarts = _drop_final_end(instructions)
    if restarts:
        sizes[""] -= 1
        executed[""] -= 1
    if hosts:
        instructions = [
            Declaring(i, hosts[id(i)]) if id(i) in hosts else i for i in instructions
        ]
    output = Output(
        instructions,
        sizes,
        dict(program.inlined),
        executed,
        _resources(program)
        + (
            [f"{em.fills} array initialization(s) as loops, to fit the limit"]
            if em.fills
            else []
        ),
        _warnings(program),
        restarts,
        estimate,
        selectable=could_select,
    )
    for i in output.instructions:
        i.to_mlog()  # final validation: every operand serializes
    return output


__all__ = ("LIMIT", "CodegenError", "Output", "generate", "serialize")
