from typing import ClassVar

from mist.instructions.common import Instruction
from mist.instructions.types import Mlog, Value
from mist.instructions.utils import serialize_value


class Jump(Instruction):
    """Base class for conditional jumps."""

    __slots__ = ("address", "x", "y")

    keyword: ClassVar[str]

    def __init__(self, address: Value, x: Value, y: Value):
        self.address = address
        self.x = x
        self.y = y

    def to_mlog(self) -> Mlog:
        return (
            f"jump {serialize_value(self.address)} {self.keyword} "
            f"{serialize_value(self.x)} {serialize_value(self.y)}"
        )
