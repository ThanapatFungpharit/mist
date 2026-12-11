from typing import ClassVar, Self, override

from mist.instructions.common import Instruction
from mist.instructions.operands import (
    Address,
    Mlog,
    Value,
    serialize,
    serialize_address,
)


class Jump(Instruction):
    """Base class for conditional jumps: ``jump <address> <kw> x y``."""

    __slots__ = ("address", "x", "y")

    keyword: ClassVar[str]

    def __init__(self, address: Address, x: Value, y: Value):
        serialize_address(address)
        serialize(x)
        serialize(y)
        self.address = address
        self.x = x
        self.y = y

    @override
    def copy(self) -> Self:
        return type(self)(self.address, self.x, self.y)

    @override
    def to_mlog(self) -> Mlog:
        return (
            f"jump {serialize_address(self.address)} {self.keyword} "
            f"{serialize(self.x)} {serialize(self.y)}"
        )
