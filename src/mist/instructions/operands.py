"""Operand model for MLOG instructions.

Every operand an instruction can take is either a Python literal
(``int``, ``float``, ``bool``, ``None``) or an instance of an
:class:`Operand` subclass. Each operand kind is a real runtime class, so
instructions can validate their operands and serialization never relies on
static-only type aliases.

The operand kinds follow the distinctions in DOCS.md §7.2:

- **Values**: anything readable (literals, :class:`Var`, :class:`String`,
  content constants, :class:`Builtin`, :class:`Property`).
- **Processor-variable operands**: :class:`Var`, and writable builtins
  such as ``@counter`` (:data:`COUNTER`).
- **Memory operands**: a target (:class:`Building`, a :class:`Var` holding a
  building, or :data:`THIS`) plus an address. Memory blocks take numeric
  addresses. ``@this`` and other processors take string keys (§5.5).
- **Dynamic variable keys**: a :class:`String` literal or a :class:`Var`
  holding a string.
- **Addresses**: jump targets, a line number or a :class:`Label`.
"""

import math
import re
from abc import abstractmethod
from dataclasses import dataclass, field
from enum import StrEnum
from typing import override

from mist.numbers import Number, spell

type Mlog = str

_IDENTIFIER = re.compile(r"[A-Za-z_][A-Za-z0-9_.]*")
_RESERVED = frozenset({"true", "false", "null"})


def _check_identifier(name: object, kind: str) -> None:
    """Reject names that would not parse back as a single MLOG identifier.

    MLOG splits tokens on whitespace, starts comments with ``#``, separates
    statements with ``;``, delimits strings with ``"``, reserves the ``@``
    prefix for builtins, and parses a leading digit or sign as a number.
    A conservative identifier grammar avoids all of those cases.
    """
    if not isinstance(name, str):
        raise TypeError(f"{kind} name must be a str, got {type(name).__name__}")
    if not _IDENTIFIER.fullmatch(name):
        raise ValueError(f"Invalid {kind} name: {name!r}")
    if name in _RESERVED:
        raise ValueError(f"{kind} name {name!r} is a reserved MLOG constant")


class Operand:
    """Base class for every non-literal MLOG operand. Not an ``ABC``, as
    ``Instruction`` isn't."""

    __slots__ = ()

    @abstractmethod
    def to_mlog(self) -> Mlog:
        """Serialize this operand into MLOG."""
        raise NotImplementedError

    @override
    def __str__(self) -> str:
        return self.to_mlog()


@dataclass(frozen=True, slots=True)
class Var(Operand):
    """A processor variable, e.g. ``result``."""

    name: str

    def __post_init__(self) -> None:
        _check_identifier(self.name, "variable")

    @override
    def to_mlog(self) -> Mlog:
        return self.name


@dataclass(frozen=True, slots=True)
class ContentName(Var):
    """A content name used as a variable name, which may have a dash
    (``phase-fabric``): a key of a keyed array, declared by a ``draw``
    (CODEGEN.md §8)."""

    @override
    def __post_init__(self) -> None:
        """Any name the game gives content is taken as it is."""


@dataclass(frozen=True, slots=True)
class Building(Operand):
    """A building linked to the processor, e.g. ``cell1`` or ``message1``."""

    name: str

    def __post_init__(self) -> None:
        _check_identifier(self.name, "building")

    @override
    def to_mlog(self) -> Mlog:
        return self.name


@dataclass(frozen=True, slots=True)
class Builtin(Operand):
    """A processor builtin variable, e.g. ``@this`` or ``@counter``."""

    name: str
    writable: bool = field(default=False, compare=False)

    def __post_init__(self) -> None:
        _check_identifier(self.name, "builtin")

    @override
    def to_mlog(self) -> Mlog:
        return f"@{self.name}"


THIS = Builtin("this")
COUNTER = Builtin("counter", writable=True)
UNIT = Builtin("unit")
TIME = Builtin("time")
TICK = Builtin("tick")
IPT = Builtin("ipt")
LINKS = Builtin("links")
THIS_X = Builtin("thisx")
THIS_Y = Builtin("thisy")


@dataclass(frozen=True, slots=True)
class Property(Operand):
    """A sensable property, e.g. ``@name`` or ``@health``."""

    name: str

    def __post_init__(self) -> None:
        _check_identifier(self.name, "property")

    @override
    def to_mlog(self) -> Mlog:
        return f"@{self.name}"


NAME = Property("name")


@dataclass(frozen=True, slots=True)
class String(Operand):
    """A string literal.

    MLOG string literals support three escapes: ``\\\\`` for a backslash and
    ``\\"`` for a quote (both confirmed in game), and ``\\n`` for a newline.
    Backslashes are escaped first, so text such as a backslash followed by
    ``n`` is not turned into a newline.
    """

    text: str

    def __post_init__(self) -> None:
        if not isinstance(self.text, str):
            raise TypeError(
                f"String text must be a str, got {type(self.text).__name__}"
            )
        if "\r" in self.text:
            raise ValueError(
                f"MLOG string literals cannot contain carriage returns: {self.text!r}"
            )

    @override
    def to_mlog(self) -> Mlog:
        escaped = (
            self.text.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n")
        )
        return f'"{escaped}"'


class LookupCategory(StrEnum):
    """Content categories accepted by ``lookup``."""

    BLOCK = "block"
    UNIT = "unit"
    ITEM = "item"
    LIQUID = "liquid"
    TEAM = "team"


@dataclass(frozen=True, slots=True)
class Content(Operand):
    """A content constant such as ``@copper``. Use a concrete subclass."""

    name: str

    @property
    def category(self) -> LookupCategory:
        """The ``lookup`` category of this kind of content. A property, not
        a class constant: mypyc makes a class constant that a subclass of a
        frozen dataclass sets a read-only attribute."""
        raise NotImplementedError

    def __post_init__(self) -> None:
        if type(self) is Content:
            raise TypeError("Use a concrete content type such as Item or Liquid")
        if not isinstance(self.name, str) or not re.fullmatch(
            r"[a-z0-9][a-z0-9-]*", self.name
        ):
            raise ValueError(f"Invalid content name: {self.name!r}")

    @override
    def to_mlog(self) -> Mlog:
        return f"@{self.name}"


@dataclass(frozen=True, slots=True)
class Item(Content):
    """An item type, e.g. ``@copper``."""

    @property
    @override
    def category(self) -> LookupCategory:
        return LookupCategory.ITEM


@dataclass(frozen=True, slots=True)
class Liquid(Content):
    """A liquid type, e.g. ``@water``."""

    @property
    @override
    def category(self) -> LookupCategory:
        return LookupCategory.LIQUID


@dataclass(frozen=True, slots=True)
class UnitType(Content):
    """A unit type, e.g. ``@poly``. A unit *instance* is held in a :class:`Var`."""

    @property
    @override
    def category(self) -> LookupCategory:
        return LookupCategory.UNIT


@dataclass(frozen=True, slots=True)
class BlockType(Content):
    """A block type, e.g. ``@router``. A placed block is a :class:`Building`."""

    @property
    @override
    def category(self) -> LookupCategory:
        return LookupCategory.BLOCK


@dataclass(frozen=True, slots=True)
class Team(Content):
    """A team, e.g. ``@sharded``."""

    @property
    @override
    def category(self) -> LookupCategory:
        return LookupCategory.TEAM


@dataclass(frozen=True, slots=True)
class Label:
    """A named jump target. MLOG resolves ``name:`` labels natively."""

    name: str

    def __post_init__(self) -> None:
        _check_identifier(self.name, "label")

    def to_mlog(self) -> Mlog:
        return self.name

    @override
    def __str__(self) -> str:
        return self.name


type Literal = int | float | bool | None
type Value = Operand | Literal
"""Any readable operand."""

type Dest = Var | Builtin
"""A writable processor-variable operand (``Var`` or ``@counter``)."""

type MemoryTarget = Building | Var | Builtin
"""A memory block, a variable holding a building, or ``@this``."""

type Key = String | Var
"""A dynamic variable key: a string literal or a variable holding a string."""

type MemoryAddress = int | float | Var | String
"""A numeric memory address or a dynamic variable key."""

type Address = int | Label
"""A jump target: a line number or a label."""


def _format_number(value: Number) -> Mlog:
    if isinstance(value, int):
        return str(value)
    if not math.isfinite(value):
        raise ValueError(f"MLOG numbers must be finite, got {value!r}")
    if value.is_integer() and abs(value) <= 2**53:
        return str(int(value))
    # Plain decimal notation the game reads back as exactly this number
    # (``mist.numbers``), avoiding exponent forms such as 1e-07.
    text = spell(value)
    if text is None:
        raise ValueError(f"no MLOG literal reads back as exactly {value!r}")
    return text


def serialize(value: Value) -> Mlog:
    """Serialize any readable operand into MLOG."""
    if isinstance(value, Operand):
        return value.to_mlog()
    if value is None:
        return "null"
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, (int, float)):
        return _format_number(value)
    raise TypeError(f"Unsupported MLOG operand: {type(value).__name__}")


def serialize_dest(value: Dest) -> Mlog:
    """Serialize an operand that an instruction writes to."""
    if isinstance(value, Var):
        return value.to_mlog()
    if isinstance(value, Builtin) and value.writable:
        return value.to_mlog()
    raise TypeError(f"Not a writable MLOG variable: {value!r}")


def serialize_building(value: Building | Var) -> Mlog:
    """Serialize an operand that must refer to a building."""
    if isinstance(value, (Building, Var)):
        return value.to_mlog()
    raise TypeError(f"Expected a building or a variable holding one: {value!r}")


def serialize_target(value: MemoryTarget) -> Mlog:
    """Serialize the target of a ``read``/``write``."""
    if isinstance(value, (Building, Var)) or value == THIS:
        return value.to_mlog()
    raise TypeError(f"Invalid memory target: {value!r}")


def serialize_memory_address(target: MemoryTarget, address: MemoryAddress) -> Mlog:
    """Serialize a ``read``/``write`` address, checking it suits the target.

    ``@this`` can only be addressed by a string key (§5.5): a literal string
    or a variable holding one.
    """
    if target == THIS and not isinstance(address, (String, Var)):
        raise TypeError(
            f"@this must be addressed by a string key or variable, got {address!r}"
        )
    if isinstance(address, (String, Var)):
        return address.to_mlog()
    if isinstance(address, (int, float)) and not isinstance(address, bool):
        return _format_number(address)
    raise TypeError(f"Invalid memory address: {address!r}")


def serialize_address(value: Address) -> Mlog:
    """Serialize a jump target."""
    if isinstance(value, Label):
        return value.to_mlog()
    if isinstance(value, int) and not isinstance(value, bool):
        if value < 0:
            raise ValueError(f"Jump target must be non-negative, got {value}")
        return str(value)
    raise TypeError(f"Invalid jump target: {value!r}")


def check_keyword[E: StrEnum](value: E, kind: type[E]) -> E:
    """Return ``value``, a member of ``kind``, or raise ``TypeError``.

    A plain string is rejected, not converted: compiled code (mypyc) rejects
    it at the call already, and both builds must behave the same.
    """
    if not isinstance(value, kind):
        raise TypeError(f"Expected a {kind.__name__}, got {value!r}")
    return value


def serialize_keyword(value: StrEnum) -> Mlog:
    """Serialize an instruction sub-keyword such as a lookup category."""
    if isinstance(value, StrEnum):
        return value.value
    raise TypeError(f"Expected a keyword enum, got {value!r}")
