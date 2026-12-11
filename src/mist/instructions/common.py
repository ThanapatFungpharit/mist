from abc import abstractmethod
from typing import Self, override

from mist.instructions.operands import Mlog


class Instruction:
    """Base class for all mlog instructions. Not an ``ABC``: mypyc can't
    compile a dataclass under one; mypy still rejects an instance of a class
    that leaves ``to_mlog`` abstract."""

    __slots__ = ()

    @abstractmethod
    def to_mlog(self) -> Mlog:
        """Serialize this instruction into mlog."""
        raise NotImplementedError

    def copy(self) -> Self:
        """A new instruction equal to this one. Rewrites and tail
        duplication need a distinct object: code generation keys lines by
        ``id``. A copy goes through the constructor because a class compiled
        by mypyc can't be made without running ``__init__``, which
        ``copy.copy`` tries. A class whose constructor takes operands
        overrides this to pass them back."""
        return type(self)()

    @override
    def __str__(self) -> str:
        return self.to_mlog()

    @override
    def __repr__(self) -> str:
        return f"<{type(self).__name__} {self.to_mlog()!r}>"
