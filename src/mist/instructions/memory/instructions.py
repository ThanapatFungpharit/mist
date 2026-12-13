from typing import Self, override

from mist.instructions.common import Instruction
from mist.instructions.operands import (
    Dest,
    MemoryAddress,
    MemoryTarget,
    Mlog,
    Value,
    serialize,
    serialize_dest,
    serialize_memory_address,
    serialize_target,
)


class Read(Instruction):
    """Read a value from a memory block or a processor variable.

    Args:
        dest: Variable that receives the value.
        target: A memory block (``cell1``), a variable holding a building,
            or ``@this`` (:data:`~mist.instructions.operands.THIS`).
        address: A numeric index for memory blocks, or a string key
            (literal or variable) naming a processor variable.

    - **Memory cells and banks:** numeric addresses 0-63 (cell) or 0-511 (bank).
    - **Processors:** a string key reads the processor variable with that name.
      With ``@this``, a processor reads its own variables by name (DOCS.md §5.5).
      Only variables that appear as an operand somewhere in the program exist.

    Example:
        ``read result cell1 0``, ``read result @this "hello"``, ``read result @this key``
    """

    __slots__ = ("address", "dest", "target")

    def __init__(self, dest: Dest, target: MemoryTarget, address: MemoryAddress):
        serialize_dest(dest)
        serialize_target(target)
        serialize_memory_address(target, address)
        self.dest = dest
        self.target = target
        self.address = address

    @override
    def copy(self) -> Self:
        return type(self)(self.dest, self.target, self.address)

    @override
    def to_mlog(self) -> Mlog:
        return (
            f"read {serialize_dest(self.dest)} {serialize_target(self.target)} "
            f"{serialize_memory_address(self.target, self.address)}"
        )


class Write(Instruction):
    """Write a value to a memory block or a processor variable.

    Args:
        value: Value to write. Memory blocks before build 160 store numbers only.
        target: A memory block, a variable holding a building, or ``@this``.
        address: A numeric index for memory blocks, or a string key
            (literal or variable) naming a processor variable.

    A write to a processor variable name that does not appear anywhere in
    the target program is silently dropped (DOCS.md §5.5).

    Example:
        ``write 10 cell1 0``, ``write 10 @this "hello"``, ``write 67 @this kk``
    """

    __slots__ = ("address", "target", "value")

    def __init__(self, value: Value, target: MemoryTarget, address: MemoryAddress):
        serialize(value)
        serialize_target(target)
        serialize_memory_address(target, address)
        self.value = value
        self.target = target
        self.address = address

    @override
    def copy(self) -> Self:
        return type(self)(self.value, self.target, self.address)

    @override
    def to_mlog(self) -> Mlog:
        return (
            f"write {serialize(self.value)} {serialize_target(self.target)} "
            f"{serialize_memory_address(self.target, self.address)}"
        )
