"""Abstract syntax tree for Mist (GRAMMAR.md §3–§6).

Every node records the source span it was parsed from. Spans do not take
part in equality, so trees built by hand compare equal to parsed ones.
"""

from dataclasses import dataclass, field
from enum import StrEnum

from mist.syntax.tokens import NO_SPAN, Span

_node = dataclass(frozen=True, slots=True, kw_only=True)


@_node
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


@_node
class TypeExpr(Node):
    pass


@_node
class NamedType(TypeExpr):
    """``number``, ``Position``, ``Array<number, 4>``."""

    name: str
    args: tuple[TypeExpr | int, ...] = ()


@_node
class RefType(TypeExpr):
    """``&T`` or ``&mut T``."""

    inner: TypeExpr
    mutable: bool = False


@_node
class UnitType(TypeExpr):
    """``()``."""


# Expressions (GRAMMAR.md §6).


@_node
class Expr(Node):
    pass


@_node
class NumberLit(Expr):
    value: int | float


@_node
class StringLit(Expr):
    value: str
    """The decoded text, with escapes already applied."""


@_node
class BoolLit(Expr):
    value: bool


@_node
class NullLit(Expr):
    """``null``: no unit or building (SEMANTICS.md S16)."""


@_node
class ConstantLit(Expr):
    """A Mindustry constant such as ``@copper`` (name without ``@``)."""

    name: str


@_node
class UnitLit(Expr):
    """``()``."""


@_node
class Name(Expr):
    """A plain identifier: a variable or function name."""

    name: str


@_node
class EnumVariant(Expr):
    """``State::Idle``."""

    enum: str
    variant: str


@_node
class FieldInit(Node):
    name: str
    value: Expr


@_node
class StructLit(Expr):
    """``Position { x: 1, y: 2 }``."""

    name: str
    fields: tuple[FieldInit, ...] = ()


@_node
class ArrayLit(Expr):
    """``[a, b, c]``: at least one element."""

    elements: tuple[Expr, ...]


@_node
class ArrayRepeat(Expr):
    """``[value; count]``: ``count`` copies of ``value``."""

    value: Expr
    count: int


@_node
class Unary(Expr):
    op: UnaryOp
    operand: Expr


@_node
class Binary(Expr):
    op: BinaryOp
    left: Expr
    right: Expr


@_node
class Call(Expr):
    callee: Expr
    args: tuple[Expr, ...] = ()


@_node
class FieldAccess(Expr):
    target: Expr
    name: str


@_node
class Index(Expr):
    target: Expr
    index: Expr


@_node
class Block(Expr):
    statements: tuple[Stmt, ...] = ()
    tail: Expr | None = None
    """The final expression without ``;``: the block's value."""


@_node
class If(Expr):
    condition: Expr
    then: Block
    otherwise: Block | If | None = None


@_node
class Bind(Expr):
    """``ubind target as name [release] { body } [else { otherwise }]``: the
    body runs with ``name`` bound to the processor (MINDUSTRY.md W5)."""

    target: Expr
    name: str
    body: Block
    otherwise: Block | None = None
    release: bool = False


@_node
class While(Expr):
    condition: Expr
    body: Block


@_node
class Repeat(Expr):
    """``repeat { body } until condition``: the body runs at least once."""

    body: Block
    condition: Expr


@_node
class For(Expr):
    var: str
    iterable: Expr
    body: Block


# Patterns (GRAMMAR.md §6.7).


@_node
class Pattern(Node):
    pass


@_node
class WildcardPattern(Pattern):
    pass


@_node
class LiteralPattern(Pattern):
    value: NumberLit | StringLit | BoolLit | ConstantLit


@_node
class VariantPattern(Pattern):
    enum: str
    variant: str


@_node
class MatchArm(Node):
    pattern: Pattern
    body: Expr


@_node
class Match(Expr):
    scrutinee: Expr
    arms: tuple[MatchArm, ...] = ()


# Statements (GRAMMAR.md §5).


@_node
class Stmt(Node):
    pass


@_node
class Let(Stmt):
    name: str
    mutable: bool = False
    type: TypeExpr | None = None
    value: Expr | None = None


@_node
class Assign(Stmt):
    target: Expr
    """A place: a Name, a dereference, a field access or an index."""
    op: AssignOp
    value: Expr


@_node
class Return(Stmt):
    value: Expr | None = None


@_node
class Break(Stmt):
    pass


@_node
class Continue(Stmt):
    pass


@_node
class ExprStmt(Stmt):
    expr: Expr
    terminated: bool = True
    """False for a block-like expression statement written without ``;``,
    which must have type ``()`` (GRAMMAR.md §2)."""


# Declarations (GRAMMAR.md §4).


@_node
class Param(Node):
    name: str
    type: TypeExpr


@_node
class Function(Node):
    name: str
    params: tuple[Param, ...]
    return_type: TypeExpr | None
    """``None`` when no ``-> T`` is written: the function returns ``()``."""
    body: Block
    public: bool = False
    inline: bool = False


@_node
class StructField(Node):
    name: str
    type: TypeExpr


@_node
class Struct(Node):
    name: str
    fields: tuple[StructField, ...] = ()
    public: bool = False


@_node
class Enum(Node):
    name: str
    variants: tuple[str, ...] = ()
    public: bool = False


@_node
class Link(Node):
    """``link name = block1;``: a block linked to the processor
    (MINDUSTRY.md W1)."""

    name: str
    block: str


type Item = Function | Struct | Enum | Link


@_node
class Program(Node):
    body: tuple[Item | Stmt, ...] = ()
    """Declarations and top-level statements, in source order (D6)."""
