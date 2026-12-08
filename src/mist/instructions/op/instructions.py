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


class EMod(BinaryOp):
    """Euclidean modulo: remainder that is always non-negative for a positive divisor."""

    keyword = "emod"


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


class UShr(BinaryOp):
    """Logical (unsigned) shift of the first value's bits right by the second value."""

    keyword = "ushr"


class BitOr(BinaryOp):
    """Bitwise OR."""

    keyword = "or"


class BitAnd(BinaryOp):
    """Bitwise AND."""

    keyword = "and"


class BitXor(BinaryOp):
    """Bitwise XOR."""

    keyword = "xor"


class Max(BinaryOp):
    """The larger of two values."""

    keyword = "max"


class Min(BinaryOp):
    """The smaller of two values."""

    keyword = "min"


class Angle(BinaryOp):
    """Angle of the vector (x, y) in degrees."""

    keyword = "angle"


class AngleDiff(BinaryOp):
    """Absolute difference between two angles in degrees."""

    keyword = "angleDiff"


class Len(BinaryOp):
    """Length of the vector (x, y)."""

    keyword = "len"


class Noise(BinaryOp):
    """2D simplex noise at (x, y)."""

    keyword = "noise"


class LogN(BinaryOp):
    """Logarithm of the first value in the base of the second."""

    keyword = "logn"


class BitNot(UnaryOp):
    """Invert all bits of a value (bitwise NOT)."""

    keyword = "not"


class Abs(UnaryOp):
    """Absolute value."""

    keyword = "abs"


class Sign(UnaryOp):
    """Sign of a value: -1, 0 or 1."""

    keyword = "sign"


class Log(UnaryOp):
    """Natural logarithm."""

    keyword = "log"


class Log10(UnaryOp):
    """Base-10 logarithm."""

    keyword = "log10"


class Floor(UnaryOp):
    """Round down to an integer."""

    keyword = "floor"


class Ceil(UnaryOp):
    """Round up to an integer."""

    keyword = "ceil"


class Round(UnaryOp):
    """Round to the nearest integer."""

    keyword = "round"


class Sqrt(UnaryOp):
    """Square root."""

    keyword = "sqrt"


class Rand(UnaryOp):
    """Random decimal in the range [0, x)."""

    keyword = "rand"


class Sin(UnaryOp):
    """Sine of an angle in degrees."""

    keyword = "sin"


class Cos(UnaryOp):
    """Cosine of an angle in degrees."""

    keyword = "cos"


class Tan(UnaryOp):
    """Tangent of an angle in degrees."""

    keyword = "tan"


class ASin(UnaryOp):
    """Arc sine, in degrees."""

    keyword = "asin"


class ACos(UnaryOp):
    """Arc cosine, in degrees."""

    keyword = "acos"


class ATan(UnaryOp):
    """Arc tangent, in degrees."""

    keyword = "atan"
