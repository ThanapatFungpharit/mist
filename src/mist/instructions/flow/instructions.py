from typing import Self, override

from mist.instructions.common import Instruction
from mist.instructions.flow.model import Jump
from mist.instructions.operands import (
    Address,
    Label,
    Mlog,
    Value,
    serialize,
    serialize_address,
)


class NotEqual(Jump):
    """Jump to the target instruction if the two values are not equal."""

    keyword = "notEqual"


class Equal(Jump):
    """Jump to the target instruction if the two values are equal."""

    keyword = "equal"


class LessThan(Jump):
    """Jump to the target instruction if the first value is less than the second."""

    keyword = "lessThan"


class LessThanEq(Jump):
    """Jump to the target instruction if the first value is less than or equal to the second."""

    keyword = "lessThanEq"


class GreaterThan(Jump):
    """Jump to the target instruction if the first value is greater than the second."""

    keyword = "greaterThan"


class GreaterThanEq(Jump):
    """Jump to the target instruction if the first value is greater than or equal to the second."""

    keyword = "greaterThanEq"


class StrictEqual(Jump):
    """Jump to the target instruction if the two values are strictly equal.

    Unlike `equal`, this comparison does not perform type coercion.
    """

    keyword = "strictEqual"


class Always(Jump):
    """Unconditionally jump to the target instruction: ``jump <address> always``."""

    keyword = "always"

    def __init__(self, address: Address):
        super().__init__(address, 0, 0)

    @override
    def copy(self) -> Self:
        return type(self)(self.address)

    @override
    def to_mlog(self) -> Mlog:
        return f"jump {serialize_address(self.address)} always"


class LabelDef(Instruction):
    """Define a jump label: ``name:``. It is not counted as an instruction line."""

    __slots__ = ("label",)

    def __init__(self, label: Label):
        if not isinstance(label, Label):
            raise TypeError(f"Expected a Label, got {label!r}")
        self.label = label

    @override
    def copy(self) -> Self:
        return type(self)(self.label)

    @override
    def to_mlog(self) -> Mlog:
        return f"{self.label.name}:"


class Wait(Instruction):
    """Pause processor execution for the specified duration.

    Args:
        duration: Time to wait, in seconds.

    Execution resumes automatically after the duration has elapsed.
    """

    __slots__ = ("duration",)

    def __init__(self, duration: Value):
        serialize(duration)
        self.duration = duration

    @override
    def copy(self) -> Self:
        return type(self)(self.duration)

    @override
    def to_mlog(self) -> Mlog:
        return f"wait {serialize(self.duration)}"


class Stop(Instruction):
    """Completely stop processor execution.

    Unlike `end`, this does not begin another execution cycle.
    The processor cannot resume through normal execution; its code
    must be rebuilt or refreshed to run again.

    To temporarily pause a processor, disable it using `control enable`.
    """

    __slots__ = ()

    @override
    def to_mlog(self) -> Mlog:
        return "stop"


class SetRate(Instruction):
    """Set the processor's instruction execution rate.

    Args:
        rate: Number of instructions executed per tick (60 ticks a second), at
            most what the processor runs anyway. World processors only.
    """

    __slots__ = ("rate",)

    def __init__(self, rate: Value):
        serialize(rate)
        self.rate = rate

    @override
    def copy(self) -> Self:
        return type(self)(self.rate)

    @override
    def to_mlog(self) -> Mlog:
        return f"setrate {serialize(self.rate)}"


class End(Instruction):
    """End the current execution cycle.

    The next execution cycle starts from the first instruction (index 0),
    equivalent to an unconditional jump to instruction 0.
    """

    __slots__ = ()

    @override
    def to_mlog(self) -> Mlog:
        return "end"
