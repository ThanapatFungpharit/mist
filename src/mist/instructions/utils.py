from mist.instructions.types import (
    Block,
    Item,
    Liquid,
    Number,
    String,
    Team,
    Unit,
    Value,
    Var,
)


def serialize_value(value: Value) -> str:
    """Serialize an operand into its Mlog representation."""

    if isinstance(value, bool):
        raise TypeError("Boolean values are not valid Mlog operands")

    if isinstance(value, String):
        escaped = str(value).replace("\\", "\\\\").replace('"', '\\"')
        return f'"{escaped}"'

    if isinstance(value, (Var, Block, Unit, Team, Liquid, Item)):
        return str(value)

    if isinstance(value, (int, float)):
        return str(value)

    raise TypeError(f"Unsupported Mlog value: {type(value).__name__}")