from .common import BinaryOp, UnaryOp


class Add(BinaryOp): keyword = "add"
class Sub(BinaryOp): keyword = "sub"
class Mul(BinaryOp): keyword = "mul"
class Div(BinaryOp): keyword = "div"
class IDiv(BinaryOp): keyword = "idiv"
class Mod(BinaryOp): keyword = "mod"
class Pow(BinaryOp): keyword = "pow"

class Equal(BinaryOp): keyword = "equal"
class NotEqual(BinaryOp): keyword = "notEqual"
class StrictEqual(BinaryOp): keyword = "strictEqual"
class LessThan(BinaryOp): keyword = "lessThan"
class LessThanEq(BinaryOp): keyword = "lessThanEq"
class GreaterThan(BinaryOp): keyword = "greaterThan"
class GreaterThanEq(BinaryOp): keyword = "greaterThanEq"
class Land(BinaryOp): keyword = "land"

class Shl(BinaryOp): keyword = "shl"
class Shr(BinaryOp): keyword = "shr"
class BitOr(BinaryOp): keyword = "or"
class BitAnd(BinaryOp): keyword = "and"
class BitXor(BinaryOp): keyword = "xor"
class BitNot(UnaryOp): keyword = "not"
