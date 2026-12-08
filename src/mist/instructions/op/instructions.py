from mist.instructions.op.model import BinaryOp, UnaryOp


class Add(BinaryOp):
    """Add two values."""

    keyword = "add"


class Sub(BinaryOp):
    """Subtract the second value from the first."""

    keyword = "sub"


class Mul(BinaryOp):
    """Multiply two values."""

    keyword = "mul"


class Div(BinaryOp):
    """Divide the first value by the second."""

    keyword = "div"


class IDiv(BinaryOp):
    """Divide and floor the result (integer division)."""

    keyword = "idiv"


class Mod(BinaryOp):
    """Remainder of dividing the first value by the second (sign follows the dividend)."""

    keyword = "mod"


class Pow(BinaryOp):
    """Raise the first value to the power of the second."""

    keyword = "pow"


class Equal(BinaryOp):
    """1 if the values are equal (with type coercion), else 0."""

    keyword = "equal"


class NotEqual(BinaryOp):
    """1 if the values are not equal, else 0."""

    keyword = "notEqual"


class Land(BinaryOp):
    """Logical AND: 1 if both values are truthy, else 0."""

    keyword = "land"


class LessThan(BinaryOp):
    """1 if the first value is less than the second, else 0."""

    keyword = "lessThan"


class LessThanEq(BinaryOp):
    """1 if the first value is less than or equal to the second, else 0."""

    keyword = "lessThanEq"


class GreaterThan(BinaryOp):
    """1 if the first value is greater than the second, else 0."""

    keyword = "greaterThan"


class GreaterThanEq(BinaryOp):
    """1 if the first value is greater than or equal to the second, else 0."""

    keyword = "greaterThanEq"


class StrictEqual(BinaryOp):
    """1 if the values are equal without type coercion, else 0."""

    keyword = "strictEqual"


class Shl(BinaryOp):
    """Shift the first value's bits left by the second value."""

    keyword = "shl"


class Shr(BinaryOp):
    """Arithmetic shift of the first value's bits right by the second value."""

    keyword = "shr"


class BitOr(BinaryOp):
    """Bitwise OR."""

    keyword = "or"


class BitAnd(BinaryOp):
    """Bitwise AND."""

    keyword = "and"


class BitXor(BinaryOp):
    """Bitwise XOR."""

    keyword = "xor"


class BitNot(UnaryOp):
    """Invert all bits of a value (bitwise NOT)."""

    keyword = "not"
