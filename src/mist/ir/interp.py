"""A reference interpreter for the IR, with MLOG's numeric semantics.

It runs the entry function once and records what ``print`` prints. Tests
use it to check that optimization keeps behavior (DOCS §8.2: optimizations
must preserve source-language semantics): a program prints the same before
and after ``optimize``.

Numbers follow OPTIMIZE.md §2: ``null`` reads as 0 in arithmetic, a
non-finite result becomes ``null``, ``equal`` has a tolerance, bitwise
operators truncate to 64-bit integers. An ``elem`` out of range stops the
program, as IR.md §4.2 requires.
"""

from __future__ import annotations

import math
import struct
from collections.abc import Iterator, Mapping, MutableMapping, Sequence
from dataclasses import dataclass, field
from typing import override

from mist.ir.nodes import (
    Address,
    Array,
    Bank,
    Block,
    Branch,
    Call,
    Check,
    Const,
    Copy,
    CopyArray,
    Edge,
    Elem,
    End,
    Function,
    Instr,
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
from mist.ir.printer import format_number
from mist.numbers import EQUAL_TOLERANCE
from mist.semantics.mindustry import (
    EXPORT_READ,
    EXPORT_WRITE,
    OPERATIONS,
    TEAM_OF,
    TEAMS,
    Operation,
)
from mist.semantics.types import BOOL, NUMBER, EnumType, Type


class Stopped(Exception):
    """The program executed a failing bounds check."""


class StepLimit(Exception):
    """The program ran longer than the step budget."""


@dataclass(frozen=True)
class ElemRef:
    storage: dict[tuple[int, ...], object]
    key: tuple[int, ...]


@dataclass(frozen=True)
class Place:
    """After storage selection: a processor variable (``kind`` "var") or a
    number in a memory block (``kind`` "mem")."""

    kind: str
    name: str
    offset: int = 0


@dataclass
class Outcome:
    printed: list[str]
    ending: str
    """``"end"``, ``"stop"`` or ``"timeout"``."""
    log: list[str] = field(default_factory=list)
    """World changes, as MLOG instruction text with values (MINDUSTRY.md
    §5.1)."""
    overflow: bool = field(default=False, compare=False)
    """Whether the stop was a full stack's (CALLS.md C6). Not part of the
    behavior compared: in MLOG it is a ``stop`` like any other."""


class _Named(MutableMapping[Value, object]):
    """Frame values stored by variable name (see ``run``)."""

    def __init__(self, names: dict[Value, str]):
        self.names = names
        self._values: dict[Value | str, object] = {}

    def _key(self, v: Value) -> Value | str:
        return self.names.get(v, v)

    @override
    def __setitem__(self, v: Value, x: object) -> None:
        self._values[self._key(v)] = x

    @override
    def __getitem__(self, v: Value) -> object:
        return self._values[self._key(v)]

    @override
    def __delitem__(self, v: Value) -> None:
        del self._values[self._key(v)]

    @override
    def __iter__(self) -> Iterator[Value]:
        raise TypeError("the values of a named frame can't be listed")

    @override
    def __len__(self) -> int:
        return len(self._values)

    @override
    def get(self, v: Value, default: object = None) -> object:
        return self._values.get(self._key(v), default)


@dataclass
class _Frame:
    values: MutableMapping[Value, object] = field(default_factory=dict)
    arrays: dict[Array, dict[tuple[int, ...], object]] = field(default_factory=dict)


def _num(x: object) -> float:
    """``x`` as MLOG computes with it (``LVar.num``): ``null`` is 0 and any
    other object 1."""
    if x is None:
        return 0.0
    if isinstance(x, str):
        return 1.0
    assert isinstance(x, (int, float)), x
    return float(x)


def _result(x: float) -> float | None:
    return x if math.isfinite(x) else None


def _long(x: object) -> int:
    v = _num(x)
    if v >= 2.0**63:
        return 2**63 - 1
    if v < -(2.0**63):
        return -(2**63)
    return int(v)


def _wrap(n: int) -> int:
    n &= (1 << 64) - 1
    return n - (1 << 64) if n >= 1 << 63 else n


def _is_object(x: object) -> bool:
    return x is None or isinstance(x, str)


def _equal(a: object, b: object) -> bool:
    """``LogicOp.equal``: two objects are compared as objects, anything else
    as numbers."""
    if _is_object(a) and _is_object(b):
        return a == b
    return abs(_num(a) - _num(b)) < EQUAL_TOLERANCE


def evaluate(kind: OpKind, args: list[object]) -> object:
    """One ``op``, as MLOG computes it."""
    try:
        return _evaluate(kind, args)
    except OverflowError, ValueError, ZeroDivisionError:
        return None


def _evaluate(kind: OpKind, a: list[object]) -> object:
    match kind:
        case OpKind.EQUAL:
            return _equal(a[0], a[1])
        case OpKind.NOT_EQUAL:
            return not _equal(a[0], a[1])
        case OpKind.NOT:
            return not a[0]
        case OpKind.AND:
            return _num(a[0]) != 0 and _num(a[1]) != 0
        case OpKind.OR:
            return _num(a[0]) != 0 or _num(a[1]) != 0
        case OpKind.ADD:
            return _result(_num(a[0]) + _num(a[1]))
        case OpKind.SUB:
            return _result(_num(a[0]) - _num(a[1]))
        case OpKind.MUL:
            return _result(_num(a[0]) * _num(a[1]))
        case OpKind.DIV:
            return None if _num(a[1]) == 0 else _result(_num(a[0]) / _num(a[1]))
        case OpKind.IDIV:
            if _num(a[1]) == 0:
                return None
            q = _result(_num(a[0]) / _num(a[1]))
            return None if q is None else float(math.floor(q))
        case OpKind.MOD:
            return (
                None if _num(a[1]) == 0 else _result(math.fmod(_num(a[0]), _num(a[1])))
            )
        case OpKind.POW:
            return _result(math.pow(_num(a[0]), _num(a[1])))
        case OpKind.NEG:
            return -_num(a[0])
        case OpKind.LESS_THAN:
            return _num(a[0]) < _num(a[1])
        case OpKind.LESS_THAN_EQ:
            return _num(a[0]) <= _num(a[1])
        case OpKind.GREATER_THAN:
            return _num(a[0]) > _num(a[1])
        case OpKind.GREATER_THAN_EQ:
            return _num(a[0]) >= _num(a[1])
        case OpKind.BIT_AND:
            return float(_long(a[0]) & _long(a[1]))
        case OpKind.BIT_OR:
            return float(_long(a[0]) | _long(a[1]))
        case OpKind.BIT_XOR:
            return float(_long(a[0]) ^ _long(a[1]))
        case OpKind.BIT_NOT:
            return float(~_long(a[0]))
        case OpKind.SHL:
            return float(_wrap(_long(a[0]) << (_long(a[1]) % 64)))
        case OpKind.SHR:
            return float(_long(a[0]) >> (_long(a[1]) % 64))
    return _math(kind, [_num(x) for x in a])


def _f32(x: float) -> float:
    """Java's ``(float) x``."""
    try:
        (y,) = struct.unpack("f", struct.pack("f", x))
    except OverflowError:
        return math.copysign(math.inf, x)
    assert isinstance(y, float)
    return y


def _angle(x: float, y: float) -> float | None:
    """Arc's ``Angles.angle``: a polynomial close to ``atan2``, in floats
    (``Mathf.atan2``). ``x`` and ``y`` are floats already."""
    pi, half_pi = _f32(math.pi), _f32(math.pi / 2)
    if x == 0:
        n = math.nan if y == 0 else math.copysign(math.inf, x) * y
    else:
        n = _f32(y / x)
    if math.isnan(n):
        n = 1.0 if y == x else -1.0
    elif math.isinf(n):
        x = 0.0
    if x != 0:
        m = abs(n)
        c = (m - 1.0) / (m + 1.0)
        c2 = c * c
        c3 = c * c2
        c5 = c3 * c2
        c7 = c5 * c2
        c9 = c7 * c2
        c11 = c9 * c2
        a = _f32(
            math.copysign(
                math.pi * 0.25
                + (
                    0.99997726 * c
                    - 0.33262347 * c3
                    + 0.19354346 * c5
                    - 0.11643287 * c7
                    + 0.05265332 * c9
                    - 0.0117212 * c11
                ),
                n,
            )
        )
        if x < 0:
            a = _f32(a + pi) if y >= 0 else _f32(a - pi)
    elif y != 0:
        a = half_pi if y > 0 else -half_pi
    else:
        a = 0.0
    degrees = _f32(a * _f32(180 / pi))
    return _f32(degrees + 360) if degrees < 0 else degrees


def _math(kind: OpKind, v: list[float]) -> float | None:
    """MLOG's math ``op``s (LogicOp): angles in degrees; ``angle`` and
    ``len`` compute in Java floats."""
    match kind:
        case OpKind.MIN:
            return min(v[0], v[1])
        case OpKind.MAX:
            return max(v[0], v[1])
        case OpKind.ANGLE:
            return _angle(_f32(v[0]), _f32(v[1]))
        case OpKind.LEN:
            x, y = _f32(v[0]), _f32(v[1])
            return _result(_f32(math.sqrt(_f32(_f32(x * x) + _f32(y * y)))))
        case OpKind.ABS:
            return abs(v[0])
        case OpKind.FLOOR:
            return float(math.floor(v[0]))
        case OpKind.CEIL:
            return float(math.ceil(v[0]))
        case OpKind.SQRT:
            return _result(math.sqrt(v[0])) if v[0] >= 0 else None
        case OpKind.SIN:
            return math.sin(math.radians(v[0]))
        case OpKind.COS:
            return math.cos(math.radians(v[0]))
        case OpKind.TAN:
            return _result(math.tan(math.radians(v[0])))
        case OpKind.ASIN:
            return math.degrees(math.asin(v[0])) if -1 <= v[0] <= 1 else None
        case OpKind.ACOS:
            return math.degrees(math.acos(v[0])) if -1 <= v[0] <= 1 else None
        case OpKind.ATAN:
            return math.degrees(math.atan(v[0]))
        case OpKind.LOG:
            return math.log(v[0]) if v[0] > 0 else None
        case OpKind.LOG10:
            return math.log10(v[0]) if v[0] > 0 else None
    raise AssertionError(kind)


def show(x: object) -> str:
    """How a printed value is recorded: stable across optimization."""
    match x:
        case None:
            return "null"
        case bool():
            return "true" if x else "false"
        case int() | float():
            return format_number(float(x))
        case ElemRef():
            raise AssertionError("printing an element reference")
    return str(x)


def _java_round(x: float) -> int:
    """Java's ``Math.round``: half up, clamped to a ``long``."""
    if math.isnan(x):
        return 0
    if x >= 2.0**63:
        return 2**63 - 1
    if x <= -(2.0**63):
        return -(2**63)
    # Not floor(x + 0.5), whose sum may round up to the next integer.
    whole = math.floor(x)
    return whole + (x - whole >= 0.5)


def _java_double(x: float) -> str:
    """Java's ``Double.toString``: plain decimals from 10^-3 to 10^7,
    computerized scientific notation (``1.0E-4``) outside."""
    if math.isnan(x):
        return "NaN"
    if math.isinf(x):
        return "Infinity" if x > 0 else "-Infinity"
    if x == 0:
        return "-0.0" if math.copysign(1, x) < 0 else "0.0"
    if 1e-3 <= abs(x) < 1e7:
        s = repr(x)
        return s if "." in s else s + ".0"
    from decimal import Decimal

    _, digits, exp = Decimal(repr(abs(x))).as_tuple()
    text = "".join(map(str, digits)).rstrip("0") or "0"
    assert isinstance(exp, int)
    power = exp + len(digits) - 1
    mantissa = text[0] + "." + (text[1:] or "0")
    return ("-" if x < 0 else "") + f"{mantissa}E{power}"


def mlog_text(x: object) -> str:
    """What MLOG's ``print`` appends for ``x`` (``LExecutor.PrintI``): a
    number within 0.00001 of an integer as that integer, other numbers as
    Java prints a ``double``, objects as before."""
    if isinstance(x, bool):
        x = 1.0 if x else 0.0
    if isinstance(x, (int, float)):
        v = float(x)
        r = _java_round(v)
        if abs(v - r) < 0.00001:
            return str(r)
        return _java_double(v)
    return show(x)


class _Interpreter:
    def __init__(
        self,
        program: Program,
        steps: int,
        names: dict[Value, str] | None = None,
        static: bool = False,
    ):
        self.names = names
        assert not static or names is not None, "static frames need names"
        self.shared = _Named(names) if static and names is not None else None
        self.stack: list[list[object]] = []
        self.mlog_print = False
        self.stack_used = 0
        self.program = program
        self.steps = steps
        self.printed: list[str] = []
        # After storage selection, arrays live in processor variables and
        # memory blocks, shared by every function.
        self.physical = program.storage is not None
        self.variables: dict[str, object] = {}
        self.memory: dict[str, dict[int, object]] = {}
        self.exports: dict[str, object] = {}
        """Exported variables, by name: ``null`` until written, as any MLOG
        variable (MINDUSTRY.md W6)."""
        from mist.world import World

        keeps_object = program.storage is not None and program.storage.keeps_object
        self.world = World(keeps_object)

    def tick(self) -> None:
        self.steps -= 1
        if self.steps < 0:
            raise StepLimit

    def run(self) -> Outcome:
        overflow = False
        try:
            self.call(self.program.main, [])
            ending = "end"
        except Stopped as e:
            ending = "stop"
            overflow = bool(e.args) and e.args[0] == "overflow"
        except StepLimit:
            ending = "timeout"
        return Outcome(self.printed, ending, self.world.log, overflow)

    def call(self, f: Function, args: list[object]) -> list[object]:
        frame = _Frame()
        if self.shared is not None:
            frame.values = self.shared
        elif self.names is not None:
            frame.values = _Named(self.names)
        for p, a in zip(f.params, args, strict=True):
            if isinstance(p, Array) and self.physical:
                continue
            if isinstance(p, Array):
                assert isinstance(a, dict)
                frame.arrays[p] = a  # by reference: the caller's storage
            else:
                frame.values[p] = a
        block = f.blocks[0]
        while True:
            for instr in block.instrs:
                self.tick()
                self.execute(instr, frame)
                for d in instr.defs():
                    _check_range(d, frame.values.get(d))
            self.tick()
            term = block.terminator
            match term:
                case Jump(edge=edge):
                    block = self.take(edge, frame)
                case Branch(cmp=cmp, left=left, right=right):
                    taken = evaluate(
                        OpKind(cmp.value),
                        [self.get(left, frame), self.get(right, frame)],
                    )
                    block = self.take(term.then if taken else term.otherwise, frame)
                case Return(values=values):
                    return [
                        None
                        if isinstance(v, Array) and self.physical
                        else self.storage(v, frame)
                        if isinstance(v, Array)
                        else self.get(v, frame)
                        for v in values
                    ]
                case End():
                    return []
                case Unreachable():
                    raise AssertionError(f"reached 'unreachable' in {f.name}")
                case _:
                    raise AssertionError(term)

    def take(self, edge: Edge, frame: _Frame) -> Block:
        values = [self.get(a, frame) for a in edge.args]
        for p, v in zip(edge.target.params, values, strict=True):
            frame.values[p] = v
            _check_range(p, v)
        return edge.target

    def get(self, x: Operand, frame: _Frame) -> object:
        match x:
            case Value():
                return frame.values[x]
            case Const(value=value):
                if isinstance(value, (bool, str)):
                    return value
                return float(value)
            case Symbol(name="null"):
                return None
            case Symbol(name=name, type=t) if t == NUMBER:
                return 1.0  # @thisx and the like: a stand-in, as for builtins
            case Symbol(name=name):
                return f"@{name}"
            case Undef():
                return None
        raise AssertionError(x)

    # The world (MINDUSTRY.md §5.1).

    def operation(
        self, op: Operation, dests: list[Value], args: list[Operand], frame: _Frame
    ) -> None:
        """Run a Mindustry operation through the shared world model, as the
        MLOG it generates: its operands are given by placeholder names."""
        from mist.instructions.operands import Var
        from mist.world import tokens

        given: dict[str, object] = {}
        operands: list[object] = []
        for k, a in enumerate(args):
            if isinstance(a, Const) and isinstance(a.type, EnumType):
                operands.append(str(a.value))
                continue
            x = self.get(a, frame)
            if isinstance(x, bool):
                x = 1.0 if x else 0.0
            given[f"_o{k}"] = x
            operands.append(Var(f"_o{k}"))
        out: dict[str, object] = {}

        def get(token: str) -> object:
            if token in given:
                return given[token]
            if token in out:
                return out[token]
            if token == "@unit":
                return self.world.bound
            if token.startswith("@"):
                return token
            try:
                return float(token)
            except ValueError:
                return None

        names = [Var(f"_d{k}") for k in range(max(1, len(dests)) + op.temps)]
        if op.binds:
            # The checker made sure a unit method's receiver is the bound
            # unit (MINDUSTRY.md W5).
            assert given["_o0"] == self.world.bound, (op.name, given["_o0"])
        for instruction in op.build(names, operands):
            t = tokens(instruction.to_mlog())
            if t[0] == "set":
                out[t[1]] = get(t[2])
            else:
                assert self.world.execute(t, get, out.__setitem__), t
        for k, d in enumerate(dests):
            x = out.get(f"_d{k}")
            frame.values[d] = bool(_num(x)) if d.type == BOOL else x

    # Physical storage, after storage selection (STORAGE.md).

    def content(self, category: str) -> tuple[str, ...]:
        assert self.program.storage is not None
        return self.program.storage.content.get(category, ())

    def place(self, a: Array, leading: list[int], k: int) -> Place:
        """Element ``k`` of the sub-array of ``a`` selected by ``leading``."""
        for n, size in enumerate(a.dims[: len(leading)]):
            assert 0 <= leading[n] < size, "copy_array index out of range"
        flat = 0
        for n, size in enumerate(a.dims[: len(leading)]):
            flat = flat * size + leading[n]
        flat = flat * math.prod(a.dims[len(leading) :]) + k
        match a.layout:
            case Scalar(id=n):
                return Place("var", f"_a{n}_{flat}")
            case Memory(block=block, base=base):
                return Place("mem", block, base + flat)
            case Spanned(blocks=blocks, capacity=c):
                return Place("mem", blocks[flat // c], flat % c)
            case Keyed(category=c, stride=stride, phase=phase):
                return Place("var", self.content(c)[stride * flat + phase])
            case Table() as layout:
                assert self.program.storage is not None
                name = table_element(layout, flat, self.program.storage.content)
                assert name is not None
                return Place("var", name)
        raise AssertionError(f"array without a layout: {a.hint}")

    def resolve(self, e: Value, frame: _Frame) -> Place:
        ref = frame.values[e]
        match ref:
            case Place():
                return ref
            case Address(block=str() as block, offset=o):
                return Place("mem", block, math.trunc(_num(self.get(o, frame))))
            case Address(block=Value() as v, offset=o):
                held = self.get(v, frame)
                assert isinstance(held, str) and held.startswith("<"), held
                block = held[1:-1]
                return Place("mem", block, math.trunc(_num(self.get(o, frame))))
            case Key(name=name):
                return Place("var", str(self.get(name, frame)))
        raise AssertionError(f"not an element reference: {ref!r}")

    def load(self, e: Value, t: Type, frame: _Frame) -> object:
        """Load through element reference ``e``. Moved out of a loop, a load
        can run before the bounds check that guards its index (OPTIMIZE.md
        O7): past a block's end, or through a bank that holds no block, MLOG's
        ``read`` doesn't trap, and the check stops the program before the
        value is used. It reads as null here."""
        ref = frame.values[e]
        if isinstance(ref, Address):
            if isinstance(ref.block, Value) and self.get(ref.block, frame) is None:
                return None
            place = self.resolve(e, frame)
            if not 0 <= place.offset < self._capacity(place.name):
                return None
            return self.read_place(place, t)
        return self.read_place(self.resolve(e, frame), t)

    def declared(self, name: str) -> bool:
        assert self.program.storage is not None
        return name.startswith("_a") or name in self.program.storage.declared

    def read_place(self, place: Place, t: Type) -> object:
        if place.kind == "var":
            # An undeclared name can't be reached: it reads as null.
            return self.variables.get(place.name) if self.declared(place.name) else None
        capacity = self._capacity(place.name)
        assert 0 <= place.offset < capacity, f"read past {place.name}: {place.offset}"
        raw = self.memory.get(place.name, {}).get(place.offset, 0.0)
        return self._decode(raw, t)

    def write_place(self, place: Place, value: object, t: Type) -> None:
        if place.kind == "var":
            # A write to an undeclared name is lost (DOCS §5.5).
            if self.declared(place.name):
                self.variables[place.name] = value
            return
        capacity = self._capacity(place.name)
        assert 0 <= place.offset < capacity, f"write past {place.name}: {place.offset}"
        self.memory.setdefault(place.name, {})[place.offset] = self._encode(value, t)

    def _capacity(self, block: str) -> int:
        assert self.program.storage is not None
        return self.program.storage.memory[block]

    def _encode(self, value: object, t: Type) -> object:
        """Memory holds numbers (IR.md I2): bools as 1 or 0, enums as their
        variant index. Storage selection puts null there only when memory is
        taken to keep it (STORAGE.md §8.4)."""
        storage = self.program.storage
        keeps = storage is not None and storage.keeps_object
        if value is None and keeps:
            return None
        if t == BOOL:
            assert isinstance(value, bool)
            return 1.0 if value else 0.0
        if isinstance(t, EnumType):
            return float(self.program.enums[t.name].index(str(value)))
        if keeps and not isinstance(value, float):
            return value  # build 160: memory keeps objects (STORAGE.md §8.4)
        assert isinstance(value, float), f"memory can't hold {value!r}"
        return value

    def _decode(self, raw: object, t: Type) -> object:
        if raw is None:
            return None
        if t == BOOL:
            return raw != 0
        if isinstance(t, EnumType):
            return self.program.enums[t.name][int(_num(raw))]
        return raw

    def storage(self, a: Array, frame: _Frame) -> dict[tuple[int, ...], object]:
        if a not in frame.arrays:
            frame.arrays[a] = {}
        return frame.arrays[a]

    def execute(self, instr: Instr, frame: _Frame) -> None:
        match instr:
            case Copy(dest=d, src=s):
                frame.values[d] = self.get(s, frame)
            case Op(dest=d, kind=kind, args=args):
                result = evaluate(kind, [self.get(a, frame) for a in args])
                if (
                    d.type == BOOL
                    and isinstance(result, (int, float))
                    and not isinstance(result, bool)
                    and result in (0, 1)
                ):
                    # A bool is 1 or 0 (CODEGEN.md G2): ``and 1`` gives one
                    # (STORAGE.md §5.5). The number test comes first: from
                    # ``object``, ``in (0, 1)`` narrows ``result`` to an int,
                    # which mypyc then checks, and ``1.0`` isn't one.
                    result = result == 1
                frame.values[d] = result
            case Elem(dest=d, array=a, indices=indices):
                key = []
                for index, size in zip(indices, a.dims, strict=True):
                    i = math.trunc(_num(self.get(index, frame)))
                    if not 0 <= i < size:
                        # An unchecked elem was proven in range: reaching
                        # here is a compiler bug, not a program stop. In an
                        # ``unsafe`` block it is the program's mistake, and
                        # anything may follow (SEMANTICS.md S20).
                        assert instr.checked or instr.unsafe, (
                            f"unchecked elem out of range: {i}"
                        )
                        raise Stopped
                    key.append(i)
                frame.values[d] = ElemRef(self.storage(a, frame), tuple(key))
            case Check(index=index, size=size):
                if not 0 <= math.trunc(_num(self.get(index, frame))) < size:
                    raise Stopped
            case Slot(dest=d, array=a, index=k):
                assert isinstance(a.layout, Scalar)
                frame.values[d] = Place("var", f"_a{a.layout.id}_{k}")
            case Save(values=values):
                stack = self.program.stack
                assert stack is not None, "save without a planned stack"
                if self.stack_used + instr.slots > stack.capacity:
                    assert instr.checked, "a save proved to fit overflowed"
                    raise Stopped("overflow")  # the overflow check (CALLS.md C6)
                saved = [frame.values[v] for v in values]
                for a in instr.arrays:
                    saved += [
                        self.read_place(self.place(a, [], k), a.element)
                        for k in range(a.size)
                    ]
                if isinstance(stack.layout, Memory):
                    storage = self.program.storage
                    keeps = storage is not None and storage.keeps_object
                    assert keeps or all(x is not None for x in saved), (
                        "null saved in memory"
                    )
                self.stack.append(saved)
                self.stack_used += instr.slots
            case Restore(values=values):
                saved = self.stack.pop()
                self.stack_used -= instr.slots
                for v, x in zip(values, saved, strict=False):
                    frame.values[v] = x
                rest = saved[len(values) :]
                for a in instr.arrays:
                    for k in range(a.size):
                        self.write_place(self.place(a, [], k), rest.pop(0), a.element)
            case Bank(dest=d, part=x, layout=layout):
                k = math.trunc(_num(self.get(x, frame)))
                # Moved out of a loop, a bank can be read before the bounds
                # check that guards its use: past the table it holds no
                # block, and the check stops the program before it is used.
                in_table = 0 <= k < len(layout.blocks)
                frame.values[d] = f"<{layout.blocks[k]}>" if in_table else None
            case TableName(dest=d, index=x, layout=layout):
                assert self.program.storage is not None
                frame.values[d] = table_element(
                    layout,
                    math.trunc(_num(self.get(x, frame))),
                    self.program.storage.content,
                )
            case TextRead(dest=d, codes=codes, index=x):
                k = math.trunc(_num(self.get(x, frame)))
                raw = float(codes[k]) if 0 <= k < len(codes) else None
                frame.values[d] = self._decode(raw, d.type)
            case Address() | Key():
                # As in MLOG, the offset or key is read when the element is
                # used, from the variable that holds it (STORAGE.md M7).
                frame.values[instr.dest] = instr
            case Load(dest=d, elem=e) if self.physical:
                frame.values[d] = self.load(e, d.type, frame)
            case Store(elem=e, value=v) if self.physical:
                place = self.resolve(e, frame)
                self.write_place(place, self.get(v, frame), _type_of(v))
            case CopyArray(dest=d, dest_indices=di, src=s, src_indices=si) if (
                self.physical
            ):
                dk = [math.trunc(_num(self.get(i, frame))) for i in di]
                sk = [math.trunc(_num(self.get(i, frame))) for i in si]
                n = math.prod(s.dims[len(sk) :])
                values = [
                    self.read_place(self.place(s, sk, k), s.element) for k in range(n)
                ]
                for k, value in enumerate(values):
                    self.write_place(self.place(d, dk, k), value, d.element)
            case Mindustry(dests=[d], name="lookup", args=[category, index]):
                names = self.content(str(self.get(category, frame)))
                k = math.trunc(_num(self.get(index, frame)))
                frame.values[d] = f"@{names[k]}" if 0 <= k < len(names) else None
            case Mindustry(dests=[d], name=name, args=[x]) if name == TEAM_OF:
                number = self.get(x, frame)
                frame.values[d] = None if number is None else team(number)
            case Mindustry(dests=[d], name="sensor", args=[c, Symbol(name="name")]):
                content = self.get(c, frame)
                frame.values[d] = content[1:] if isinstance(content, str) else None
            case Load(dest=d, elem=e):
                ref = frame.values[e]
                assert isinstance(ref, ElemRef)
                frame.values[d] = ref.storage.get(ref.key)
            case Store(elem=e, value=v):
                ref = frame.values[e]
                assert isinstance(ref, ElemRef)
                ref.storage[ref.key] = self.get(v, frame)
            case CopyArray(dest=d, dest_indices=di, src=s, src_indices=si):
                dk = tuple(math.trunc(_num(self.get(i, frame))) for i in di)
                sk = tuple(math.trunc(_num(self.get(i, frame))) for i in si)
                # Leading indices are checked like an elem's (IR.md §4.3).
                for key, dims in ((dk, d.dims), (sk, s.dims)):
                    if not all(0 <= k < n for k, n in zip(key, dims, strict=False)):
                        raise Stopped
                dst, src = self.storage(d, frame), self.storage(s, frame)
                snapshot = dict(src)
                for key in [k for k in dst if k[: len(dk)] == dk]:
                    del dst[key]
                for key, value in snapshot.items():
                    if key[: len(sk)] == sk:
                        dst[dk + key[len(sk) :]] = value
            case Call(dests=dests, function=name, args=args):
                callee = self.program.functions[name]
                values = [
                    None
                    if isinstance(a, Array) and self.physical
                    else self.storage(a, frame)
                    if isinstance(a, Array)
                    else self.get(a, frame)
                    for a in args
                ]
                results = self.call(callee, values)
                for d, r in zip(dests, results, strict=True):
                    if isinstance(d, Array) and self.physical:
                        continue
                    if isinstance(d, Array):
                        assert isinstance(r, dict)
                        frame.arrays[d] = dict(r)
                    else:
                        frame.values[d] = r
            case Mindustry(dests=dests, name="print", args=[x]):
                value = self.get(x, frame)
                t = _type_of(x)
                if self.mlog_print and value is not None and t == BOOL:
                    value = 1.0 if value else 0.0
                elif self.mlog_print and value is not None and isinstance(t, EnumType):
                    value = float(self.program.enums[t.name].index(str(value)))
                self.printed.append(
                    mlog_text(value) if self.mlog_print else show(value)
                )
            case Mindustry(dests=[d], name="builtin", args=[Symbol(name="unit")]):
                frame.values[d] = self.world.bound
            case Mindustry(dests=[d], name="builtin", args=[Symbol(name=name)]):
                # A fixed stand-in: the world isn't simulated.
                frame.values[d] = 1.0 if d.type == NUMBER else f"<{name}>"
            case Mindustry(dests=[d], name="rand", args=[x]):
                frame.values[d] = rand_stand_in(self.get(x, frame))
            case Mindustry(dests=[d], name="link", args=[Const(value=block)]):
                frame.values[d] = f"<{block}>"
            case Mindustry(dests=[d], name=name, args=[Const(value=var)]) if (
                name == EXPORT_READ
            ):
                frame.values[d] = self.exports.get(str(var))
            case Mindustry(name=name, args=[Const(value=var), x]) if (
                name == EXPORT_WRITE
            ):
                value = self.get(x, frame)
                # MLOG holds a bool as 1 or 0 (IR.md I2).
                self.exports[str(var)] = (
                    (1.0 if value else 0.0) if isinstance(value, bool) else value
                )
            case Mindustry(dests=dests, name=name, args=args) if name in OPERATIONS:
                self.operation(OPERATIONS[name], dests, args, frame)
            case _:
                raise AssertionError(instr)


def table_element(
    layout: Table, k: int, content: Mapping[str, Sequence[str]]
) -> str | None:
    """The variable of element ``k`` of a ``Table`` array: a content name
    for a hybrid's keyed elements, ``_a<id>_<k>`` for the rest; ``None``
    past the array, where the bounds check stops the program first."""
    if not 0 <= k < layout.size:
        return None
    if k < layout.prefix:
        assert layout.keyed is not None
        return content[layout.keyed][k]
    return f"_a{layout.id}_{k}"


def team(number: object) -> str | None:
    """``lookup team``: the team with an id, ``null`` past the last one."""
    k = math.trunc(_num(number))
    if not 0 <= k < 256:
        return None
    return f"@{TEAMS[k]}" if k < len(TEAMS) else f"@team#{k}"


def rand_stand_in(bound: object) -> float:
    """What ``rand(bound)`` gives in the interpreter and the emulator: half
    the bound, a fixed stand-in in its range, as the world isn't
    simulated."""
    return _num(bound) * 0.5


def _type_of(x: Operand) -> Type:
    return x.type


def _check_range(v: Value, x: object) -> None:
    """A value with a range must be a number in it (I8, O10): anything else
    is a compiler bug."""
    r = v.range
    if r is None:
        return
    assert isinstance(x, float), f"{v.hint or 'value'} has range {r} but is {x!r}"
    assert r.lo <= x <= r.hi, f"{v.hint or 'value'} has range {r} but is {x}"
    assert not r.integer or x.is_integer(), (
        f"{v.hint or 'value'} is {x}, not an integer"
    )


def run(
    program: Program,
    steps: int = 100_000,
    names: dict[Value, str] | None = None,
    static: bool = False,
    mlog_print: bool = False,
    block: str | None = None,
) -> Outcome:
    """Run ``program``'s entry function once. With ``names``, each value is
    kept in the variable it is named, as MLOG would: a value that shares a
    name with another while both are live is then overwritten. With
    ``static`` too, every call shares one set of variables, as MLOG's static
    frames do (CALLS.md §7): a recursive call then writes over its caller's
    values unless ``save`` and ``restore`` keep them. With ``mlog_print``, a
    ``bool`` prints as ``1`` or ``0`` and an enum as its index, as MLOG
    prints their encodings (CODEGEN.md §9)."""
    interpreter = _Interpreter(program, steps, names, static)
    interpreter.mlog_print = mlog_print
    interpreter.world.block = block  # World.block
    return interpreter.run()
