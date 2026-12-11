from typing import ClassVar, Self, override

from mist.instructions.common import Instruction
from mist.instructions.operands import Mlog, Value, serialize


class Draw(Instruction):
    """Base class for ``draw`` instructions: ``draw <kw> <operands...>``.

    Subclasses list their operand slots in ``__slots__`` order.
    """

    __slots__ = ()

    keyword: ClassVar[str]

    @override
    def copy(self) -> Self:
        return type(self)(*self.operands())

    def operands(self) -> tuple[Value, ...]:
        return ()

    @override
    def to_mlog(self) -> Mlog:
        return " ".join(["draw", self.keyword, *map(serialize, self.operands())])


class Draw0(Draw):
    __slots__ = ()


class Draw1(Draw):
    __slots__ = ("x",)

    def __init__(self, x: Value):
        serialize(x)
        self.x = x

    @override
    def operands(self) -> tuple[Value, ...]:
        return (self.x,)


class Draw2(Draw):
    __slots__ = ("x", "y")

    def __init__(self, x: Value, y: Value):
        for value in (x, y):
            serialize(value)
        self.x, self.y = x, y

    @override
    def operands(self) -> tuple[Value, ...]:
        return (self.x, self.y)


class Draw3(Draw):
    __slots__ = ("x", "y", "z")

    def __init__(self, x: Value, y: Value, z: Value):
        for value in (x, y, z):
            serialize(value)
        self.x, self.y, self.z = x, y, z

    @override
    def operands(self) -> tuple[Value, ...]:
        return (self.x, self.y, self.z)


class Draw4(Draw):
    __slots__ = ("h", "w", "x", "y")

    def __init__(self, x: Value, y: Value, w: Value, h: Value):
        for value in (x, y, w, h):
            serialize(value)
        self.x, self.y, self.w, self.h = x, y, w, h

    @override
    def operands(self) -> tuple[Value, ...]:
        return (self.x, self.y, self.w, self.h)


class Draw5(Draw):
    __slots__ = ("radius", "rotation", "sides", "x", "y")

    def __init__(
        self,
        x: Value,
        y: Value,
        sides: Value,
        radius: Value,
        rotation: Value,
    ):
        for value in (x, y, sides, radius, rotation):
            serialize(value)
        self.x, self.y = x, y
        self.sides, self.radius, self.rotation = sides, radius, rotation

    @override
    def operands(self) -> tuple[Value, ...]:
        return (self.x, self.y, self.sides, self.radius, self.rotation)


class Draw6(Draw):
    """Six operands. ``draw triangle`` can declare up to six variable names
    in one instruction (DOCS.md §5.5)."""

    __slots__ = ("x", "x2", "x3", "y", "y2", "y3")

    def __init__(
        self,
        x: Value,
        y: Value,
        x2: Value,
        y2: Value,
        x3: Value,
        y3: Value,
    ):
        for value in (x, y, x2, y2, x3, y3):
            serialize(value)
        self.x, self.y = x, y
        self.x2, self.y2 = x2, y2
        self.x3, self.y3 = x3, y3

    @override
    def operands(self) -> tuple[Value, ...]:
        return (self.x, self.y, self.x2, self.y2, self.x3, self.y3)
