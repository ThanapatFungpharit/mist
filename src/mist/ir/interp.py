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
from dataclasses import dataclass, field

from mist.ir.nodes import (
    Array,
    Branch,
    Call,
    Const,
    Copy,
    CopyArray,
    Elem,
    End,
    Function,
    Jump,
    Load,
    Mindustry,
    Op,
    Operand,
    OpKind,
    Program,
    Return,
    Store,
    Symbol,
    Undef,
    Unreachable,
    Value,
)
from mist.ir.printer import format_number
from mist.semantics.types import NUMBER

EQUAL_TOLERANCE = 1e-6
"""Approximately MLOG's; programs under test stay far from the boundary."""


class Stopped(Exception):
    """The program executed a failing bounds check."""


class StepLimit(Exception):
    """The program ran longer than the step budget."""


@dataclass(frozen=True)
class ElemRef:
    storage: dict
    key: tuple[int, ...]


@dataclass
class Outcome:
    printed: list[str]
    ending: str
    """``"end"``, ``"stop"`` or ``"timeout"``."""


@dataclass
class _Frame:
    values: dict[Value, object] = field(default_factory=dict)
    arrays: dict[Array, dict] = field(default_factory=dict)


def _num(x: object) -> float:
    if x is None:
        return 0.0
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


def _equal(a: object, b: object) -> bool:
    if isinstance(a, bool) or isinstance(b, bool) or isinstance(a, str):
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


class _Interpreter:
    def __init__(self, program: Program, steps: int):
        self.program = program
        self.steps = steps
        self.printed: list[str] = []

    def tick(self) -> None:
        self.steps -= 1
        if self.steps < 0:
            raise StepLimit

    def run(self) -> Outcome:
        try:
            self.call(self.program.main, [])
            ending = "end"
        except Stopped:
            ending = "stop"
        except StepLimit:
            ending = "timeout"
        return Outcome(self.printed, ending)

    def call(self, f: Function, args: list[object]) -> list[object]:
        frame = _Frame()
        for p, a in zip(f.params, args, strict=True):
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
                        self.storage(v, frame)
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

    def take(self, edge, frame: _Frame):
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
            case Symbol(name=name):
                return f"@{name}"
            case Undef():
                return None
        raise AssertionError(x)

    def storage(self, a: Array, frame: _Frame) -> dict:
        if a not in frame.arrays:
            frame.arrays[a] = {}
        return frame.arrays[a]

    def execute(self, instr, frame: _Frame) -> None:
        match instr:
            case Copy(dest=d, src=s):
                frame.values[d] = self.get(s, frame)
            case Op(dest=d, kind=kind, args=args):
                frame.values[d] = evaluate(kind, [self.get(a, frame) for a in args])
            case Elem(dest=d, array=a, indices=indices, checked=checked):
                key = []
                for index, size in zip(indices, a.dims, strict=True):
                    i = math.trunc(_num(self.get(index, frame)))
                    if not 0 <= i < size:
                        # An unchecked elem was proven in range: reaching
                        # here is a compiler bug, not a program stop.
                        assert checked, f"unchecked elem out of range: {i}"
                        raise Stopped
                    key.append(i)
                frame.values[d] = ElemRef(self.storage(a, frame), tuple(key))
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
                    self.storage(a, frame)
                    if isinstance(a, Array)
                    else self.get(a, frame)
                    for a in args
                ]
                results = self.call(callee, values)
                for d, r in zip(dests, results, strict=True):
                    if isinstance(d, Array):
                        assert isinstance(r, dict)
                        frame.arrays[d] = dict(r)
                    else:
                        frame.values[d] = r
            case Mindustry(dests=dests, name="print", args=[x]):
                self.printed.append(show(self.get(x, frame)))
            case Mindustry(dests=[d], name="builtin", args=[Symbol(name=name)]):
                # A fixed stand-in: the world isn't simulated.
                frame.values[d] = 1.0 if d.type == NUMBER else f"<{name}>"
            case _:
                raise AssertionError(instr)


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


def run(program: Program, steps: int = 100_000) -> Outcome:
    """Run ``program``'s entry function once."""
    return _Interpreter(program, steps).run()
