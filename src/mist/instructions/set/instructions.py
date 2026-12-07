from mist.instructions.common import Instruction
from mist.instructions.set.model import Select
from mist.instructions.types import Mlog, Value, Var
from mist.instructions.utils import serialize_value


class Set(Instruction):
    """Assign a value to a variable."""

    __slots__ = ("name", "value")

    def __init__(self, name: Var, value: Value):
        self.name = name
        self.value = value

    def to_mlog(self) -> Mlog:
        return f"set {self.name} {serialize_value(self.value)}"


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
