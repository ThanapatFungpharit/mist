from mist.instructions.memory.model import MemoryInstruction
from mist.instructions.types import Block, Mlog, Number, Value, Var
from mist.instructions.utils import serialize_value


class Read(MemoryInstruction):
    """Read a value from a memory block or another supported source.

    Args:
        dest: Variable that receives the read value.
        memory: Source building or special source identifier.
        addr: Address or key identifying the value to read.

    Supported sources:

    - **Memory cells and banks:** Read a value at the specified numeric
      address. Memory cells have 64 addresses (0-63). Memory bank have 512 addresses (0-511).
    - **Other processors:** Read a variable from another processor by
      specifying its name as a string in `addr`.
    - **Strings:** Read a character from the special `"strings"` source.
      The address specifies the character index, and the result is its
      UTF-16 decimal code unit.

    Example:
        `read result cell1 0` reads the value at address 0 of `cell1`.
        `read result processor1 "that_variable"` reads a variable from
        another processor.
        `read result "strings" 0` reads the first character's UTF-16
        code unit from the string source.
    """

    __slots__ = ("dest",)

    def __init__(
        self,
        dest: Var,
        memory: Block,
        addr: Number = 0,
    ):
        super().__init__(memory, addr)
        self.dest = dest

    def to_mlog(self) -> Mlog:
        return f"read {self.dest} {self.memory} {self.addr}"


class Write(MemoryInstruction):
    """Write a value to a memory block or another processor.

    Args:
        value: Value to write.
        memory: Destination building or processor.
        addr: Address or variable name identifying where to write.

    Supported destinations:

    - **Memory cells and banks:** Write the value to the specified numeric
      address. Memory cells have 64 addresses (0-63). Memory bank have 512 addresses (0-511).
    - **Other processors:** Update a variable in another processor by
      specifying its name as a string in `addr`.

    Example:
        `write 10 cell1 0` writes 10 to address 0 of `cell1`.
        `write value processor1 "that_variable"` updates
        `that_variable` in `processor1` with the value of `value`.
    """

    __slots__ = ("value",)

    def __init__(
        self,
        value: Value,
        memory: Block,
        addr: Number = 0,
    ):
        super().__init__(memory, addr)
        self.value = value

    def to_mlog(self) -> Mlog:
        return f"write {serialize_value(self.value)} {self.memory} {self.addr}"
