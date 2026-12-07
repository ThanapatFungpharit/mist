from typing import ClassVar

from mist.instructions.common import Instruction
from mist.instructions.types import Mlog, Value
from mist.instructions.utils import serialize_value


class Draw(Instruction):
    """Base class for drawing instructions."""

    __slots__ = ()

    keyword: ClassVar[str]


class Draw0(Draw):
    __slots__ = ()

    def to_mlog(self) -> Mlog:
        return f"draw {self.keyword}"


class Draw1(Draw):
    __slots__ = ("x",)

    def __init__(self, x: Value):
        self.x = x

    def to_mlog(self) -> Mlog:
        return f"draw {self.keyword} {serialize_value(self.x)}"


class Draw2(Draw):
    __slots__ = ("x", "y")

    def __init__(self, x: Value, y: Value):
        self.x = x
        self.y = y

    def to_mlog(self) -> Mlog:
        return (
            f"draw {self.keyword} {serialize_value(self.x)} {serialize_value(self.y)}"
        )


class Draw3(Draw):
    __slots__ = ("x", "y", "z")

    def __init__(self, x: Value, y: Value, z: Value):
        self.x, self.y, self.z = x, y, z

    def to_mlog(self) -> Mlog:
        return f"draw {self.keyword} " + " ".join(
            map(serialize_value, (self.x, self.y, self.z))
        )


class Draw4(Draw):
    __slots__ = ("h", "w", "x", "y")

    def __init__(self, x: Value, y: Value, w: Value, h: Value):
        self.x, self.y, self.w, self.h = x, y, w, h

    def to_mlog(self) -> Mlog:
        return f"draw {self.keyword} " + " ".join(
            map(serialize_value, (self.x, self.y, self.w, self.h))
        )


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
        self.x, self.y = x, y
        self.sides, self.radius, self.rotation = sides, radius, rotation

    def to_mlog(self) -> Mlog:
        return f"draw {self.keyword} " + " ".join(
            map(
                serialize_value,
                (self.x, self.y, self.sides, self.radius, self.rotation),
            )
        )


class Draw6(Draw):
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
        self.x, self.y = x, y
        self.x2, self.y2 = x2, y2
        self.x3, self.y3 = x3, y3

    def to_mlog(self) -> Mlog:
        return f"draw {self.keyword} " + " ".join(
            map(
                serialize_value,
                (self.x, self.y, self.x2, self.y2, self.x3, self.y3),
            )
        )
