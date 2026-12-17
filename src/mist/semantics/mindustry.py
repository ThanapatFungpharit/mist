"""The Mindustry operations Mist offers (MINDUSTRY.md): one table, read by the
checker, lowering, the interpreter and code generation.

Each operation says how to build its MLOG instructions from the instruction
layer (``mist.instructions``), given its destinations and operands: the
receiver first, then the arguments. An enum argument is given as its
variant's name, which the builder turns into MLOG's keyword.
"""

from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass
from typing import Any

from mist.instructions import draw, flow, memory
from mist.instructions.block import (
    ControlConfig,
    ControlEnabled,
    ControlShoot,
    ControlShootP,
    GetLink,
    PrintFlush,
    Radar,
    Sensor,
)
from mist.instructions.block.model import RadarSort, RadarTarget
from mist.instructions.common import Instruction
from mist.instructions.operands import UNIT as UNIT_VAR
from mist.instructions.operands import Var
from mist.instructions.set import Set
from mist.instructions.unit import instructions as unit
from mist.instructions.unit.model import BlockFlag
from mist.semantics.types import (
    BLOCK,
    BOOL,
    BUILDING,
    ITEM,
    NUMBER,
    STR,
    TEAM,
    UNIT,
    UNIT_REF,
    UNIT_TYPE,
    EnumType,
    Prim,
    StructType,
    Type,
)

PROPERTY = Prim("Property")
"""The type of ``@health`` and the other properties ``sensor`` reads."""

SPOT = StructType("Spot")
BUILTIN_STRUCTS: dict[str, dict[str, Type]] = {
    "Spot": {"found": BOOL, "x": NUMBER, "y": NUMBER},
}
"""Predeclared structs: ``Spot`` is what ``locate_building``, ``locate_ore`` and
``locate_damaged`` find (MINDUSTRY.md §2.2)."""

UNIT_FILTER = EnumType("UnitFilter")
PICK = EnumType("Pick")
BLOCK_GROUP = EnumType("BlockGroup")

PICKS: dict[str, tuple[RadarSort, int]] = {
    "Nearest": (RadarSort.DISTANCE, 1),
    "Farthest": (RadarSort.DISTANCE, 0),
    "HighestHealth": (RadarSort.HEALTH, 1),
    "LowestHealth": (RadarSort.HEALTH, 0),
    "HighestShield": (RadarSort.SHIELD, 1),
    "LowestShield": (RadarSort.SHIELD, 0),
    "HighestArmor": (RadarSort.ARMOR, 1),
    "LowestArmor": (RadarSort.ARMOR, 0),
    "HighestMaxHealth": (RadarSort.MAX_HEALTH, 1),
    "LowestMaxHealth": (RadarSort.MAX_HEALTH, 0),
}
"""Which unit a radar picks, as MLOG's sort and order. The game sorts by the
*negated* distance, so order 1 is the nearest unit but the highest health
(MINDUSTRY.md W4)."""

BUILTIN_ENUMS: dict[str, tuple[str, ...]] = {
    "UnitFilter": (
        "Any",
        "Enemy",
        "Ally",
        "Player",
        "Attacker",
        "Flying",
        "Boss",
        "Ground",
    ),
    "Pick": tuple(PICKS),
    "BlockGroup": (
        "Core",
        "Storage",
        "Generator",
        "Turret",
        "Factory",
        "Repair",
        "Battery",
        "Reactor",
    ),
}
"""Predeclared enums (MINDUSTRY.md W4)."""

_NUMBERS = [
    "totalItems",
    "totalLiquids",
    "totalPower",
    "itemCapacity",
    "liquidCapacity",
    "powerCapacity",
    "powerNetStored",
    "powerNetCapacity",
    "powerNetIn",
    "powerNetOut",
    "ammo",
    "ammoCapacity",
    "health",
    "maxHealth",
    "heat",
    "efficiency",
    "progress",
    "timescale",
    "rotation",
    "x",
    "y",
    "shootX",
    "shootY",
    "size",
    "range",
    "mineX",
    "mineY",
    "flag",
    "speed",
    "payloadCount",
]
_BOOLS = ["dead", "shooting", "boosting", "mining", "enabled", "controlled"]

PROPERTIES: dict[str, Type] = {
    **dict.fromkeys(_NUMBERS, NUMBER),
    **dict.fromkeys(_BOOLS, BOOL),
    "firstItem": ITEM,
    "team": TEAM,
    "name": STR,
}
"""What ``sensor`` gives for each property (MINDUSTRY.md W3)."""

TEAMS = ("derelict", "sharded", "crux", "malis", "green", "blue")
"""The teams with a constant, by id (``Team.baseTeams``)."""

TEAM_OF = "team"
"""The IR operation that turns the team id ``sensor @team`` gives into the
``Team``, and ``null`` into ``null``: ``t = mindustry team(n)``, ``pure``
(MINDUSTRY.md W3)."""


MATH_FUNCTIONS: dict[str, int] = {
    **dict.fromkeys(("min", "max", "angle", "hypot", "div_floor"), 2),
    **dict.fromkeys(
        (
            "abs",
            "floor",
            "ceil",
            "sqrt",
            "sin",
            "cos",
            "tan",
            "asin",
            "acos",
            "atan",
            "log",
            "log10",
        ),
        1,
    ),
}
"""Math functions and how many numbers each takes: MLOG's ``op`` of the
same name, but for ``MATH_OPS``; angles in degrees (SEMANTICS.md S18)."""

MATH_OPS = {"hypot": "len", "div_floor": "idiv"}
"""MLOG's ``op`` for the math functions whose name differs from it."""


EXPORT_READ = "export.read"
EXPORT_WRITE = "export.write"
"""The IR operations on an exported variable, named by a string constant:
``v = mindustry export.read("job")`` and ``mindustry export.write("job", v)``
(MINDUSTRY.md W6). Code generation writes them as ``set``s of the variable
itself."""


def keyword(variant: str) -> str:
    """MLOG's keyword for a built-in enum variant: ``MaxHealth`` is
    ``maxHealth``."""
    return variant[0].lower() + variant[1:]


type Build = Callable[[list[Var], list[Any]], list[Instruction]]
"""Builds an operation's instructions from its result and temporary variables
and its operands: MLOG operands, or keywords for enum values."""


@dataclass(frozen=True)
class Operation:
    name: str
    """The IR name: ``Building.sensor``, ``Unit.move``, ``ubind``."""
    receiver: Type | None
    params: tuple[tuple[str, Type], ...]
    returns: Type
    writes: bool
    """Whether it changes the world (MINDUSTRY.md §5); otherwise it reads."""
    build: Build
    """Instructions from destinations and operands (receiver first)."""
    temps: int = 0
    """Destinations beyond the result, which nothing reads."""
    binds: bool = False
    """A unit method: binds its receiver first (MINDUSTRY.md W5)."""
    starts: bool = False
    """Whether the result is set before the operands are read, since with no
    unit MLOG leaves it as it was: it can't share a name with an operand
    (MINDUSTRY.md §5.4)."""

    @property
    def method(self) -> str:
        return self.name.split(".")[-1]


def _op(
    name: str,
    receiver: Type | None,
    params: str,
    returns: Type,
    writes: bool,
    build: Build,
    temps: int = 0,
    starts: bool = False,
) -> Operation:
    types = {
        "n": NUMBER,
        "b": BOOL,
        "s": STR,
        "u": UNIT_REF,
        "B": BUILDING,
        "k": BLOCK,
        "i": ITEM,
        "t": UNIT_TYPE,
        "F": UNIT_FILTER,
        "P": PICK,
        "G": BLOCK_GROUP,
    }
    parsed = tuple(
        (p.split(":")[0], types[p.split(":")[1]]) for p in params.split() if p
    )
    return Operation(
        name,
        receiver,
        parsed,
        returns,
        writes,
        build,
        temps,
        binds=receiver == UNIT_REF and name != "Unit.sensor",
        starts=starts,
    )


def _radar_args(
    o: list[Any],
) -> tuple[RadarTarget, RadarTarget, RadarTarget, RadarSort, int]:
    return (
        RadarTarget(keyword(o[0])),
        RadarTarget(keyword(o[1])),
        RadarTarget(keyword(o[2])),
        *PICKS[o[3]],
    )


_B, _U = BUILDING, UNIT_REF

_TABLE = [
    # Buildings (MINDUSTRY.md §2.1).
    _op(
        "Building.sensor",
        _B,
        "p:n",
        NUMBER,
        False,
        lambda d, o: [Sensor(d[0], o[0], o[1])],
    ),
    _op("Building.print_flush", _B, "", UNIT, True, lambda d, o: [PrintFlush(o[0])]),
    _op("Building.draw_flush", _B, "", UNIT, True, lambda d, o: [draw.DrawFlush(o[0])]),
    _op(
        "Building.set_enabled",
        _B,
        "on:b",
        UNIT,
        True,
        lambda d, o: [ControlEnabled(o[0], o[1])],
    ),
    _op(
        "Building.aim",
        _B,
        "x:n y:n fire:b",
        UNIT,
        True,
        lambda d, o: [ControlShoot(o[0], o[1], o[2], o[3])],
    ),
    _op(
        "Building.aim_unit",
        _B,
        "unit:u fire:b",
        UNIT,
        True,
        lambda d, o: [ControlShootP(o[0], o[1], o[2])],
    ),
    _op(
        "Building.configure",
        _B,
        "item:i",
        UNIT,
        True,
        lambda d, o: [ControlConfig(o[0], o[1])],
    ),
    _op(
        "Building.read",
        _B,
        "i:n",
        NUMBER,
        False,
        lambda d, o: [memory.Read(d[0], o[0], o[1])],
    ),
    _op(
        "Building.write",
        _B,
        "i:n v:n",
        UNIT,
        True,
        lambda d, o: [memory.Write(o[2], o[0], o[1])],
    ),
    _op(
        "Building.read_var",
        _B,
        "name:s",
        NUMBER,
        False,
        lambda d, o: [memory.Read(d[0], o[0], o[1])],
    ),
    _op(
        "Building.write_var",
        _B,
        "name:s v:n",
        UNIT,
        True,
        lambda d, o: [memory.Write(o[2], o[0], o[1])],
    ),
    _op(
        "Building.radar",
        _B,
        "filter1:F filter2:F filter3:F pick:P",
        UNIT_REF,
        False,
        lambda d, o: [Radar(d[0], o[0], *_radar_args(o[1:]))],
    ),
    # Units (§2.2). Each but `sensor` binds its unit first (W5).
    _op(
        "Unit.sensor", _U, "p:n", NUMBER, False, lambda d, o: [Sensor(d[0], o[0], o[1])]
    ),
    _op("Unit.move", _U, "x:n y:n", UNIT, True, lambda d, o: [unit.Move(o[1], o[2])]),
    _op(
        "Unit.approach",
        _U,
        "x:n y:n radius:n",
        UNIT,
        True,
        lambda d, o: [unit.Approach(o[1], o[2], o[3])],
    ),
    _op(
        "Unit.pathfind",
        _U,
        "x:n y:n",
        UNIT,
        True,
        lambda d, o: [unit.Pathfind(o[1], o[2])],
    ),
    _op("Unit.stop", _U, "", UNIT, True, lambda d, o: [unit.Stop()]),
    _op("Unit.idle", _U, "", UNIT, True, lambda d, o: [unit.Idle()]),
    _op("Unit.boost", _U, "on:b", UNIT, True, lambda d, o: [unit.Boost(o[1])]),
    _op(
        "Unit.aim",
        _U,
        "x:n y:n fire:b",
        UNIT,
        True,
        lambda d, o: [unit.Target(o[1], o[2], o[3])],
    ),
    _op(
        "Unit.aim_unit",
        _U,
        "unit:u fire:b",
        UNIT,
        True,
        lambda d, o: [unit.TargetP(o[1], o[2])],
    ),
    _op(
        "Unit.drop_item",
        _U,
        "to:B amount:n",
        UNIT,
        True,
        lambda d, o: [unit.ItemDrop(o[1], o[2])],
    ),
    _op(
        "Unit.take_item",
        _U,
        "source:B item:i amount:n",
        UNIT,
        True,
        lambda d, o: [unit.ItemTake(o[1], o[2], o[3])],
    ),
    _op(
        "Unit.locate_ore",
        _U,
        "ore:i",
        SPOT,
        True,
        lambda d, o: [unit.ULocateOre(o[1], d[1], d[2], d[0], d[3])],
        temps=1,
    ),
    _op(
        "Unit.locate_damaged",
        _U,
        "",
        SPOT,
        True,
        lambda d, o: [unit.ULocateDamaged(d[1], d[2], d[0], d[3])],
        temps=1,
    ),
    # With no unit bound, `getBlock` leaves its results unchanged, and the
    # unit may have died since its `ubind`: they start at null.
    _op(
        "Unit.get_block",
        _U,
        "x:n y:n",
        BLOCK,
        True,
        lambda d, o: [Set(d[0], None), unit.GetBlock(o[1], o[2], d[0], d[1], d[2])],
        temps=2,
        starts=True,
    ),
    _op(
        "Unit.get_building",
        _U,
        "x:n y:n",
        BUILDING,
        True,
        lambda d, o: [Set(d[0], None), unit.GetBlock(o[1], o[2], d[1], d[0], d[2])],
        temps=2,
        starts=True,
    ),
    _op(
        "Unit.build",
        _U,
        "x:n y:n block:k rotation:n",
        UNIT,
        True,
        lambda d, o: [unit.Build(o[1], o[2], o[3], o[4], 0)],
    ),
    _op("Unit.drop_payload", _U, "", UNIT, True, lambda d, o: [unit.PayDrop()]),
    _op("Unit.take_unit", _U, "", UNIT, True, lambda d, o: [unit.PayTake(1)]),
    _op("Unit.take_building", _U, "", UNIT, True, lambda d, o: [unit.PayTake(0)]),
    _op("Unit.mine", _U, "x:n y:n", UNIT, True, lambda d, o: [unit.Mine(o[1], o[2])]),
    _op("Unit.set_flag", _U, "v:n", UNIT, True, lambda d, o: [unit.Flag(o[1])]),
    _op("Unit.unbind", _U, "", UNIT, True, lambda d, o: [unit.Unbind()]),
    # With no unit bound, `within` leaves its result unchanged: it starts
    # at 0 so that it reads false. The result is 0 or 1, a bool as is.
    _op(
        "Unit.within",
        _U,
        "x:n y:n radius:n",
        BOOL,
        True,
        lambda d, o: [Set(d[0], 0), unit.Within(o[1], o[2], o[3], d[0])],
        starts=True,
    ),
    _op(
        "Unit.radar",
        _U,
        "filter1:F filter2:F filter3:F pick:P",
        UNIT_REF,
        True,
        lambda d, o: [unit.URadar(d[0], *_radar_args(o[1:]))],
    ),
    # `ulocate` gives the position at any distance, but the building only
    # near by, so the building goes to a temporary.
    _op(
        "Unit.locate_building",
        _U,
        "group:G enemy:b",
        SPOT,
        True,
        lambda d, o: [
            unit.ULocateBuilding(BlockFlag(keyword(o[1])), o[2], d[1], d[2], d[0], d[3])
        ],
        temps=1,
    ),
    # Functions (§2.3).
    _op(
        "ubind",
        None,
        "type:t",
        UNIT_REF,
        True,
        lambda d, o: [unit.UBind(o[0]), Set(d[0], UNIT_VAR)],
    ),
    _op("get_link", None, "i:n", BUILDING, False, lambda d, o: [GetLink(d[0], o[0])]),
    _op("wait", None, "seconds:n", UNIT, True, lambda d, o: [flow.Wait(o[0])]),
    _op("draw_clear", None, "r:n g:n b:n", UNIT, True, lambda d, o: [draw.Clear(*o)]),
    _op(
        "draw_color", None, "r:n g:n b:n a:n", UNIT, True, lambda d, o: [draw.Color(*o)]
    ),
    _op("draw_stroke", None, "width:n", UNIT, True, lambda d, o: [draw.Stroke(*o)]),
    _op(
        "draw_line", None, "x:n y:n x2:n y2:n", UNIT, True, lambda d, o: [draw.Line(*o)]
    ),
    _op("draw_rect", None, "x:n y:n w:n h:n", UNIT, True, lambda d, o: [draw.Rect(*o)]),
    _op(
        "draw_rect_outline",
        None,
        "x:n y:n w:n h:n",
        UNIT,
        True,
        lambda d, o: [draw.LineRect(*o)],
    ),
    _op(
        "draw_poly",
        None,
        "x:n y:n sides:n radius:n angle:n",
        UNIT,
        True,
        lambda d, o: [draw.Poly(*o)],
    ),
    _op(
        "draw_triangle",
        None,
        "x:n y:n x2:n y2:n x3:n y3:n",
        UNIT,
        True,
        lambda d, o: [draw.Triangle(*o)],
    ),
]

OPERATIONS: dict[str, Operation] = {op.name: op for op in _TABLE}
METHODS: dict[tuple[Type, str], Operation] = {
    (op.receiver, op.method): op for op in _TABLE if op.receiver is not None
}
FUNCTIONS: dict[str, Operation] = {
    op.name: op for op in _TABLE if op.receiver is None and op.name != "ubind"
}
"""Operations called as functions. ``ubind`` is a block (MINDUSTRY.md W5)."""

_RENAMED: dict[tuple[Type | None, str], str] = {
    (BUILDING, "printflush"): "'print_flush'",
    (BUILDING, "drawflush"): "'draw_flush'",
    (BUILDING, "enable"): "'set_enabled'",
    (BUILDING, "shoot"): "'aim'",
    (BUILDING, "shoot_at"): "'aim_unit'",
    (UNIT_REF, "target"): "'aim'",
    (UNIT_REF, "target_unit"): "'aim_unit'",
    (UNIT_REF, "item_drop"): "'drop_item'",
    (UNIT_REF, "item_take"): "'take_item'",
    (UNIT_REF, "pay_drop"): "'drop_payload'",
    (UNIT_REF, "pay_take"): "'take_unit' or 'take_building'",
    (UNIT_REF, "flag"): "'set_flag'",
    (None, "getlink"): "'get_link'",
    (None, "draw_line_rect"): "'draw_rect_outline'",
    (None, "idiv"): "'div_floor'",
    (None, "len"): "'hypot'",
    (None, "Target"): "'UnitFilter'",
    (None, "Sort"): "'Pick', which gives the order too",
    (None, "Group"): "'BlockGroup'",
}
"""What each operation, function and enum that was renamed is called now, by
the receiver it had (MINDUSTRY.md W8)."""


def renamed(name: str, receiver: Type | None = None) -> str:
    """The end of the error for an unknown ``name``: its new name, if it is
    an old one."""
    new = _RENAMED.get((receiver, name))
    return "" if new is None else f"; it is now {new}"
