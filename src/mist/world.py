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
from mist.ir.interp import _num, show, team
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
    TEAM: 1.0,  # its id: @sharded (BuildingComp.sense)
    STR: None,  # a name: null but for a player's unit (MINDUSTRY.md W3)
}


_OF_CONTENT = {
    "@color",
    "@health",
    "@maxHealth",
    "@armor",
    "@solid",
    "@size",
    "@itemCapacity",
    "@liquidCapacity",
    "@powerCapacity",
    "@range",
    "@flying",
    "@speed",
    "@payloadCapacity",
}
"""What the game also senses of an item, liquid, block or unit type. Mist
senses only buildings and units, so these values aren't kept."""

_TEAM_IDS = {team(float(k)): float(k) for k in range(256)}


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


_KEYWORDS: dict[str, tuple[int, ...]] = {
    "op": (1,),
    "jump": (1, 2),
    "select": (2,),
    "lookup": (1,),
    "draw": (1,),
    "control": (1,),
    "ucontrol": (1,),
    "radar": (1, 2, 3, 4),
    "uradar": (1, 2, 3, 4, 5),
    "ulocate": (1, 2),
}
"""Where each instruction takes a keyword (or a line number), or, for
``uradar``, a building it never reads (``LStatements``)."""


def operands(t: list[str]) -> list[str]:
    """The operands of an instruction, given as tokens: what the game reads
    as a variable or a constant, so that a name there declares a variable
    (DOCS §5.5). A keyword doesn't: ``battery`` in ``ulocate building
    battery …`` is no variable."""
    keywords = _KEYWORDS.get(t[0], ())
    return [x for k, x in enumerate(t[1:], 1) if k not in keywords]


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
        self.links = 16
        """How many blocks are linked: ``getlink`` past them is ``null``."""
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

    def target(self, token: str, get: Get) -> str | None:
        """The block a ``read`` or ``write`` reaches: the building its target
        holds, ``None`` if it holds none (``LExecutor.ReadI``)."""
        return block_name(get(token))

    def read(self, block: str, address: object) -> object:
        if self.is_processor(block):
            # A number gives what it links, which isn't modelled.
            named = isinstance(address, str)
            return self.processors.get(block, {}).get(str(address)) if named else None
        cells = self.cells(block)
        k = math.trunc(_num(address))
        return cells[k] if 0 <= k < len(cells) else None

    def write(self, value: object, block: str, address: object) -> None:
        if self.is_processor(block):
            if isinstance(address, str):  # only variables can be written
                self.processors.setdefault(block, {})[address] = value
            return
        cells = self.cells(block)
        k = math.trunc(_num(address))
        if 0 <= k < len(cells):
            # Memory that keeps null keeps every value (STORAGE.md §8.4).
            assert self.keeps_object or not isinstance(value, str), value
            cells[k] = value if self.keeps_object else _num(value)

    def is_processor(self, block: str) -> bool:
        return block in self.processors or block.startswith("processor")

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
                base = get(t[5])
                name = block_name(base) or base
                put(t[-1], None if base is None else f"<radar {name}>")
            case "ulocate":
                # With no unit, only `found` is set (LExecutor.ULocateI).
                put(t[7], 0.0 if self.bound is None else 1.0)
                if self.bound is not None:
                    put(t[5], 1.0)
                    put(t[6], 1.0)
                    # For ore, what is built on it: nothing here.
                    place = f"<{t[2] if t[1] == 'building' else t[1]}>"
                    put(t[8], None if t[1] == "ore" else place)
            case "sensor":
                thing = get(t[2])
                prop = t[3] if t[3].startswith("@") else get(t[3])
                assert isinstance(prop, str), prop
                if not isinstance(thing, str):
                    # Nothing to sense, null or a number, is dead
                    # (LExecutor.SenseI).
                    put(t[1], 1.0 if prop == "@dead" else None)
                elif thing[:1] not in ("@", "<"):
                    # A string has a length and nothing else.
                    sized = prop in ("@size", "@bufferSize")
                    put(t[1], float(len(thing)) if sized else None)
                elif prop == "@id" and thing in _TEAM_IDS:
                    put(t[1], _TEAM_IDS[thing])
                elif prop == "@id":
                    # What `lookup` doesn't know, such as @air: the game's
                    # table of ids starts as zeros (GlobalVars). The emulator
                    # finds the ids of the rest. Only content has one.
                    put(t[1], 0.0 if thing.startswith(("@", "<block ")) else None)
                elif thing.startswith("@"):
                    assert prop not in _OF_CONTENT, f"{prop} of content isn't modelled"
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
                k = math.trunc(_num(get(t[2])))
                put(t[1], f"<link{k}>" if 0 <= k < self.links else None)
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
                block = self.target(t[2], get)
                put(t[1], None if block is None else self.read(block, get(t[3])))
            case "write":
                block = self.target(t[2], get)
                if block is not None:
                    self.write(get(t[1]), block, get(t[3]))
            case _:
                return False
        return True
