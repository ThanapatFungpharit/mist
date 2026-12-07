from abc import ABC, abstractmethod

from mist.instructions.types import Mlog


class Instruction(ABC):
    """Base class for all mlog instructions."""

    __slots__ = ()

    @abstractmethod
    def to_mlog(self) -> Mlog:
        """Serialize this instruction into mlog."""
        ...

    def __str__(self) -> str:
        return self.to_mlog()
