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
    """Perform integer division of the first value by the second."""

    keyword = "idiv"


class Mod(BinaryOp):
    """Calculate the remainder of dividing the first value by the second."""

    keyword = "mod"


class Pow(BinaryOp):
    """Raise the first value to the power of the second."""

    keyword = "pow"


class Equal(BinaryOp):
    """Compare two values for equality."""

    keyword = "equal"


class NotEqual(BinaryOp):
    """Compare two values for inequality."""

    keyword = "notEqual"


class StrictEqual(BinaryOp):
    """Compare two values using strict equality."""

    keyword = "strictEqual"


class LessThan(BinaryOp):
    """Check whether the first value is less than the second."""

    keyword = "lessThan"


class LessThanEq(BinaryOp):
    """Check whether the first value is less than or equal to the second."""

    keyword = "lessThanEq"


class GreaterThan(BinaryOp):
    """Check whether the first value is greater than the second."""

    keyword = "greaterThan"


class GreaterThanEq(BinaryOp):
    """Check whether the first value is greater than or equal to the second."""

    keyword = "greaterThanEq"


class Land(BinaryOp):
    """Perform a logical AND operation on two values."""

    keyword = "land"


class Shl(BinaryOp):
    """Shift the first value's bits to the left by the second value."""

    keyword = "shl"


class Shr(BinaryOp):
    """Shift the first value's bits to the right by the second value."""

    keyword = "shr"


class BitOr(BinaryOp):
    """Perform a bitwise OR operation on two values."""

    keyword = "or"


class BitAnd(BinaryOp):
    """Perform a bitwise AND operation on two values."""

    keyword = "and"


class BitXor(BinaryOp):
    """Perform a bitwise XOR operation on two values."""

    keyword = "xor"


class BitNot(UnaryOp):
    """Invert all bits of a value (bitwise NOT)."""

    keyword = "not"
