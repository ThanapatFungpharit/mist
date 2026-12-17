"""Abstract syntax tree for Mist (GRAMMAR.md §3–§6).

Every node records the source span it was parsed from. Spans do not take
part in equality, so trees built by hand compare equal to parsed ones.
"""

from dataclasses import dataclass, field
from enum import StrEnum

from mist.syntax.tokens import NO_SPAN, Span


@dataclass(frozen=True, slots=True, kw_only=True)
class Node:
    span: Span = field(default=NO_SPAN, compare=False, repr=False)


# Operators.


class BinaryOp(StrEnum):
    RANGE = ".."
    OR = "or"
    AND = "and"
    EQ = "=="
    NE = "!="
    LT = "<"
    LE = "<="
    GT = ">"
    GE = ">="
    BIT_OR = "|"
    BIT_XOR = "^"
    BIT_AND = "&"
    SHL = "<<"
    SHR = ">>"
    ADD = "+"
    SUB = "-"
    MUL = "*"
    DIV = "/"
    MOD = "%"
    POW = "**"


class UnaryOp(StrEnum):
    NOT = "not"
    NEG = "-"
    BIT_NOT = "~"
    DEREF = "*"
    BORROW = "&"
    BORROW_MUT = "&mut"


class AssignOp(StrEnum):
    ASSIGN = "="
    ADD = "+="
    SUB = "-="
    MUL = "*="
    DIV = "/="
    MOD = "%="


# Types (GRAMMAR.md §4.3).


@dataclass(frozen=True, slots=True, kw_only=True)
class TypeExpr(Node):
    pass


@dataclass(frozen=True, slots=True, kw_only=True)
class NamedType(TypeExpr):
    """``number``, ``Position``, ``Array<number, 4>``."""

    name: str
    args: tuple[TypeExpr | int, ...] = ()


@dataclass(frozen=True, slots=True, kw_only=True)
class RefType(TypeExpr):
    """``&T`` or ``&mut T``."""

    inner: TypeExpr
    mutable: bool = False


@dataclass(frozen=True, slots=True, kw_only=True)
class UnitType(TypeExpr):
    """``()``."""


# Expressions (GRAMMAR.md §6).


@dataclass(frozen=True, slots=True, kw_only=True)
class Expr(Node):
    pass


@dataclass(frozen=True, slots=True, kw_only=True)
class NumberLit(Expr):
    value: int | float


@dataclass(frozen=True, slots=True, kw_only=True)
class StringLit(Expr):
    value: str
    """The decoded text, with escapes already applied."""


@dataclass(frozen=True, slots=True, kw_only=True)
class BoolLit(Expr):
    value: bool


@dataclass(frozen=True, slots=True, kw_only=True)
class NullLit(Expr):
    """``null``: no unit or building (SEMANTICS.md S16)."""


@dataclass(frozen=True, slots=True, kw_only=True)
class ConstantLit(Expr):
    """A Mindustry constant such as ``@copper`` (name without ``@``)."""

    name: str


@dataclass(frozen=True, slots=True, kw_only=True)
class UnitLit(Expr):
    """``()``."""


@dataclass(frozen=True, slots=True, kw_only=True)
class Name(Expr):
    """A plain identifier: a variable or function name."""

    name: str


@dataclass(frozen=True, slots=True, kw_only=True)
class EnumVariant(Expr):
    """``State::Idle``."""

    enum: str
    variant: str


@dataclass(frozen=True, slots=True, kw_only=True)
class FieldInit(Node):
    name: str
    value: Expr


@dataclass(frozen=True, slots=True, kw_only=True)
class StructLit(Expr):
    """``Position { x: 1, y: 2 }``."""

    name: str
    fields: tuple[FieldInit, ...] = ()


@dataclass(frozen=True, slots=True, kw_only=True)
class ArrayLit(Expr):
    """``[a, b, c]``: at least one element."""

    elements: tuple[Expr, ...]


@dataclass(frozen=True, slots=True, kw_only=True)
class ArrayRepeat(Expr):
    """``[value; count]``: ``count`` copies of ``value``."""

    value: Expr
    count: int


@dataclass(frozen=True, slots=True, kw_only=True)
class Unary(Expr):
    op: UnaryOp
    operand: Expr


@dataclass(frozen=True, slots=True, kw_only=True)
class Binary(Expr):
    op: BinaryOp
    left: Expr
    right: Expr


@dataclass(frozen=True, slots=True, kw_only=True)
class Call(Expr):
    callee: Expr
    args: tuple[Expr, ...] = ()


@dataclass(frozen=True, slots=True, kw_only=True)
class FieldAccess(Expr):
    target: Expr
    name: str


@dataclass(frozen=True, slots=True, kw_only=True)
class Index(Expr):
    target: Expr
    index: Expr


@dataclass(frozen=True, slots=True, kw_only=True)
class Block(Expr):
    statements: tuple[Stmt, ...] = ()
    tail: Expr | None = None
    """The final expression without ``;``: the block's value."""
    unsafe: bool = False
    """Whether it is an ``unsafe`` block: the indices written in it aren't
    checked at run time (SEMANTICS.md S20)."""


@dataclass(frozen=True, slots=True, kw_only=True)
class If(Expr):
    condition: Expr
    then: Block
    otherwise: Block | If | None = None


@dataclass(frozen=True, slots=True, kw_only=True)
class Bind(Expr):
    """``ubind target as name [release] { body } [else { otherwise }]``: the
    body runs with ``name`` bound to the processor (MINDUSTRY.md W5)."""

    target: Expr
    name: str
    body: Block
    otherwise: Block | None = None
    release: bool = False


@dataclass(frozen=True, slots=True, kw_only=True)
class While(Expr):
    condition: Expr
    body: Block


@dataclass(frozen=True, slots=True, kw_only=True)
class Repeat(Expr):
    """``repeat { body } until condition``: the body runs at least once."""

    body: Block
    condition: Expr


@dataclass(frozen=True, slots=True, kw_only=True)
class For(Expr):
    var: str
    iterable: Expr
    body: Block


# Patterns (GRAMMAR.md §6.7).


@dataclass(frozen=True, slots=True, kw_only=True)
class Pattern(Node):
    pass


@dataclass(frozen=True, slots=True, kw_only=True)
class WildcardPattern(Pattern):
    pass


@dataclass(frozen=True, slots=True, kw_only=True)
class LiteralPattern(Pattern):
    value: NumberLit | StringLit | BoolLit | ConstantLit


@dataclass(frozen=True, slots=True, kw_only=True)
class VariantPattern(Pattern):
    enum: str
    variant: str


@dataclass(frozen=True, slots=True, kw_only=True)
class MatchArm(Node):
    pattern: Pattern
    body: Expr


@dataclass(frozen=True, slots=True, kw_only=True)
class Match(Expr):
    scrutinee: Expr
    arms: tuple[MatchArm, ...] = ()


# Statements (GRAMMAR.md §5).


@dataclass(frozen=True, slots=True, kw_only=True)
class Stmt(Node):
    pass


@dataclass(frozen=True, slots=True, kw_only=True)
class Let(Stmt):
    name: str
    mutable: bool = False
    type: TypeExpr | None = None
    value: Expr | None = None


@dataclass(frozen=True, slots=True, kw_only=True)
class Assign(Stmt):
    target: Expr
    """A place: a Name, a dereference, a field access or an index."""
    op: AssignOp
    value: Expr


@dataclass(frozen=True, slots=True, kw_only=True)
class Return(Stmt):
    value: Expr | None = None


@dataclass(frozen=True, slots=True, kw_only=True)
class Break(Stmt):
    pass


@dataclass(frozen=True, slots=True, kw_only=True)
class Continue(Stmt):
    pass


@dataclass(frozen=True, slots=True, kw_only=True)
class ExprStmt(Stmt):
    expr: Expr
    terminated: bool = True
    """False for a block-like expression statement written without ``;``,
    which must have type ``()`` (GRAMMAR.md §2)."""


# Declarations (GRAMMAR.md §4).


@dataclass(frozen=True, slots=True, kw_only=True)
class Param(Node):
    name: str
    type: TypeExpr


@dataclass(frozen=True, slots=True, kw_only=True)
class Function(Node):
    name: str
    params: tuple[Param, ...]
    return_type: TypeExpr | None
    """``None`` when no ``-> T`` is written: the function returns ``()``."""
    body: Block
    public: bool = False
    inline: bool = False


@dataclass(frozen=True, slots=True, kw_only=True)
class StructField(Node):
    name: str
    type: TypeExpr


@dataclass(frozen=True, slots=True, kw_only=True)
class Struct(Node):
    name: str
    fields: tuple[StructField, ...] = ()
    public: bool = False


@dataclass(frozen=True, slots=True, kw_only=True)
class Enum(Node):
    name: str
    variants: tuple[str, ...] = ()
    public: bool = False


@dataclass(frozen=True, slots=True, kw_only=True)
class Link(Node):
    """``link name = block1;``: a block linked to the processor
    (MINDUSTRY.md W1)."""

    name: str
    block: str


@dataclass(frozen=True, slots=True, kw_only=True)
class Export(Node):
    """``export name: T;``: a variable of this processor that other
    processors read and write by name (MINDUSTRY.md W6)."""

    name: str
    type: TypeExpr


@dataclass(frozen=True, slots=True, kw_only=True)
class Remote(Node):
    """``remote name = processor2 { x: T, … }``: a linked processor and the
    variables of it this program reads and writes (MINDUSTRY.md W7)."""

    name: str
    block: str
    fields: tuple[StructField, ...] = ()


type Item = Function | Struct | Enum | Link | Export | Remote


@dataclass(frozen=True, slots=True, kw_only=True)
class AttributeArg(Node):
    """``name = value`` in an attribute's arguments."""

    name: str
    value: int | float


@dataclass(frozen=True, slots=True, kw_only=True)
class Attribute(Node):
    """``#[name(arg = value, …)]`` at the top of the file (GRAMMAR.md D17)."""

    name: str
    args: tuple[AttributeArg, ...] = ()


@dataclass(frozen=True, slots=True, kw_only=True)
class Program(Node):
    body: tuple[Item | Stmt, ...] = ()
    """Declarations and top-level statements, in source order (D6)."""
    attributes: tuple[Attribute, ...] = ()
    """The file's attributes, before everything else (D17)."""
