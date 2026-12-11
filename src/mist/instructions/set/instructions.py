from typing import Self, override

from mist.instructions.common import Instruction
from mist.instructions.operands import Dest, Mlog, Value, serialize, serialize_dest
from mist.instructions.set.model import Select


class Set(Instruction):
    """Assign a value to a variable.

    ``Set(COUNTER, ...)`` writes ``@counter``, which jumps to that line. This
    is how calls return (DOCS.md §7.3).
    """

    __slots__ = ("dest", "value")

    def __init__(self, dest: Dest, value: Value):
        serialize_dest(dest)
        serialize(value)
        self.dest = dest
        self.value = value

    @override
    def copy(self) -> Self:
        return type(self)(self.dest, self.value)

    @override
    def to_mlog(self) -> Mlog:
        return f"set {serialize_dest(self.dest)} {serialize(self.value)}"


class Equal(Select):
    keyword = "equal"


class NotEqual(Select):
    keyword = "notEqual"


class LessThan(Select):
    keyword = "lessThan"


class LessThanEq(Select):
    keyword = "lessThanEq"


class GreaterThan(Select):
    keyword = "greaterThan"


class GreaterThanEq(Select):
    keyword = "greaterThanEq"


class StrictEqual(Select):
    keyword = "strictEqual"


class Always(Select):
    keyword = "always"
