from typing import Self, override

from mist.instructions.common import Instruction
from mist.instructions.operands import Mlog, Value, serialize


class Print(Instruction):
    """Append a value to the message buffer.

    Values are converted to their string representation and appended
    to the existing message buffer.

    Example:
        print "Hello "
        print "World!"
        printflush message1

        # Output: Hello World!
    """

    __slots__ = ("value",)

    def __init__(self, value: Value):
        serialize(value)
        self.value = value

    @override
    def copy(self) -> Self:
        return type(self)(self.value)

    @override
    def to_mlog(self) -> Mlog:
        return f"print {serialize(self.value)}"


class PrintChar(Instruction):
    """Append a character to the message buffer from its character code.

    The numeric value is interpreted as a character code.

    Example:
        printchar 72
        printchar 105
        printflush message1

        # Output: Hi
    """

    __slots__ = ("value",)

    def __init__(self, value: Value):
        serialize(value)
        self.value = value

    @override
    def copy(self) -> Self:
        return type(self)(self.value)

    @override
    def to_mlog(self) -> Mlog:
        return f"printchar {serialize(self.value)}"


class Format(Instruction):
    """Format a value into a numbered placeholder in the message buffer.

    Placeholders use zero-based indices, with each format instruction
    supplying the next formatting argument.

    Example:
        print "Health: {0}/{1}"
        format 75
        format 100
        printflush message1

        # Output: Health: 75/100
    """

    __slots__ = ("value",)

    def __init__(self, value: Value):
        serialize(value)
        self.value = value

    @override
    def copy(self) -> Self:
        return type(self)(self.value)

    @override
    def to_mlog(self) -> Mlog:
        return f"format {serialize(self.value)}"
