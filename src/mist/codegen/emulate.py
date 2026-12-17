"""An MLOG emulator, for testing code generation (CODEGEN.md §9).

It runs MLOG text, one line per instruction, for the instructions code
generation emits. Values follow the reference interpreter's model, so the
two can be compared: numbers, ``null`` (``None``), strings, and content as
the string ``"@copper"``. ``true`` and ``false`` are ``1`` and ``0``, as in
MLOG. The arithmetic is the interpreter's (``mist.ir.interp.evaluate``).
"""

from __future__ import annotations

import math
import re
import struct
from collections.abc import Generator, Iterator, Mapping, MutableMapping
from typing import TypedDict, Unpack, override

from mist.instructions import op
from mist.ir.interp import (
    Outcome,
    _f32,
    _java_round,
    _long,
    _num,
    _result,
    _wrap,
    evaluate,
    mlog_text,
    rand_stand_in,
    team,
)
from mist.ir.nodes import OpKind
from mist.numbers import assembler_value, packed_color
from mist.world import World, block_name, operands, tokens

_BLOCK = re.compile(r"[a-z][a-zA-Z]*\d+")
"""A linked block's name. Generated variables start with ``_``."""
_STRING_ESCAPES = {"n": "\n", '"': '"', "\\": "\\"}
_UNARY = frozenset(
    c.keyword
    for c in vars(op).values()
    if isinstance(c, type) and issubclass(c, op.UnaryOp) and c is not op.UnaryOp
)
"""The ``op``s that read one operand (``mist.instructions.op``)."""

TEXT_BUFFER = 400
DRAW_BUFFER = 256
"""What the game's buffers hold (``LExecutor``), kept to with ``buffers``."""

ACCUMULATED_MAX = 5
"""The ticks' worth of instructions a processor can save up while it waits
(``LogicBlock.maxInstructionScale``)."""

TICK = _f32(1 / 60)
"""The seconds ``wait`` counts each tick."""


def _unescape(s: str) -> str:
    def escape(m: re.Match[str]) -> str:
        if m[1].startswith("u"):
            return chr(int(m[1][1:], 16))
        # An unknown escape is no escape: its backslash stays.
        return _STRING_ESCAPES.get(m[1], m[0])

    return re.sub(r"\\(u[0-9a-fA-F]{4}|.)", escape, s[1:-1])


def _strictly_equal(a: object, b: object) -> bool:
    """``ConditionOp.strictEqual``: exactly the same number, or the same
    object. ``null`` isn't 0, as it is for ``equal``."""
    if isinstance(a, (int, float)) and isinstance(b, (int, float)):
        return float(a) == float(b)
    return type(a) is type(b) and a == b


def _test(cmp: str, a: object, b: object) -> bool:
    """``ConditionOp.test``, for ``jump`` and ``select``."""
    if cmp == "always":
        return True
    if cmp == "strictEqual":
        return _strictly_equal(a, b)
    return bool(evaluate(OpKind(cmp), [a, b]))


def _mod(a: float, n: float) -> float:
    return math.fmod(math.fmod(a, n) + n, n)


def _log(x: float) -> float:
    """Java's ``Math.log``."""
    if x == 0:
        return -math.inf
    return math.log(x) if x > 0 else math.nan


def _angle_diff(a: float, b: float) -> float:
    """Arc's ``Angles.angleDist``, in floats."""

    def turn(x: float) -> float:
        return _f32(math.fmod(_f32(_f32(math.fmod(x, 360)) + 360), 360))

    x, y = _f32(a), _f32(b)
    if math.isinf(x) or math.isinf(y):
        return math.nan
    x, y = turn(x), turn(y)
    d = _f32(x - y)
    return min(*(_f32(e + 360) if e < 0 else e for e in (d, -d)))


_GRADIENTS = (
    *((1, 1), (-1, 1), (1, -1), (-1, -1), (1, 0), (-1, 0)),
    *((1, 0), (-1, 0), (0, 1), (0, -1), (0, 1), (0, -1)),
)


def _permuted(x: int) -> int:
    """``Simplex.perm`` with seed 0, in Java ints."""
    x = (x & 255) * 0x45D9F3B & 0xFFFFFFFF
    x = ((x >> 16) ^ x) * 0x45D9F3B & 0xFFFFFFFF
    return ((x >> 16) ^ x) & 0xFF


def _noise(x: float, y: float) -> float:
    """Arc's ``Simplex.raw2d`` with seed 0."""
    skew = (x + y) * (0.5 * (math.sqrt(3.0) - 1.0))
    g = (3.0 - math.sqrt(3.0)) / 6.0

    def wrap(n: int) -> int:
        return (n + 2**31) % 2**32 - 2**31

    def fast_floor(v: float) -> int:
        n = max(-(2**31), min(int(v), 2**31 - 1))  # Java's cast to an int
        return n if v > 0 else wrap(n - 1)

    i, j = fast_floor(x + skew), fast_floor(y + skew)
    t = wrap(i + j) * g
    x0, y0 = x - (i - t), y - (j - t)
    i1, j1 = (1, 0) if x0 > y0 else (0, 1)
    ii, jj = i & 255, j & 255
    corners = (
        (x0, y0, ii + _permuted(jj)),
        (x0 - i1 + g, y0 - j1 + g, ii + i1 + _permuted(jj + j1)),
        (x0 - 1.0 + 2.0 * g, y0 - 1.0 + 2.0 * g, ii + 1 + _permuted(jj + 1)),
    )
    total = 0.0
    for cx, cy, hashed in corners:
        near = 0.5 - cx * cx - cy * cy
        if near >= 0:
            gx, gy = _GRADIENTS[_permuted(hashed) % 12]
            near *= near
            total += near * near * (gx * cx + gy * cy)
    return 70.0 * total


def _compute(name: str, args: list[object]) -> object:
    """One ``op`` (``LogicOp``): the interpreter's arithmetic, and the
    operations Mist has no operator or function for."""
    if name not in _UNARY and len(args) < 2:
        raise AssertionError(f"'op {name}' takes two operands")
    if name == "strictEqual":
        return 1.0 if _strictly_equal(args[0], args[1]) else 0.0
    if name not in _EXTRA:
        result = evaluate(_OPS[name], args)
        return (1.0 if result else 0.0) if isinstance(result, bool) else result
    v = [_num(x) for x in args]
    match name:
        case "emod":
            return _result(_mod(v[0], v[1])) if v[1] != 0 else None
        case "ushr":
            word = _long(v[0]) & (1 << 64) - 1
            return float(_wrap(word >> (_long(v[1]) % 64)))
        case "logn":
            a, b = _log(v[0]), _log(v[1])
            return None if b == 0 else _result(a / b)
        case "sign":
            return float((v[0] > 0) - (v[0] < 0))
        case "round":
            return float(_java_round(v[0]))
        case "angleDiff":
            return _result(_angle_diff(v[0], v[1]))
        case "noise":
            return _result(_noise(v[0], v[1]))
    raise AssertionError(name)


_KEYWORDS = frozenset(
    c.keyword
    for c in vars(op).values()
    if isinstance(c, type) and issubclass(c, op.Op) and hasattr(c, "keyword")
)
_EXTRA = frozenset(
    {"emod", "ushr", "logn", "sign", "round", "angleDiff", "noise", "strictEqual"}
)
_OPS = {k: OpKind(k) for k in _KEYWORDS - _EXTRA - {"rand"}}
"""The ``op``s the IR has too."""


class Emulator:
    def __init__(
        self,
        text: str,
        content: dict[str, tuple[str, ...]] | None = None,
        builtins: dict[str, object] | None = None,
        keeps_object: bool = False,
        restarts_at_zero: bool = False,
        block: str | None = None,
        ipt: int = 1,
        buffers: bool = False,
    ):
        self.ipt = ipt
        """Instructions per tick: 2, 8 or 25 for a micro, logic or hyper
        processor (``mist.processors.IPT``), for ``run_linked``."""
        self.ticks = 0
        """Ticks run by ``run_linked``."""
        self.accumulator = float(ipt)
        """The lines ``run_linked`` may still run, as the game counts them."""
        self.yielded = False
        """Whether the last line run ended the processor's tick."""
        self.timed = False
        """Whether ``wait`` takes ticks (``run_linked``), not one line."""
        self.waiting: dict[int, float] = {}
        """The seconds each ``wait`` has waited, by line."""
        self.buffers = buffers
        """Whether text and drawing past what the game's buffers hold is
        lost, as in game. Off, a test sees everything a program prints."""
        self.drawn = 0
        """The commands in the draw buffer."""
        self.counter: int | float = 0
        """The next line. A ``set`` may leave a fraction, as in game."""
        self.restarts_at_zero = restarts_at_zero
        """A jump to line 0 starts a new run (``Output.restarts_at_zero``)."""
        # Only a newline ends a line (``LParser``): a string may hold "\x1c".
        self.lines = [tokens(x) for x in text.split("\n") if x.strip()]
        self.content = content or {}
        # The game's @<category>Count: the size of each lookup table.
        self.builtins: dict[str, object] = {
            f"{c}Count": float(len(names)) for c, names in self.content.items()
        }
        self.builtins.update(builtins or {})
        self.keeps_object = keeps_object
        # A variable exists only if its name appears in the program (DOCS §5.5).
        self.exists = {t for line in self.lines for t in operands(line)}
        self.exists.add("@counter")
        self.literals: dict[str, float | None] = {}
        self.variables: dict[str, object] = {}
        self.world = World(keeps_object)
        self.world.block = block
        self.builtins.setdefault("links", float(self.world.links))
        self.printed: list[str] = []
        self.flushed = 0
        """The first entry of ``printed`` still in the text buffer."""
        self.executed = 0
        """The instructions run so far: the dynamic instruction count
        (DOCS §8.1)."""

    def value(self, token: str) -> object:
        if token.startswith('"'):
            return _unescape(token)
        number = self.literals.get(token)
        if number is None and token not in self.literals:
            # As the game reads it (mist.numbers).
            number = self.literals[token] = assembler_value(token)
        if number is not None:
            return number
        match token:
            case "null":
                return None
            case "true":
                return 1.0
            case "false":
                return 0.0
        if token.startswith("@"):
            if token == "@counter":
                return float(self.counter)
            if token == "@unit":
                return self.world.bound
            return self.builtins.get(token[1:], token)
        if token not in self.variables and _BLOCK.fullmatch(token):
            return f"<{token}>"  # a linked block (MINDUSTRY.md W1)
        return self.variables.get(token)

    def set(self, name: str, value: object) -> None:
        if name == "@counter":
            # An object leaves the number, and so the next line, as it was
            # (LVar.set, LVar.setnum).
            if isinstance(value, (int, float)):
                n = float(value)
                self.counter = int(n) if n.is_integer() else n
        elif name not in ("null", "true", "false") and not name.startswith("@"):
            # Anything else is a constant, which can't be written.
            self.variables[name] = value

    @property
    def memory(self) -> dict[str, list[object]]:
        return self.world.memory

    def run(self, steps: int = 2_000_000, runs: int = 1) -> Outcome:
        """Run from line 0. MLOG starts the program over at ``end`` or past
        the last line, keeping every variable: with ``runs``, that many runs
        happen before the outcome is ``"end"``."""
        self.counter = 0
        while True:
            if self.counter >= len(self.lines):
                # Also past a `set @counter` this far.
                runs -= 1
                if runs == 0:
                    return Outcome(self.printed, "end", self.world.log)
                self.counter = 0
            steps -= 1
            if steps < 0:
                return Outcome(self.printed, "timeout", self.world.log)
            ending = self.step()
            if ending == "end" and runs > 1:
                runs -= 1
                self.counter = 0
            elif ending is not None:
                return Outcome(self.printed, ending, self.world.log)

    def step(self) -> str | None:
        """Run the next line (``LExecutor.runOnce``). Returns how the run
        ended, if it did."""
        self.yielded = False
        if not 0 <= self.counter < len(self.lines):
            self.counter = 0
        line = self.lines[int(self.counter)]
        self.counter += 1
        self.executed += 1
        if self.timed and line[0] == "wait":
            self.wait(_num(self.value(line[1])))
            return None
        return self.execute(line)

    def wait(self, seconds: float) -> None:
        """``WaitI``: end the tick, and come back to this line until the time
        is up. A ``wait`` of 0 or less ends the tick only."""
        at = int(self.counter) - 1
        waited = self.waiting.get(at, 0.0)
        if 0 < seconds and waited < seconds:
            self.counter -= 1
            self.waiting[at] = _f32(waited + TICK)
            self.yielded = True
            return
        self.waiting[at] = 0.0
        self.yielded = seconds <= 0
        self.world.waited(seconds)

    def tick(self) -> Generator[str | None]:
        """Run one tick's lines (``LogicBlock.updateTile``), giving how the
        run ended after each, if it did. The lines a ``wait`` leaves unused
        are saved up, to a limit."""
        self.accumulator = min(self.accumulator, float(ACCUMULATED_MAX * self.ipt))
        while self.accumulator >= 1:
            yield self.step()
            if self.yielded:
                break
            self.accumulator -= 1
        self.accumulator += self.ipt

    def execute(self, t: list[str]) -> str | None:
        v = self.value
        match t[0]:
            case "set":
                self.set(t[1], v(t[2]))
                restarts = self.counter == 0 and self.restarts_at_zero
                if t[1] == "@counter" and restarts:
                    return "end"
            case "op" if t[1] == "rand":
                self.set(t[2], rand_stand_in(v(t[3])))
            case "op":
                # A unary op's second operand is unused: it may only declare
                # a name (CODEGEN.md G16).
                used = t[3:4] if t[1] in _UNARY else t[3:5]
                self.set(t[2], _compute(t[1], [v(x) for x in used]))
            case "jump":
                target = int(t[1])
                if t[2] == "always" or _test(t[2], v(t[3]), v(t[4])):
                    self.counter = target
                    if target == 0 and self.restarts_at_zero:
                        return "end"
            case "select":
                # SelectI: result = op.test(comp0, comp1) ? a : b.
                taken = _test(t[2], v(t[3]), v(t[4]))
                self.set(t[1], v(t[5]) if taken else v(t[6]))
            case "print":
                self.print(v(t[1]))
            case "printchar":
                x = v(t[1])
                assert not (isinstance(x, str) and x.startswith("@")), (
                    "the icons of content aren't modelled"
                )
                if isinstance(x, float):
                    self.append(chr(math.floor(x) & 0xFFFF))
            case "format":
                self.format(mlog_text(v(t[1])))
            case "printflush":
                self.flushed = len(self.printed)
                self.world.execute(t, v, self.set)
            case "end":
                return "end"
            case "stop":
                self.counter -= 1  # it stays on this line (StopI)
                return "stop"
            case "read" if t[2].startswith(('"', "_s")) or self.holds_text(t[2]):
                # ReadI on a string, or on a variable that holds one
                # (``SetText``): the character code; NaN out of range,
                # which leaves @counter as it is (falls through).
                text = v(t[2])
                assert isinstance(text, str)
                k = math.trunc(_num(v(t[3])))
                self.set(t[1], float(ord(text[k])) if 0 <= k < len(text) else None)
            case "read" if t[2] == "@this":
                self.set(t[1], self.read_self(v(t[3])))
            case "write" if t[2] == "@this":
                self.write_self(v(t[1]), v(t[3]))
            case "sensor" if t[3] == "@id" and self.content_id(v(t[2])) is not None:
                self.set(t[1], self.content_id(v(t[2])))
            case "lookup" if t[1] == "team":
                self.set(t[2], team(_num(v(t[3]))))
            case "packcolor":
                channels = [
                    int(_f32(_f32(min(max(_num(v(x)), 0.0), 1.0)) * 255))
                    for x in t[2:6]
                ]
                self.set(t[1], packed_color(*channels))
            case "unpackcolor":
                (bits,) = struct.unpack(">Q", struct.pack(">d", _num(v(t[5]))))
                for name, shift in zip(t[1:5], (24, 16, 8, 0), strict=True):
                    self.set(name, _f32((bits >> shift & 255) / 255))
            case "setrate":
                pass  # only for world processors: any other skips the line
            case "draw" if self.buffers and self.drawn >= DRAW_BUFFER:
                pass
            case "lookup":
                names = self.content.get(t[1], ())
                k = math.trunc(_num(v(t[3])))
                self.set(t[2], f"@{names[k]}" if 0 <= k < len(names) else None)
            case _ if self.world.execute(t, v, self.set):
                if t[0] == "draw":
                    self.drawn += 1
                elif t[0] == "drawflush":
                    self.drawn = 0
            case _:
                raise AssertionError(f"the emulator can't run {' '.join(t)!r}")
        return None

    def content_id(self, x: object) -> float | None:
        """The ``lookup`` index of content ``x`` (``getLogicId``)."""
        if isinstance(x, str) and x.startswith("@"):
            for names in self.content.values():
                if x[1:] in names:
                    return float(names.index(x[1:]))
        return None

    def format(self, text: str) -> None:
        """FormatI: replace the first placeholder with the lowest number,
        ``{0}`` to ``{9}``, in the text buffer. It may have been printed in
        parts: ``text`` then goes where it starts."""
        buffer = "".join(self.printed[self.flushed :])
        found = min(
            re.finditer(r"\{([0-9])\}", buffer), key=lambda m: m[1], default=None
        )
        if found is None:
            return
        at = 0
        """Where entry ``k`` starts in the buffer."""
        for k in range(self.flushed, len(self.printed)):
            s = self.printed[k]
            start, end = found.start() - at, found.end() - at
            at += len(s)
            if end <= 0 or start >= len(s):
                continue
            put = text if start >= 0 else ""
            self.printed[k] = s[: max(start, 0)] + put + s[max(end, 0) :]
        if self.buffers:
            over = len(buffer) - 3 + len(text) - TEXT_BUFFER
            while over > 0:
                last = self.printed.pop()
                if len(last) > over:
                    self.printed.append(last[:-over])
                over -= len(last)

    def print(self, x: object) -> None:
        """PrintI: an object's text is cut where the buffer is full."""
        text = mlog_text(x)
        if self.buffers and not isinstance(x, (int, float)):
            text = text[: max(TEXT_BUFFER - self.buffered(), 0)]
        self.append(text)

    def append(self, text: str) -> None:
        if not self.buffers or self.buffered() < TEXT_BUFFER:
            self.printed.append(text)

    def buffered(self) -> int:
        return sum(map(len, self.printed[self.flushed :]))

    def holds_text(self, token: str) -> bool:
        """Whether a variable holds a string, not content or a building."""
        x = self.variables.get(token)
        return isinstance(x, str) and not x.startswith("@") and block_name(x) is None

    def variable(self, name: str) -> object:
        """What a processor's ``read`` by ``name`` gives
        (``LogicBuild.read``)."""
        return self.value(name) if name in self.exists else None

    def read_self(self, address: object) -> object:
        if isinstance(address, str):
            return self.variable(address)
        k = math.trunc(_num(address))
        return f"<link{k}>" if 0 <= k < self.world.links else None

    def write_self(self, value: object, address: object) -> None:
        if isinstance(address, str) and address in self.exists:
            self.set(address, value)


class EmulatorOptions(TypedDict, total=False):
    """The keyword arguments of ``Emulator``."""

    content: dict[str, tuple[str, ...]] | None
    builtins: dict[str, object] | None
    keeps_object: bool
    restarts_at_zero: bool
    block: str | None
    ipt: int
    buffers: bool


def emulate(
    text: str,
    steps: int = 2_000_000,
    runs: int = 1,
    **options: Unpack[EmulatorOptions],
) -> Outcome:
    """Run ``text`` from line 0 until it ends ``runs`` times, stops or times
    out."""
    return Emulator(text, **options).run(steps, runs)


class _Variables(MutableMapping[str, object]):
    """An emulated processor's variables, as another processor's ``read``
    and ``write`` reach them by name: only names its program uses exist,
    so a write to any other name is lost (DOCS §5.5)."""

    def __init__(self, emulator: Emulator):
        self.emulator = emulator

    @override
    def __getitem__(self, name: str) -> object:
        if name not in self.emulator.exists:
            raise KeyError(name)
        return self.emulator.variable(name)

    @override
    def __setitem__(self, name: str, value: object) -> None:
        if name in self.emulator.exists:
            self.emulator.set(name, value)

    @override
    def __delitem__(self, name: str) -> None:
        raise TypeError("a processor's variables can't be removed")

    @override
    def __iter__(self) -> Iterator[str]:
        return iter(self.emulator.variables)

    @override
    def __len__(self) -> int:
        return len(self.emulator.variables)


def run_linked(
    main: Emulator, helpers: Mapping[str, Emulator], steps: int = 2_000_000
) -> Outcome:
    """Run ``main`` once, from line 0, with processors linked to it under
    the names of ``helpers`` (CALLS.md C7, C8), as the game runs them: each
    tick, every processor in turn, ``main`` first, runs as many lines as
    its ``ipt``, each from its own instruction pointer. A ``wait`` ends a
    processor's tick until its time is up (``Emulator.wait``). A helper starts
    over whenever it ends and is idle once it stops. ``steps`` bounds the
    lines ``main`` runs; ``main.ticks`` counts the ticks, the last one
    included."""
    for name, helper in helpers.items():
        main.world.processors[name] = _Variables(helper)
    for processor in (main, *helpers.values()):
        processor.counter = 0
        processor.accumulator = float(processor.ipt)
        processor.timed = True
    stopped: set[str] = set()
    main.ticks = 0
    while True:
        main.ticks += 1
        for ending in main.tick():
            steps -= 1
            if ending is None and main.counter >= len(main.lines):
                ending = "end"
            if ending is None and steps < 0:
                ending = "timeout"
            if ending is not None:
                return Outcome(main.printed, ending, main.world.log)
        for name, helper in helpers.items():
            if name in stopped:
                continue
            for ending in helper.tick():
                if ending == "end":
                    helper.counter = 0
                elif ending == "stop":
                    stopped.add(name)
                    break
