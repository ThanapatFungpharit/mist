from typing import ClassVar, Self, override

from mist.instructions.block.model import RadarSort, RadarTarget
from mist.instructions.common import Instruction
from mist.instructions.operands import (
    Building,
    Dest,
    Mlog,
    Value,
    Var,
    check_keyword,
    serialize,
    serialize_building,
    serialize_dest,
    serialize_keyword,
)


class Sensor(Instruction):
    """Read a property of a building, unit or content.

    ``sensor result block1 @copper`` reads the copper count of ``block1``.
    ``sensor key content @name`` reads a content name as a string (DOCS.md §5.5).

    Args:
        dest: Variable that receives the value.
        target: Building, unit or content to inspect.
        prop: Property to read, e.g. :data:`~mist.instructions.operands.NAME`,
            or an item/liquid to read its amount.
    """

    __slots__ = ("dest", "prop", "target")

    def __init__(self, dest: Dest, target: Value, prop: Value):
        serialize_dest(dest)
        serialize(target)
        serialize(prop)
        self.dest = dest
        self.target = target
        self.prop = prop

    @override
    def copy(self) -> Self:
        return type(self)(self.dest, self.target, self.prop)

    @override
    def to_mlog(self) -> Mlog:
        return (
            f"sensor {serialize_dest(self.dest)} "
            f"{serialize(self.target)} {serialize(self.prop)}"
        )


class PrintFlush(Instruction):
    """Send the text buffer to a message block and clear the buffer.

    ``printflush message1``
    """

    __slots__ = ("message",)

    def __init__(self, message: Building | Var):
        serialize_building(message)
        self.message = message

    @override
    def copy(self) -> Self:
        return type(self)(self.message)

    @override
    def to_mlog(self) -> Mlog:
        return f"printflush {serialize_building(self.message)}"


class GetLink(Instruction):
    """Get a linked building by its link index (0 to ``@links - 1``).

    ``getlink result 0``
    """

    __slots__ = ("dest", "index")

    def __init__(self, dest: Dest, index: Value):
        serialize_dest(dest)
        serialize(index)
        self.dest = dest
        self.index = index

    @override
    def copy(self) -> Self:
        return type(self)(self.dest, self.index)

    @override
    def to_mlog(self) -> Mlog:
        return f"getlink {serialize_dest(self.dest)} {serialize(self.index)}"


class Control(Instruction):
    """Base class for ``control <kw> <building> <operands...>``."""

    __slots__ = ("building",)

    keyword: ClassVar[str]

    def __init__(self, building: Building | Var, *operands: Value):
        serialize_building(building)
        for value in operands:
            serialize(value)
        self.building = building

    @override
    def copy(self) -> Self:
        return type(self)(self.building, *self.operands())

    def operands(self) -> tuple[Value, ...]:
        return ()

    @override
    def to_mlog(self) -> Mlog:
        return " ".join(
            [
                "control",
                self.keyword,
                serialize_building(self.building),
                *map(serialize, self.operands()),
            ]
        )


class ControlEnabled(Control):
    """Enable or disable a building: ``control enabled block1 0``."""

    __slots__ = ("enabled",)
    keyword = "enabled"

    def __init__(self, building: Building | Var, enabled: Value):
        super().__init__(building, enabled)
        self.enabled = enabled

    @override
    def operands(self) -> tuple[Value, ...]:
        return (self.enabled,)


class ControlShoot(Control):
    """Make a turret shoot at a position: ``control shoot turret1 x y 1``."""

    __slots__ = ("shoot", "x", "y")
    keyword = "shoot"

    def __init__(self, building: Building | Var, x: Value, y: Value, shoot: Value):
        super().__init__(building, x, y, shoot)
        self.x, self.y, self.shoot = x, y, shoot

    @override
    def operands(self) -> tuple[Value, ...]:
        return (self.x, self.y, self.shoot)


class ControlShootP(Control):
    """Make a turret shoot at a unit or building with leading: ``control shootp turret1 unit 1``."""

    __slots__ = ("shoot", "unit")
    keyword = "shootp"

    def __init__(self, building: Building | Var, unit: Value, shoot: Value):
        super().__init__(building, unit, shoot)
        self.unit, self.shoot = unit, shoot

    @override
    def operands(self) -> tuple[Value, ...]:
        return (self.unit, self.shoot)


class ControlConfig(Control):
    """Set a building's configuration, e.g. a sorter item: ``control config sorter1 @copper``."""

    __slots__ = ("value",)
    keyword = "config"

    def __init__(self, building: Building | Var, value: Value):
        super().__init__(building, value)
        self.value = value

    @override
    def operands(self) -> tuple[Value, ...]:
        return (self.value,)


class ControlColor(Control):
    """Set an illuminator's color from a packed color: ``control color light1 c``."""

    __slots__ = ("color",)
    keyword = "color"

    def __init__(self, building: Building | Var, color: Value):
        super().__init__(building, color)
        self.color = color

    @override
    def operands(self) -> tuple[Value, ...]:
        return (self.color,)


class Radar(Instruction):
    """Find a unit near a building that has range, such as a turret.

    ``radar enemy any any distance turret1 1 result``

    Args:
        dest: Variable that receives the unit found, or ``null``.
        building: Building to search from.
        target1, target2, target3: Filters; a unit must match all three.
        sort: Sort key.
        order: ``1`` picks the nearest unit, or the one with the highest health,
            shield or armor; ``0`` the farthest, or the lowest.
    """

    __slots__ = ("building", "dest", "order", "sort", "targets")

    def __init__(
        self,
        dest: Dest,
        building: Building | Var,
        target1: RadarTarget = RadarTarget.ENEMY,
        target2: RadarTarget = RadarTarget.ANY,
        target3: RadarTarget = RadarTarget.ANY,
        sort: RadarSort = RadarSort.DISTANCE,
        order: Value = 1,
    ):
        serialize_dest(dest)
        serialize_building(building)
        self.targets = tuple(
            check_keyword(t, RadarTarget) for t in (target1, target2, target3)
        )
        self.sort = check_keyword(sort, RadarSort)
        serialize(order)
        self.dest = dest
        self.building = building
        self.order = order

    @override
    def copy(self) -> Self:
        t1, t2, t3 = self.targets
        return type(self)(self.dest, self.building, t1, t2, t3, self.sort, self.order)

    @override
    def to_mlog(self) -> Mlog:
        return " ".join(
            [
                "radar",
                *map(serialize_keyword, self.targets),
                serialize_keyword(self.sort),
                serialize_building(self.building),
                serialize(self.order),
                serialize_dest(self.dest),
            ]
        )
