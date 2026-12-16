"""A stand-in for the game world, shared by the reference interpreter and the
MLOG emulator (MINDUSTRY.md §5.1).

It runs the MLOG instructions that touch the world, given as tokens. An
instruction that changes the world is logged, with the values of its
operands; one that reads it gives a stand-in made from its operands. Memory
blocks hold numbers, or any value with ``keeps_object``, and processors hold
variables by name.
"""

from __future__ import annotations

import math
from collections.abc import Callable, MutableMapping

from mist.instructions.draw.model import (
    Draw,
    Draw0,
    Draw1,
    Draw2,
    Draw3,
    Draw4,
    Draw5,
    Draw6,
)
from mist.ir.interp import _num, show
from mist.semantics.mindustry import PROPERTIES
from mist.semantics.types import BOOL, ITEM, NUMBER, STR, TEAM

type Get = Callable[[str], object]
type Put = Callable[[str, object], None]


def _draw_operands() -> dict[str, int]:
    bases: tuple[type[Draw], ...] = (Draw0, Draw1, Draw2, Draw3, Draw4, Draw5, Draw6)
    found: dict[str, int] = {}
    for n, base in enumerate(bases):
        kinds: list[type[Draw]] = base.__subclasses__()
        for kind in kinds:
            found[kind.keyword] = n
    return found


_DRAW_OPERANDS = _draw_operands()
"""How many operands each ``draw`` reads: the game ignores the rest, which
only name variables (CODEGEN.md G16)."""

_STAND_INS: dict[object, object] = {
    NUMBER: 1.0,
    BOOL: 1.0,
    ITEM: "@copper",
    TEAM: "@sharded",
    STR: "name",
}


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


def block_name(x: object) -> str | None:
    """The block a building value stands for: ``"<cell1>"`` is ``cell1``."""
    if isinstance(x, str) and x.startswith("<") and x.endswith(">"):
        return x[1:-1]
    return None


def capacity(block: str) -> int:
    return 512 if block.startswith("bank") else 64


class World:
    def __init__(self, keeps_object: bool = False):
        self.bound: object = "<unit>"
        """The unit bound to the processor: ``@unit``."""
        self.log: list[str] = []
        self.memory: dict[str, list[object]] = {}
        self.processors: dict[str, MutableMapping[str, object]] = {}
        """Other processors' variables, by block name: a dictionary, or an
        emulated processor's own (``mist.codegen.emulate.run_linked``)."""
        self.keeps_object = keeps_object
        self.units_exist = True
        """When off, ``ubind`` of a unit type binds ``null``, as when no unit
        of that type exists (``LExecutor.UnitBindI``)."""
        self.block: str | None = None
        """When set, such as ``"@conveyor"``, every building is that block,
        unless a ``build`` replaced it: so tests take a program's paths for
        one kind of block."""
        self.built: dict[tuple[str, str], object] = {}
        """Blocks built, by position, while ``block`` is set."""
        self._wait: tuple[int, float] | None = None
        """The log index and total seconds of the last ``wait``."""

    def type_of(self, thing: object) -> object:
        """``sensor @type``: a stand-in's name without its number, or
        ``block`` for a building."""
        name = str(thing).strip("<>")
        if name.startswith("building "):
            _, x, y = name.split()
            return self.block_at(x, y)
        if self.block is not None and thing != self.bound:
            return self.block
        return "@" + name.rstrip("0123456789")

    def block_at(self, x: str, y: str) -> object:
        default = self.block if self.block is not None else f"<block {x} {y}>"
        return self.built.get((x, y), default)

    def cells(self, block: str) -> list[object]:
        if block not in self.memory:
            self.memory[block] = [0.0] * capacity(block)
        return self.memory[block]

    def target(self, token: str, get: Get) -> str:
        """The block a ``read``/``write`` target names: a variable holding a
        building, or the block's own name."""
        return block_name(get(token)) or token

    def read(self, block: str, address: object) -> object:
        if isinstance(address, str):
            return self.processors.get(block, {}).get(address)
        cells = self.cells(block)
        k = math.trunc(_num(address))
        return cells[k] if 0 <= k < len(cells) else 0.0

    def write(self, value: object, block: str, address: object) -> None:
        if isinstance(address, str):
            self.processors.setdefault(block, {})[address] = value
            return
        cells = self.cells(block)
        k = math.trunc(_num(address))
        if 0 <= k < len(cells):
            # Memory that keeps null keeps every value (STORAGE.md §8.4).
            cells[k] = value if self.keeps_object else _num(value)

    def logged(self, *parts: object) -> None:
        self.log.append(" ".join(str(p) for p in parts))

    def waited(self, seconds: float) -> None:
        """Log a ``wait``. Waits with nothing logged between them are one
        wait of their total, a time of 0 or less counting as 0: merging them
        changes the time waited by less than a tick each (CODEGEN.md G10)."""
        seconds = max(seconds, 0.0)
        if self._wait is not None and self._wait[0] == len(self.log) - 1:
            seconds += self._wait[1]
            self.log[-1] = f"wait {show(seconds)}"
        else:
            self.logged("wait", show(seconds))
        self._wait = (len(self.log) - 1, seconds)

    def execute(self, t: list[str], get: Get, put: Put) -> bool:
        """Run one instruction that touches the world. Returns whether it
        was one."""

        def values(tokens: list[str]) -> list[str]:
            return [show(get(x)) for x in tokens]

        match t[0]:
            case "ubind":
                x = get(t[1])
                if isinstance(x, str) and x.startswith("@"):
                    # The next unit of that type, if there is one.
                    x = f"<{x[1:]}>" if self.units_exist else None
                self.bound = x
            case "ucontrol" if t[1] == "getBlock":
                # The block at a position: a stand-in made from it.
                if self.bound is not None:
                    x, y = values(t[2:4])
                    put(t[4], self.block_at(x, y))
                    put(t[5], f"<building {x} {y}>")
                    put(t[6], "@stone")
            case "ucontrol" if t[1] == "within":
                # With no unit, MLOG leaves the result as it was; code
                # generation sets it to 0 first (MINDUSTRY.md §5.4).
                if self.bound is not None:
                    put(t[5], 1.0)
            case "ucontrol":
                self.logged("ucontrol", t[1], show(self.bound), *values(t[2:]))
                if (
                    t[1] == "build"
                    and self.bound is not None
                    and self.block is not None
                ):
                    x, y = values(t[2:4])
                    self.built[(x, y)] = get(t[4])
            case "uradar":
                found = None if self.bound is None else f"<uradar {show(self.bound)}>"
                put(t[-1], found)
            case "radar":
                put(t[-1], f"<radar {self.target(t[5], get)}>")
            case "ulocate":
                # With no unit, only `found` is set (LExecutor.ULocateI).
                put(t[7], 0.0 if self.bound is None else 1.0)
                if self.bound is not None:
                    put(t[5], 1.0)
                    put(t[6], 1.0)
                    if t[1] != "ore":
                        put(t[8], f"<{t[2] if t[1] == 'building' else t[1]}>")
            case "sensor":
                thing = get(t[2])
                prop = t[3] if t[3].startswith("@") else get(t[3])
                assert isinstance(prop, str), prop
                if thing is None:
                    # Nothing to sense is dead (LExecutor.SenseI).
                    put(t[1], 1.0 if prop == "@dead" else None)
                elif isinstance(thing, str) and thing.startswith("@"):
                    # Content: only its name (SEMANTICS.md).
                    put(t[1], thing[1:] if prop == "@name" else None)
                elif prop == "@dead":
                    put(t[1], 0.0)  # what exists is alive
                elif prop == "@type":
                    put(t[1], self.type_of(thing))
                elif prop[1:] in PROPERTIES:
                    put(t[1], _STAND_INS[PROPERTIES[prop[1:]]])
                else:
                    put(t[1], 1.0)  # an amount of an item or liquid
            case "getlink":
                put(t[1], f"<link{math.trunc(_num(get(t[2])))}>")
            case "control":
                self.logged("control", t[1], *values(t[2:]))
            case "wait":
                self.waited(_num(get(t[1])))
            case "printflush" | "drawflush":
                self.logged(t[0], *values(t[1:]))
            case "draw":
                t = t[: 2 + _DRAW_OPERANDS.get(t[1], len(t))]
                operands = [get(x) for x in t[2:]]
                # A triangle with every corner at 0 draws nothing: so are the
                # declarations (CODEGEN.md G6).
                if t[1] == "triangle" and all(x is None or x == 0 for x in operands):
                    return True
                self.logged("draw", t[1], *values(t[2:]))
            case "read":
                put(t[1], self.read(self.target(t[2], get), get(t[3])))
            case "write":
                self.write(get(t[1]), self.target(t[2], get), get(t[3]))
            case _:
                return False
        return True
