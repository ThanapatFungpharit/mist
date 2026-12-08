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

from mist.ir.interp import Outcome, _num, evaluate, show
from mist.ir.nodes import OpKind

_NUMBER = re.compile(r"-?\d+(\.\d+)?")
_STRING_ESCAPES = {"n": "\n", '"': '"', "\\": "\\"}


def tokens(line: str) -> list[str]:
    """Split a line on spaces, keeping string literals whole."""
    out: list[str] = []
    k = 0
    while k < len(line):
        if line[k] == " ":
            k += 1
        elif line[k] == '"':
            j = k + 1
            while line[j] != '"':
                j += 2 if line[j] == "\\" else 1
            out.append(line[k : j + 1])
            k = j + 1
        else:
            j = line.find(" ", k)
            j = len(line) if j < 0 else j
            out.append(line[k:j])
            k = j
    return out


def _unescape(s: str) -> str:
    return re.sub(r"\\(.)", lambda m: _STRING_ESCAPES.get(m[1], m[1]), s[1:-1])


class Emulator:
    def __init__(
        self,
        text: str,
        content: dict[str, tuple[str, ...]] | None = None,
        builtins: dict[str, object] | None = None,
        keeps_null: bool = False,
    ):
        self.lines = [tokens(x) for x in text.splitlines() if x.strip()]
        self.content = content or {}
        self.builtins = builtins or {}
        self.keeps_null = keeps_null
        # A variable exists only if its name appears in the program (DOCS §5.5).
        self.exists = {t for line in self.lines for t in line[1:]}
        self.variables: dict[str, object] = {}
        self.memory: dict[str, list[object]] = {}
        self.printed: list[str] = []

    def value(self, token: str) -> object:
        if token.startswith('"'):
            return _unescape(token)
        if _NUMBER.fullmatch(token) and abs(float(token)) < 2.0**63:
            return float(token)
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
            return self.builtins.get(token[1:], token)
        return self.variables.get(token)

    def set(self, name: str, value: object) -> None:
        if name == "@counter":
            self.counter = math.trunc(_num(value))
        else:
            self.variables[name] = value

    def block(self, name: str) -> list[object]:
        if name not in self.memory:
            size = 512 if name.startswith("bank") else 64
            self.memory[name] = [0.0] * size
        return self.memory[name]

    def run(self, steps: int = 2_000_000, runs: int = 1) -> Outcome:
        """Run from line 0. MLOG starts the program over at ``end`` or past
        the last line, keeping every variable: with ``runs``, that many runs
        happen before the outcome is ``"end"``."""
        self.counter = 0
        while True:
            if self.counter >= len(self.lines):
                runs -= 1
                if runs == 0:
                    return Outcome(self.printed, "end")
                self.counter = 0
            steps -= 1
            if steps < 0:
                return Outcome(self.printed, "timeout")
            line = self.lines[self.counter]
            self.counter += 1
            ending = self.execute(line)
            if ending == "end" and runs > 1:
                runs -= 1
                self.counter = 0
            elif ending:
                return Outcome(self.printed, ending)

    def execute(self, t: list[str]) -> str | None:
        v = self.value
        match t[0]:
            case "set":
                self.set(t[1], v(t[2]))
            case "op":
                args = [v(x) for x in t[3:]]
                kind = OpKind(t[1])
                if kind == OpKind.BIT_NOT:
                    args = args[:1]
                result = evaluate(kind, args)
                if isinstance(result, bool):
                    result = 1.0 if result else 0.0
                self.set(t[2], result)
            case "jump":
                target = int(t[1])
                if t[2] == "always" or evaluate(OpKind(t[2]), [v(t[3]), v(t[4])]):
                    self.counter = target
            case "print":
                self.printed.append(show(v(t[1])))
            case "end":
                return "end"
            case "stop":
                return "stop"
            case "read":
                self.set(t[1], self.read(t[2], v(t[3])))
            case "write":
                self.write(v(t[1]), t[2], v(t[3]))
            case "lookup":
                names = self.content.get(t[1], ())
                k = math.trunc(_num(v(t[3])))
                self.set(t[2], f"@{names[k]}" if 0 <= k < len(names) else None)
            case "sensor":
                assert t[3] == "@name", t
                c = v(t[2])
                self.set(t[1], c[1:] if isinstance(c, str) else None)
            case "draw":
                pass  # declares its operands; nothing is drawn here
            case _:
                raise AssertionError(f"the emulator can't run {' '.join(t)!r}")
        return None

    def read(self, target: str, address: object) -> object:
        if target == "@this":
            if isinstance(address, str) and address in self.exists:
                return self.variables.get(address)
            return None
        cells = self.block(target)
        k = math.trunc(_num(address))
        return cells[k] if 0 <= k < len(cells) else 0.0

    def write(self, value: object, target: str, address: object) -> None:
        if target == "@this":
            if isinstance(address, str) and address in self.exists:
                self.variables[address] = value
            return
        cells = self.block(target)
        k = math.trunc(_num(address))
        if 0 <= k < len(cells):
            cells[k] = value if value is None and self.keeps_null else _num(value)


def emulate(text: str, steps: int = 2_000_000, runs: int = 1, **options) -> Outcome:
    """Run ``text`` from line 0 until it ends ``runs`` times, stops or times
    out."""
    return Emulator(text, **options).run(steps, runs)
