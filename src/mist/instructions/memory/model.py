from mist.instructions.common import Instruction
from mist.instructions.types import Block, Number


class MemoryInstruction(Instruction):
    """Base class for instructions operating on memory buildings."""

    __slots__ = ("addr", "memory")

    def __init__(self, memory: Block, addr: Number = 0):
        self.memory = memory
        self.addr = addr
