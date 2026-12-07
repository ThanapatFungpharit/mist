from mist.instructions.types import Block, String, Value, Var


def serialize_value(value: Value) -> str:
    """Serialize an AST value into an mlog operand."""

    if isinstance(value, (Var, Block, String)):
        return str(value)
    if isinstance(value, bool):
        raise TypeError("Boolean values are not valid numeric operands")
    if isinstance(value, (int, float)):
        return str(value)
    raise TypeError(f"Unsupported mlog value: {type(value).__name__}")
