from enum import StrEnum
from typing import ClassVar, Self, override

from mist.instructions.common import Instruction
from mist.instructions.operands import Dest, Mlog, Value, serialize, serialize_dest


class BlockFlag(StrEnum):
    """Building groups searchable with ``ulocate building``."""

    CORE = "core"
    STORAGE = "storage"
    GENERATOR = "generator"
    TURRET = "turret"
    FACTORY = "factory"
    REPAIR = "repair"
    BATTERY = "battery"
    REACTOR = "reactor"
    DRILL = "drill"
    SHIELD = "shield"


class UControl(Instruction):
    """Base class for ``ucontrol <kw> <operands...>``, acting on the bound unit.

    Subclasses name their ``inputs`` (read operands) and ``outputs``
    (variables the instruction writes), in MLOG operand order; inputs always
    come before outputs. The operands themselves are ``args`` and ``dests``,
    in the same order: fixed fields, as mypyc compiles them.
    """

    __slots__ = ("args", "dests")

    keyword: ClassVar[str]
    inputs: ClassVar[tuple[str, ...]] = ()
    outputs: ClassVar[tuple[str, ...]] = ()
    args: tuple[Value, ...]
    dests: tuple[Dest, ...]

    def __init__(self) -> None:
        self._assign()

    @override
    def copy(self) -> Self:
        return type(self)(*self.args, *self.dests)

    def _assign(
        self, inputs: tuple[Value, ...] = (), outputs: tuple[Dest, ...] = ()
    ) -> None:
        for _name, value in zip(self.inputs, inputs, strict=True):
            serialize(value)
        for _name, dest in zip(self.outputs, outputs, strict=True):
            serialize_dest(dest)
        self.args = inputs
        self.dests = outputs

    @override
    def to_mlog(self) -> Mlog:
        return " ".join(
            [
                "ucontrol",
                self.keyword,
                *(serialize(value) for value in self.args),
                *(serialize_dest(dest) for dest in self.dests),
            ]
        )
