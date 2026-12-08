from enum import StrEnum
from typing import ClassVar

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

    Subclasses declare ``inputs`` (read operands) and ``outputs`` (variables
    the instruction writes) as attribute names, in MLOG operand order. Inputs
    always come before outputs.
    """

    __slots__ = ()

    keyword: ClassVar[str]
    inputs: ClassVar[tuple[str, ...]] = ()
    outputs: ClassVar[tuple[str, ...]] = ()

    def _assign(self, inputs: tuple[Value, ...], outputs: tuple[Dest, ...] = ()):
        for name, value in zip(self.inputs, inputs, strict=True):
            serialize(value)
            object.__setattr__(self, name, value)
        for name, dest in zip(self.outputs, outputs, strict=True):
            serialize_dest(dest)
            object.__setattr__(self, name, dest)

    def to_mlog(self) -> Mlog:
        return " ".join(
            [
                "ucontrol",
                self.keyword,
                *(serialize(getattr(self, n)) for n in self.inputs),
                *(serialize_dest(getattr(self, n)) for n in self.outputs),
            ]
        )
