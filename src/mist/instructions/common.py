from abc import ABC, abstractmethod

from mist.instructions.operands import Mlog


class Instruction(ABC):
    """Base class for all mlog instructions."""

    __slots__ = ()

    @abstractmethod
    def to_mlog(self) -> Mlog:
        """Serialize this instruction into mlog."""

    def __str__(self) -> str:
        return self.to_mlog()

    def __repr__(self) -> str:
        return f"<{type(self).__name__} {self.to_mlog()!r}>"
