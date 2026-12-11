from typing import ClassVar, Self, override

from mist.instructions.common import Instruction
from mist.instructions.operands import Dest, Mlog, Value, serialize, serialize_dest


class Select(Instruction):
    """Base class for conditional value selection.

    ``select dest <kw> x y a b`` sets ``dest`` to ``a`` if the comparison of
    ``x`` and ``y`` holds, otherwise to ``b``.
    """

    __slots__ = ("dest", "false_value", "true_value", "x", "y")

    keyword: ClassVar[str]

    def __init__(
        self,
        dest: Dest,
        x: Value,
        y: Value,
        true_value: Value,
        false_value: Value,
    ):
        serialize_dest(dest)
        for value in (x, y, true_value, false_value):
            serialize(value)
        self.dest = dest
        self.x = x
        self.y = y
        self.true_value = true_value
        self.false_value = false_value

    @override
    def copy(self) -> Self:
        return type(self)(self.dest, self.x, self.y, self.true_value, self.false_value)

    @override
    def to_mlog(self) -> Mlog:
        return (
            f"select {serialize_dest(self.dest)} {self.keyword} "
            f"{serialize(self.x)} {serialize(self.y)} "
            f"{serialize(self.true_value)} {serialize(self.false_value)}"
        )
