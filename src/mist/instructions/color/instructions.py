from mist.instructions.common import Instruction
from mist.instructions.types import Mlog, Value, Var
from mist.instructions.utils import serialize_value


class PackColor(Instruction):
    """
    Pack four normalized RGBA channels into a single color value.

    Each channel (red, green, blue, and alpha) is expected to be in
    the range [0.0, 1.0]. Values outside this range wrap around rather
    than being clamped.

    Packed color values can also be used in arithmetic operations.
    Addition, for example, operates independently on each channel,
    with overflow wrapping back into the normalized range.

    Example of how it works:
        c1 = packcolor(0.0, 0.2, 0.5, 0.8)
        c2 = packcolor(0.2, 0.5, 0.8, 0.1)

        c1 + c2 -> (0.2, 0.7, 0.3, 0.9)

    Note:
        Results are subject to floating-point precision.
    """

    __slots__ = ("a", "b", "dest", "g", "r")

    def __init__(
        self,
        dest: Var,
        r: Value,
        g: Value,
        b: Value,
        a: Value,
    ):
        self.dest = dest
        self.r, self.g, self.b, self.a = r, g, b, a

    def to_mlog(self) -> Mlog:
        return (
            f"packcolor {self.dest} "
            f"{serialize_value(self.r)} "
            f"{serialize_value(self.g)} "
            f"{serialize_value(self.b)} "
            f"{serialize_value(self.a)}"
        )


class UnpackColor(Instruction):
    """
    Unpack a packed color value into its RGBA channels.

    Extracts the red, green, blue, and alpha components from a packed
    color value, writing each normalized channel into its respective
    destination variable.

    Each output channel is in the range [0.0, 1.0].

    Example:
        unpackcolor r g b a color

        # r, g, b, and a now contain the individual channels.
    """

    __slots__ = ("a", "b", "color", "g", "r")

    def __init__(
        self,
        r: Var,
        g: Var,
        b: Var,
        a: Var,
        color: Value,
    ):
        self.r, self.g, self.b, self.a = r, g, b, a
        self.color = color

    def to_mlog(self) -> Mlog:
        return (
            f"unpackcolor {self.r} {self.g} {self.b} {self.a} "
            f"{serialize_value(self.color)}"
        )
