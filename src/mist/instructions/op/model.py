from typing import ClassVar, Self, override

from mist.instructions.common import Instruction
from mist.instructions.operands import Dest, Mlog, Value, serialize, serialize_dest


class Op(Instruction):
    """Base class for arithmetic and logical operations."""

    __slots__ = ("dest",)

    keyword: ClassVar[str]

    def __init__(self, dest: Dest):
        serialize_dest(dest)
        self.dest = dest

    @override
    def copy(self) -> Self:
        return type(self)(self.dest)


class UnaryOp(Op):
    """Operation requiring one input operand: ``op <kw> dest x``."""

    __slots__ = ("x",)

    def __init__(self, dest: Dest, x: Value):
        super().__init__(dest)
        serialize(x)
        self.x = x

    @override
    def copy(self) -> Self:
        return type(self)(self.dest, self.x)

    @override
    def to_mlog(self) -> Mlog:
        return f"op {self.keyword} {serialize_dest(self.dest)} {serialize(self.x)}"


class BinaryOp(Op):
    """Operation requiring two input operands: ``op <kw> dest x y``."""

    __slots__ = ("x", "y")

    def __init__(self, dest: Dest, x: Value, y: Value):
        super().__init__(dest)
        serialize(x)
        serialize(y)
        self.x = x
        self.y = y

    @override
    def copy(self) -> Self:
        return type(self)(self.dest, self.x, self.y)

    @override
    def to_mlog(self) -> Mlog:
        return (
            f"op {self.keyword} {serialize_dest(self.dest)} "
            f"{serialize(self.x)} {serialize(self.y)}"
        )
