"""Semantic types (SEMANTICS.md §2)."""

from dataclasses import dataclass
from typing import override


@dataclass(frozen=True, slots=True)
class Type:
    @override
    def __str__(self) -> str:
        raise NotImplementedError


@dataclass(frozen=True, slots=True)
class Prim(Type):
    """A built-in type without parameters: ``number``, ``Item``, ``()``, …"""

    name: str

    @override
    def __str__(self) -> str:
        return self.name


@dataclass(frozen=True, slots=True)
class ArrayType(Type):
    element: Type
    size: int

    @override
    def __str__(self) -> str:
        return f"Array<{self.element}, {self.size}>"


@dataclass(frozen=True, slots=True)
class RefType(Type):
    inner: Type
    mutable: bool

    @override
    def __str__(self) -> str:
        return ("&mut " if self.mutable else "&") + str(self.inner)


@dataclass(frozen=True, slots=True)
class StructType(Type):
    name: str

    @override
    def __str__(self) -> str:
        return self.name


@dataclass(frozen=True, slots=True)
class EnumType(Type):
    name: str

    @override
    def __str__(self) -> str:
        return self.name


@dataclass(frozen=True, slots=True)
class ErrorType(Type):
    """The type of an expression that already produced an error.

    It is compatible with every type, so one mistake is reported once
    (SEMANTICS.md S15).
    """

    @override
    def __str__(self) -> str:
        return "{error}"


@dataclass(frozen=True, slots=True)
class NeverType(Type):
    """The type of code that never finishes normally (``return``, ``break``,
    ``continue``). It fits any expected type (SEMANTICS.md §3.3)."""

    @override
    def __str__(self) -> str:
        return "!"


NUMBER = Prim("number")
BOOL = Prim("bool")
STR = Prim("str")
UNIT = Prim("()")
ITEM = Prim("Item")
LIQUID = Prim("Liquid")
UNIT_TYPE = Prim("UnitType")
BLOCK = Prim("Block")
TEAM = Prim("Team")
UNIT_REF = Prim("Unit")
BUILDING = Prim("Building")
NULL = Prim("null")
ERROR = ErrorType()
NEVER = NeverType()

BUILTIN_TYPES: dict[str, Type] = {
    t.name: t
    for t in (
        NUMBER,
        BOOL,
        STR,
        ITEM,
        LIQUID,
        UNIT_TYPE,
        BLOCK,
        TEAM,
        UNIT_REF,
        BUILDING,
    )
}

CONTENT_TYPES = frozenset({ITEM, LIQUID, UNIT_TYPE, BLOCK, TEAM})
SHARED_TYPES = frozenset({NUMBER, BOOL, STR, UNIT_REF, BUILDING, *CONTENT_TYPES})
"""What an exported or remote variable can hold (MINDUSTRY.md W6)."""


def is_copy(t: Type) -> bool:
    """Copy types are copied on use; structs and arrays move (SEMANTICS.md S12)."""
    return not isinstance(t, (StructType, ArrayType))


def is_equatable(t: Type) -> bool:
    """Types that ``==`` and ``!=`` accept (SEMANTICS.md S5)."""
    return (
        t in (NUMBER, BOOL, STR, UNIT_REF, BUILDING)
        or t in CONTENT_TYPES
        or isinstance(t, EnumType)
    )


def is_nullable(t: Type) -> bool:
    """Types that hold ``null`` (SEMANTICS.md S16)."""
    return t in (UNIT_REF, BUILDING)


def is_lenient(t: Type) -> bool:
    """Error and never types fit any expected type."""
    return isinstance(t, (ErrorType, NeverType))
