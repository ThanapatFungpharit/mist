from typing import ClassVar

from mist.instructions.common import Instruction
from mist.instructions.types import Mlog, Value, Var
from mist.instructions.utils import serialize_value


class Select(Instruction):
    """Base class for conditional value selection."""

    __slots__ = ("dest", "false_value", "true_value", "x", "y")

    keyword: ClassVar[str]

    def __init__(
        self,
        dest: Var,
        x: Value,
        y: Value,
        true_value: Value,
        false_value: Value,
    ):
        self.dest = dest
        self.x = x
        self.y = y
        self.true_value = true_value
        self.false_value = false_value

    def to_mlog(self) -> Mlog:
        return (
            f"select {self.dest} {self.keyword} "
            f"{serialize_value(self.x)} "
            f"{serialize_value(self.y)} "
            f"{serialize_value(self.true_value)} "
            f"{serialize_value(self.false_value)}"
        )
