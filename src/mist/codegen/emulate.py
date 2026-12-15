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
from collections.abc import Iterator, Mapping, MutableMapping
from typing import TypedDict, Unpack, override

from mist.instructions import op
from mist.ir.interp import Outcome, _num, evaluate, mlog_text, rand_stand_in
from mist.ir.nodes import OpKind
from mist.numbers import game_value
from mist.world import World, tokens

_NUMBER = re.compile(r"-?\d+(\.\d+)?")
_BLOCK = re.compile(r"[a-z][a-zA-Z]*\d+")
"""A linked block's name. Generated variables start with ``_``."""
_STRING_ESCAPES = {"n": "\n", '"': '"', "\\": "\\"}
_UNARY = frozenset(
    c.keyword
    for c in vars(op).values()
    if isinstance(c, type) and issubclass(c, op.UnaryOp) and c is not op.UnaryOp
)
"""The ``op``s that read one operand (``mist.instructions.op``)."""


def _unescape(s: str) -> str:
    def escape(m: re.Match[str]) -> str:
        if m[1].startswith("u"):
            return chr(int(m[1][1:], 16))
        return _STRING_ESCAPES.get(m[1], m[1])

    return re.sub(r"\\(u[0-9a-fA-F]{4}|.)", escape, s[1:-1])


def _strictly_equal(a: object, b: object) -> bool:
    """``ConditionOp.strictEqual``: exactly the same number, or the same
    object. ``null`` isn't 0, as it is for ``equal``."""
    if isinstance(a, (int, float)) and isinstance(b, (int, float)):
        return float(a) == float(b)
    return type(a) is type(b) and a == b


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
    ):
        self.ipt = ipt
        """Instructions per tick: 2, 8 or 25 for a micro, logic or hyper
        processor (``mist.processors.IPT``), for ``run_linked``."""
        self.ticks = 0
        """Ticks run by ``run_linked``."""
        self.restarts_at_zero = restarts_at_zero
        """A jump to line 0 starts a new run (``Output.restarts_at_zero``)."""
        self.lines = [tokens(x) for x in text.splitlines() if x.strip()]
        self.content = content or {}
        # The game's @<category>Count: the size of each lookup table.
        self.builtins: dict[str, object] = {
            f"{c}Count": float(len(names)) for c, names in self.content.items()
        }
        self.builtins.update(builtins or {})
        self.keeps_object = keeps_object
        # A variable exists only if its name appears in the program (DOCS §5.5).
        self.exists = {t for line in self.lines for t in line[1:]}
        self.variables: dict[str, object] = {}
        self.world = World(keeps_object)
        self.world.block = block
        self.printed: list[str] = []
        self.flushed = 0
        """The first entry of ``printed`` still in the text buffer."""
        self.executed = 0
        """The instructions run so far: the dynamic instruction count
        (DOCS §8.1)."""

    def value(self, token: str) -> object:
        if token.startswith('"'):
            return _unescape(token)
        if _NUMBER.fullmatch(token) and abs(float(token)) < 2.0**63:
            read = game_value(token)  # as the game reads it (mist.numbers)
            return read if read is not None else float(token)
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
            self.counter = math.trunc(_num(value))
        else:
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
                runs -= 1
                if runs == 0:
                    return Outcome(self.printed, "end", self.world.log)
                self.counter = 0
            steps -= 1
            if steps < 0:
                return Outcome(self.printed, "timeout", self.world.log)
            line = self.lines[self.counter]
            self.counter += 1
            self.executed += 1
            ending = self.execute(line)
            if ending == "end" and runs > 1:
                runs -= 1
                self.counter = 0
            elif ending is not None:
                return Outcome(self.printed, ending, self.world.log)

    def execute(self, t: list[str]) -> str | None:
        v = self.value
        match t[0]:
            case "set":
                self.set(t[1], v(t[2]))
                if t[1] == "@counter" and self.counter == 0 and self.restarts_at_zero:
                    return "end"
            case "op" if t[1] == "rand":
                self.set(t[2], rand_stand_in(v(t[3])))
            case "op":
                args = [v(x) for x in t[3:]]
                kind = OpKind(t[1])
                if t[1] in _UNARY:
                    # A unary op's second operand is unused: it may only
                    # declare a name (CODEGEN.md G16).
                    args = args[:1]
                result = evaluate(kind, args)
                if isinstance(result, bool):
                    result = 1.0 if result else 0.0
                self.set(t[2], result)
            case "jump":
                target = int(t[1])
                if (
                    t[2] == "always"
                    or (t[2] == "strictEqual" and _strictly_equal(v(t[3]), v(t[4])))
                    or (
                        t[2] != "strictEqual"
                        and evaluate(OpKind(t[2]), [v(t[3]), v(t[4])])
                    )
                ):
                    self.counter = target
                    if target == 0 and self.restarts_at_zero:
                        return "end"
            case "select":
                # SelectI: result = op.test(comp0, comp1) ? a : b.
                taken = evaluate(OpKind(t[2]), [v(t[3]), v(t[4])])
                self.set(t[1], v(t[5]) if taken else v(t[6]))
            case "print":
                self.printed.append(mlog_text(v(t[1])))
            case "format":
                self.format(mlog_text(v(t[1])))
            case "printflush":
                self.flushed = len(self.printed)
                self.world.execute(t, v, self.set)
            case "end":
                return "end"
            case "stop":
                return "stop"
            case "read" if t[2].startswith('"') or t[2].startswith("_s"):
                # ReadI on a string, or on a variable that holds one
                # (``SetText``): the character code; NaN out of range,
                # which leaves @counter as it is (falls through).
                text = v(t[2])
                assert isinstance(text, str), f"no string in {t[2]}"
                k = math.trunc(_num(v(t[3])))
                code = float(ord(text[k])) if 0 <= k < len(text) else None
                if t[1] == "@counter":
                    if code is not None:
                        self.counter = int(code)
                else:
                    self.set(t[1], code)
            case "read" if t[2] == "@this":
                self.set(t[1], self.read_self(v(t[3])))
            case "write" if t[2] == "@this":
                self.write_self(v(t[1]), v(t[3]))
            case "sensor" if t[3] == "@id" and self.content_id(v(t[2])) is not None:
                self.set(t[1], self.content_id(v(t[2])))
            case "lookup":
                names = self.content.get(t[1], ())
                k = math.trunc(_num(v(t[3])))
                self.set(t[2], f"@{names[k]}" if 0 <= k < len(names) else None)
            case _ if self.world.execute(t, v, self.set):
                pass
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
        ``{0}`` to ``{9}``, in the text buffer."""
        best: tuple[int, int, int] | None = None
        for k in range(self.flushed, len(self.printed)):
            for m in re.finditer(r"\{([0-9])\}", self.printed[k]):
                key = (int(m[1]), k, m.start())
                if best is None or key[0] < best[0]:
                    best = key
        if best is None:
            return
        _, k, at = best
        s = self.printed[k]
        self.printed[k] = s[:at] + text + s[at + 3 :]

    def read_self(self, address: object) -> object:
        if isinstance(address, str) and address in self.exists:
            return self.variables.get(address)
        return None

    def write_self(self, value: object, address: object) -> None:
        if isinstance(address, str) and address in self.exists:
            self.variables[address] = value


class EmulatorOptions(TypedDict, total=False):
    """The keyword arguments of ``Emulator``."""

    content: dict[str, tuple[str, ...]] | None
    builtins: dict[str, object] | None
    keeps_object: bool
    restarts_at_zero: bool
    block: str | None
    ipt: int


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
        return self.emulator.variables.get(name)

    @override
    def __setitem__(self, name: str, value: object) -> None:
        if name in self.emulator.exists:
            self.emulator.variables[name] = value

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
    its ``ipt``, each from its own instruction pointer. A helper starts
    over whenever it ends and is idle once it stops. ``steps`` bounds the
    lines ``main`` runs; ``main.ticks`` counts the ticks, the last one
    included."""
    for name, helper in helpers.items():
        main.world.processors[name] = _Variables(helper)
        helper.counter = 0
    stopped: set[str] = set()
    main.counter = 0
    main.ticks = 0
    while True:
        main.ticks += 1
        for _ in range(main.ipt):
            if main.counter >= len(main.lines):
                return Outcome(main.printed, "end", main.world.log)
            steps -= 1
            if steps < 0:
                return Outcome(main.printed, "timeout", main.world.log)
            line = main.lines[main.counter]
            main.counter += 1
            main.executed += 1
            ending = main.execute(line)
            if ending is not None:
                return Outcome(main.printed, ending, main.world.log)
        for name, helper in helpers.items():
            for _ in range(helper.ipt):
                if name in stopped:
                    break
                if helper.counter >= len(helper.lines):
                    helper.counter = 0
                line = helper.lines[helper.counter]
                helper.counter += 1
                helper.executed += 1
                match helper.execute(line):
                    case "end":
                        helper.counter = 0
                    case "stop":
                        stopped.add(name)
