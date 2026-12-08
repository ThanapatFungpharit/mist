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

from mist.ir.interp import Outcome, _num, evaluate, mlog_text
from mist.ir.nodes import OpKind
from mist.world import World, tokens

_NUMBER = re.compile(r"-?\d+(\.\d+)?")
_BLOCK = re.compile(r"[a-z][a-zA-Z]*\d+")
"""A linked block's name. Generated variables start with ``_``."""
_STRING_ESCAPES = {"n": "\n", '"': '"', "\\": "\\"}


def _unescape(s: str) -> str:
    return re.sub(r"\\(.)", lambda m: _STRING_ESCAPES.get(m[1], m[1]), s[1:-1])


class Emulator:
    def __init__(
        self,
        text: str,
        content: dict[str, tuple[str, ...]] | None = None,
        builtins: dict[str, object] | None = None,
        keeps_null: bool = False,
        restarts_at_zero: bool = False,
        block: str | None = None,
    ):
        self.restarts_at_zero = restarts_at_zero
        """A jump to line 0 starts a new run (``Output.restarts_at_zero``)."""
        self.lines = [tokens(x) for x in text.splitlines() if x.strip()]
        self.content = content or {}
        self.builtins = builtins or {}
        self.keeps_null = keeps_null
        # A variable exists only if its name appears in the program (DOCS §5.5).
        self.exists = {t for line in self.lines for t in line[1:]}
        self.variables: dict[str, object] = {}
        self.world = World(keeps_null)
        self.world.block = block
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
            ending = self.execute(line)
            if ending == "end" and runs > 1:
                runs -= 1
                self.counter = 0
            elif ending:
                return Outcome(self.printed, ending, self.world.log)

    def execute(self, t: list[str]) -> str | None:
        v = self.value
        match t[0]:
            case "set":
                self.set(t[1], v(t[2]))
                if t[1] == "@counter" and self.counter == 0 and self.restarts_at_zero:
                    return "end"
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
                    if target == 0 and self.restarts_at_zero:
                        return "end"
            case "print":
                self.printed.append(mlog_text(v(t[1])))
            case "end":
                return "end"
            case "stop":
                return "stop"
            case "read" if t[2] == "@this":
                self.set(t[1], self.read_self(v(t[3])))
            case "write" if t[2] == "@this":
                self.write_self(v(t[1]), v(t[3]))
            case "lookup":
                names = self.content.get(t[1], ())
                k = math.trunc(_num(v(t[3])))
                self.set(t[2], f"@{names[k]}" if 0 <= k < len(names) else None)
            case _ if self.world.execute(t, v, self.set):
                pass
            case _:
                raise AssertionError(f"the emulator can't run {' '.join(t)!r}")
        return None

    def read_self(self, address: object) -> object:
        if isinstance(address, str) and address in self.exists:
            return self.variables.get(address)
        return None

    def write_self(self, value: object, address: object) -> None:
        if isinstance(address, str) and address in self.exists:
            self.variables[address] = value


def emulate(text: str, steps: int = 2_000_000, runs: int = 1, **options) -> Outcome:
    """Run ``text`` from line 0 until it ends ``runs`` times, stops or times
    out."""
    return Emulator(text, **options).run(steps, runs)
