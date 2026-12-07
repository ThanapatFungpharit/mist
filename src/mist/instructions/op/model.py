from typing import ClassVar

from mist.instructions.common import Instruction
from mist.instructions.types import Mlog, Value, Var
from mist.instructions.utils import serialize_value


class Op(Instruction):
    """Base class for arithmetic and logical operations."""

    __slots__ = ("dest", "keyword")

    keyword: ClassVar[str]

    def __init__(self, dest: Var):
        self.dest = dest


class UnaryOp(Op):
    """Operation requiring one input operand."""

    __slots__ = ("x",)

    def __init__(self, x: Value, dest: Var):
        super().__init__(dest)
        self.x = x

    def to_mlog(self) -> Mlog:
        return f"op {self.keyword} {self.dest} {serialize_value(self.x)}"


class BinaryOp(Op):
    """Operation requiring two input operands."""

    __slots__ = ("x", "y")

    def __init__(self, x: Value, y: Value, dest: Var):
        super().__init__(dest)
        self.x = x
        self.y = y

    def to_mlog(self) -> Mlog:
        return (
            f"op {self.keyword} {self.dest} "
            f"{serialize_value(self.x)} "
            f"{serialize_value(self.y)}"
        )
