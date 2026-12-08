from mist.instructions.block.model import RadarSort, RadarTarget
from mist.instructions.common import Instruction
from mist.instructions.operands import (
    Dest,
    Item,
    Mlog,
    Value,
    serialize,
    serialize_dest,
    serialize_keyword,
)
from mist.instructions.unit.model import BlockFlag, UControl


class UBind(Instruction):
    """Bind the next unit of a type to ``@unit``: ``ubind @poly``.

    Each call cycles to the next unit of that type. Passing a unit
    reference binds that unit. A processor has one ``@unit`` (DOCS.md §6.4).
    """

    __slots__ = ("unit_type",)

    def __init__(self, unit_type: Value):
        serialize(unit_type)
        self.unit_type = unit_type

    def to_mlog(self) -> Mlog:
        return f"ubind {serialize(self.unit_type)}"


class Idle(UControl):
    """Stop moving but keep building/mining. The default state."""

    __slots__ = ()
    keyword = "idle"


class Stop(UControl):
    """Stop moving, mining and building."""

    __slots__ = ()
    keyword = "stop"


class Move(UControl):
    """Move to a position."""

    __slots__ = inputs = ("x", "y")
    keyword = "move"

    def __init__(self, x: Value, y: Value):
        self._assign((x, y))


class Approach(UControl):
    """Move to within a radius of a position."""

    __slots__ = inputs = ("x", "y", "radius")
    keyword = "approach"

    def __init__(self, x: Value, y: Value, radius: Value):
        self._assign((x, y, radius))


class Pathfind(UControl):
    """Pathfind to a position."""

    __slots__ = inputs = ("x", "y")
    keyword = "pathfind"

    def __init__(self, x: Value, y: Value):
        self._assign((x, y))


class AutoPathfind(UControl):
    """Pathfind to the nearest enemy core or drop point."""

    __slots__ = ()
    keyword = "autoPathfind"


class Boost(UControl):
    """Start or stop boosting (mechs that can hover)."""

    __slots__ = inputs = ("enable",)
    keyword = "boost"

    def __init__(self, enable: Value):
        self._assign((enable,))


class Target(UControl):
    """Shoot at a position."""

    __slots__ = inputs = ("x", "y", "shoot")
    keyword = "target"

    def __init__(self, x: Value, y: Value, shoot: Value):
        self._assign((x, y, shoot))


class TargetP(UControl):
    """Shoot at a unit or building with velocity prediction."""

    __slots__ = inputs = ("target", "shoot")
    keyword = "targetp"

    def __init__(self, target: Value, shoot: Value):
        self._assign((target, shoot))


class ItemDrop(UControl):
    """Drop held items into a building (``@air`` drops them on the ground)."""

    __slots__ = inputs = ("to", "amount")
    keyword = "itemDrop"

    def __init__(self, to: Value, amount: Value):
        self._assign((to, amount))


class ItemTake(UControl):
    """Take an item from a building."""

    __slots__ = inputs = ("source", "item", "amount")
    keyword = "itemTake"

    def __init__(self, source: Value, item: Value, amount: Value):
        self._assign((source, item, amount))


class PayDrop(UControl):
    """Drop the current payload."""

    __slots__ = ()
    keyword = "payDrop"


class PayTake(UControl):
    """Pick up a payload at the unit's position."""

    __slots__ = inputs = ("take_units",)
    keyword = "payTake"

    def __init__(self, take_units: Value):
        self._assign((take_units,))


class PayEnter(UControl):
    """Enter or land on the payload block the unit is over."""

    __slots__ = ()
    keyword = "payEnter"


class Mine(UControl):
    """Mine ore at a position."""

    __slots__ = inputs = ("x", "y")
    keyword = "mine"

    def __init__(self, x: Value, y: Value):
        self._assign((x, y))


class Flag(UControl):
    """Set the unit's numeric flag."""

    __slots__ = inputs = ("value",)
    keyword = "flag"

    def __init__(self, value: Value):
        self._assign((value,))


class Build(UControl):
    """Build a block at a position."""

    __slots__ = inputs = ("x", "y", "block", "rotation", "config")
    keyword = "build"

    def __init__(
        self, x: Value, y: Value, block: Value, rotation: Value, config: Value
    ):
        self._assign((x, y, block, rotation, config))


class GetBlock(UControl):
    """Read the block type, building and floor at a position."""

    __slots__ = ("block_type", "building", "floor", "x", "y")
    inputs = ("x", "y")
    outputs = ("block_type", "building", "floor")
    keyword = "getBlock"

    def __init__(
        self, x: Value, y: Value, block_type: Dest, building: Dest, floor: Dest
    ):
        self._assign((x, y), (block_type, building, floor))


class Within(UControl):
    """Check whether the unit is within a radius of a position."""

    __slots__ = ("radius", "result", "x", "y")
    inputs = ("x", "y", "radius")
    outputs = ("result",)
    keyword = "within"

    def __init__(self, x: Value, y: Value, radius: Value, result: Dest):
        self._assign((x, y, radius), (result,))


class Unbind(UControl):
    """Release the unit from logic control."""

    __slots__ = ()
    keyword = "unbind"


class URadar(Instruction):
    """Find a unit near the bound unit.

    ``uradar enemy any any distance 0 1 result``
    """

    __slots__ = ("dest", "order", "sort", "targets")

    def __init__(
        self,
        dest: Dest,
        target1: RadarTarget = RadarTarget.ENEMY,
        target2: RadarTarget = RadarTarget.ANY,
        target3: RadarTarget = RadarTarget.ANY,
        sort: RadarSort = RadarSort.DISTANCE,
        order: Value = 1,
    ):
        serialize_dest(dest)
        self.targets = tuple(RadarTarget(t) for t in (target1, target2, target3))
        self.sort = RadarSort(sort)
        serialize(order)
        self.dest = dest
        self.order = order

    def to_mlog(self) -> Mlog:
        return " ".join(
            [
                "uradar",
                *map(serialize_keyword, self.targets),
                serialize_keyword(self.sort),
                "0",
                serialize(self.order),
                serialize_dest(self.dest),
            ]
        )


class _ULocate(Instruction):
    """``ulocate <find> <group> <enemy> <ore> outX outY found building``.

    MLOG always takes all slots; unused ones get the game's defaults.
    """

    __slots__ = ("building", "found", "out_x", "out_y")

    find: str
    _DEFAULT_ORE = Item("copper")

    def __init__(self, out_x: Dest, out_y: Dest, found: Dest, building: Dest | None):
        for dest in (out_x, out_y, found):
            serialize_dest(dest)
        if building is not None:
            serialize_dest(building)
        self.out_x, self.out_y, self.found, self.building = (
            out_x,
            out_y,
            found,
            building,
        )

    def _slots(self) -> tuple[str, str, str]:
        return (BlockFlag.CORE.value, "true", serialize(self._DEFAULT_ORE))

    def to_mlog(self) -> Mlog:
        building = (
            "building" if self.building is None else serialize_dest(self.building)
        )
        return " ".join(
            [
                "ulocate",
                self.find,
                *self._slots(),
                serialize_dest(self.out_x),
                serialize_dest(self.out_y),
                serialize_dest(self.found),
                building,
            ]
        )


class ULocateBuilding(_ULocate):
    """Locate the nearest building of a group: ``ulocate building core true @copper x y found b``."""

    __slots__ = ("enemy", "group")
    find = "building"

    def __init__(
        self,
        group: BlockFlag,
        enemy: Value,
        out_x: Dest,
        out_y: Dest,
        found: Dest,
        building: Dest,
    ):
        super().__init__(out_x, out_y, found, building)
        self.group = BlockFlag(group)
        serialize(enemy)
        self.enemy = enemy

    def _slots(self) -> tuple[str, str, str]:
        return (
            serialize_keyword(self.group),
            serialize(self.enemy),
            serialize(self._DEFAULT_ORE),
        )


class ULocateOre(_ULocate):
    """Locate the nearest ore of an item: ``ulocate ore core true @copper x y found building``."""

    __slots__ = ("ore",)
    find = "ore"

    def __init__(self, ore: Value, out_x: Dest, out_y: Dest, found: Dest):
        super().__init__(out_x, out_y, found, None)
        serialize(ore)
        self.ore = ore

    def _slots(self) -> tuple[str, str, str]:
        return (BlockFlag.CORE.value, "true", serialize(self.ore))


class ULocateSpawn(_ULocate):
    """Locate the nearest enemy spawn point."""

    __slots__ = ()
    find = "spawn"

    def __init__(self, out_x: Dest, out_y: Dest, found: Dest, building: Dest):
        super().__init__(out_x, out_y, found, building)


class ULocateDamaged(_ULocate):
    """Locate the nearest damaged allied building."""

    __slots__ = ()
    find = "damaged"

    def __init__(self, out_x: Dest, out_y: Dest, found: Dest, building: Dest):
        super().__init__(out_x, out_y, found, building)
