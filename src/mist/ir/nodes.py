"""The intermediate representation (IR.md).

A program is a set of functions. A function is a control-flow graph of basic
blocks in SSA form, with block parameters instead of phi nodes (I1). Values
keep their Mist scalar types (I2). Arrays are storage objects, accessed
through a selected element (I4).

IR objects compare by identity: two values are the same only if they are the
same object.
"""

from __future__ import annotations

from dataclasses import dataclass, field
from enum import StrEnum

from mist.semantics.types import Type

# Types.


@dataclass(frozen=True, slots=True)
class ElemRefType(Type):
    """The type of an element reference made by ``elem`` (I4)."""

    def __str__(self) -> str:
        return "elemref"


ELEM_REF = ElemRefType()


# Operands.


@dataclass(frozen=True, slots=True)
class Range:
    """Numeric range metadata (I8): every value lies in ``[lo, hi]``."""

    lo: float
    hi: float
    integer: bool = False

    def __str__(self) -> str:
        def bound(x: float) -> str:
            return f"{x:g}"

        kind = "int " if self.integer else ""
        return f"{kind}[{bound(self.lo)}, {bound(self.hi)}]"


@dataclass(eq=False)
class Value:
    """An SSA value: defined once, by an instruction or as a block parameter."""

    type: Type
    hint: str = ""
    """A source name, for reading printed IR only. Never emitted (DOCS §5.1)."""
    range: Range | None = None


@dataclass(frozen=True, slots=True)
class Const:
    """A constant. ``value`` is a number, a string or a bool. For an enum
    constant it is the variant name and ``type`` is the enum."""

    value: int | float | str | bool
    type: Type


@dataclass(frozen=True, slots=True)
class Symbol:
    """A built-in MLOG constant such as ``@copper`` or ``@this``. The name
    ``null`` stands for MLOG's ``null``, written without ``@``."""

    name: str
    type: Type


@dataclass(frozen=True, slots=True)
class Undef:
    """No value: an operand on a path where the source never assigned one.
    The checker's definite-assignment rule (S10) means no undef is ever read."""

    type: Type


type Operand = Value | Const | Symbol | Undef


@dataclass(frozen=True, slots=True)
class Scalar:
    """Storage: one processor variable per element (STORAGE.md §5.1)."""

    id: int
    """The number in the elements' names."""


@dataclass(frozen=True, slots=True)
class Memory:
    """Storage: numbers ``base`` to ``base + size - 1`` of a memory block
    (STORAGE.md §5.2)."""

    block: str
    base: int


@dataclass(frozen=True, slots=True)
class Keyed:
    """Storage: element ``i`` is the processor variable named after content
    ``stride * i + phase`` of a ``lookup`` category (STORAGE.md §5.3)."""

    category: str
    stride: int = 1
    phase: int = 0


type Layout = Scalar | Memory | Keyed


@dataclass(eq=False)
class Array:
    """An array object: storage, not an SSA value (I4)."""

    element: Type
    dims: tuple[int, ...]
    hint: str = ""
    layout: Layout | None = None
    """Where the array lives, once storage selection has chosen."""

    @property
    def size(self) -> int:
        n = 1
        for d in self.dims:
            n *= d
        return n


@dataclass(frozen=True, slots=True)
class ArrayShape:
    """The element type and dimensions of an array, without an object."""

    element: Type
    dims: tuple[int, ...]

    def __str__(self) -> str:
        return f"[{self.element}; {', '.join(map(str, self.dims))}]"


# Instructions (I5).


class OpKind(StrEnum):
    """Pure operations. Names follow MLOG's ``op`` where it has one."""

    ADD = "add"
    SUB = "sub"
    MUL = "mul"
    DIV = "div"
    IDIV = "idiv"
    MOD = "mod"
    POW = "pow"
    NEG = "neg"
    EQUAL = "equal"
    NOT_EQUAL = "notEqual"
    LESS_THAN = "lessThan"
    LESS_THAN_EQ = "lessThanEq"
    GREATER_THAN = "greaterThan"
    GREATER_THAN_EQ = "greaterThanEq"
    BIT_AND = "and"
    BIT_OR = "or"
    BIT_XOR = "xor"
    SHL = "shl"
    SHR = "shr"
    BIT_NOT = "not"
    """Bitwise complement: MLOG's ``op not r a 0``, ``~trunc(a)``."""
    NOT = "lnot"
    """Logical negation of a ``bool``. MLOG has no such ``op``; code
    generation chooses its encoding (I2)."""
    # Math functions (SEMANTICS.md S18): MLOG's `op` of the same name.
    # Angles are in degrees, as in MLOG.
    MIN = "min"
    MAX = "max"
    ANGLE = "angle"
    LEN = "len"
    ABS = "abs"
    FLOOR = "floor"
    CEIL = "ceil"
    SQRT = "sqrt"
    SIN = "sin"
    COS = "cos"
    TAN = "tan"
    ASIN = "asin"
    ACOS = "acos"
    ATAN = "atan"
    LOG = "log"
    LOG10 = "log10"


class Cmp(StrEnum):
    """A ``branch`` condition, as in MLOG's ``jump``."""

    EQUAL = "equal"
    NOT_EQUAL = "notEqual"
    LESS_THAN = "lessThan"
    LESS_THAN_EQ = "lessThanEq"
    GREATER_THAN = "greaterThan"
    GREATER_THAN_EQ = "greaterThanEq"

    def negate(self) -> Cmp:
        return _NEGATED[self]


_NEGATED = {
    Cmp.EQUAL: Cmp.NOT_EQUAL,
    Cmp.NOT_EQUAL: Cmp.EQUAL,
    Cmp.LESS_THAN: Cmp.GREATER_THAN_EQ,
    Cmp.LESS_THAN_EQ: Cmp.GREATER_THAN,
    Cmp.GREATER_THAN: Cmp.LESS_THAN_EQ,
    Cmp.GREATER_THAN_EQ: Cmp.LESS_THAN,
}


class Effect(StrEnum):
    """What a Mindustry operation may touch (I7)."""

    PURE = "pure"
    READS = "reads"
    WRITES = "writes"


@dataclass(eq=False)
class Instr:
    def defs(self) -> list[Value]:
        return []

    def uses(self) -> list[Operand]:
        return []

    def replace_uses(self, sub: dict[Value, Operand]) -> None:
        pass


def _sub(x: Operand, sub: dict[Value, Operand]) -> Operand:
    return sub.get(x, x) if isinstance(x, Value) else x


@dataclass(eq=False)
class Copy(Instr):
    dest: Value
    src: Operand

    def defs(self) -> list[Value]:
        return [self.dest]

    def uses(self) -> list[Operand]:
        return [self.src]

    def replace_uses(self, sub: dict[Value, Operand]) -> None:
        self.src = _sub(self.src, sub)


@dataclass(eq=False)
class Op(Instr):
    dest: Value
    kind: OpKind
    args: list[Operand]

    def defs(self) -> list[Value]:
        return [self.dest]

    def uses(self) -> list[Operand]:
        return list(self.args)

    def replace_uses(self, sub: dict[Value, Operand]) -> None:
        self.args = [_sub(a, sub) for a in self.args]


@dataclass(eq=False)
class Elem(Instr):
    """Select one element of an array, with one index per dimension (I4)."""

    dest: Value
    array: Array
    indices: list[Operand]
    checked: bool = True
    """Whether the indices need a run-time bounds check (IR.md §4.2). Range
    analysis clears it when it proves them in range."""

    def defs(self) -> list[Value]:
        return [self.dest]

    def uses(self) -> list[Operand]:
        return list(self.indices)

    def replace_uses(self, sub: dict[Value, Operand]) -> None:
        self.indices = [_sub(i, sub) for i in self.indices]


@dataclass(eq=False)
class Check(Instr):
    """Stop the program unless ``0 <= trunc(index) < size`` (STORAGE.md M3)."""

    index: Operand
    size: int

    def uses(self) -> list[Operand]:
        return [self.index]

    def replace_uses(self, sub: dict[Value, Operand]) -> None:
        self.index = _sub(self.index, sub)


@dataclass(eq=False)
class Slot(Instr):
    """Element ``index`` of a scalarized array: its own variable."""

    dest: Value
    array: Array
    index: int

    def defs(self) -> list[Value]:
        return [self.dest]


@dataclass(eq=False)
class Address(Instr):
    """Number ``offset`` of memory block ``block``."""

    dest: Value
    block: str
    offset: Operand
    array: Array | None = None
    """The array the element belongs to, for call planning (CALLS.md §6)."""

    def defs(self) -> list[Value]:
        return [self.dest]

    def uses(self) -> list[Operand]:
        return [self.offset]

    def replace_uses(self, sub: dict[Value, Operand]) -> None:
        self.offset = _sub(self.offset, sub)


@dataclass(eq=False)
class Key(Instr):
    """The processor variable named by the string ``name``."""

    dest: Value
    name: Operand
    array: Array | None = None
    """The array the element belongs to, for call planning (CALLS.md §6)."""

    def defs(self) -> list[Value]:
        return [self.dest]

    def uses(self) -> list[Operand]:
        return [self.name]

    def replace_uses(self, sub: dict[Value, Operand]) -> None:
        self.name = _sub(self.name, sub)


@dataclass(eq=False)
class Load(Instr):
    dest: Value
    elem: Value

    def defs(self) -> list[Value]:
        return [self.dest]

    def uses(self) -> list[Operand]:
        return [self.elem]

    def replace_uses(self, sub: dict[Value, Operand]) -> None:
        elem = _sub(self.elem, sub)
        assert isinstance(elem, Value)
        self.elem = elem


@dataclass(eq=False)
class Store(Instr):
    elem: Value
    value: Operand

    def uses(self) -> list[Operand]:
        return [self.elem, self.value]

    def replace_uses(self, sub: dict[Value, Operand]) -> None:
        elem = _sub(self.elem, sub)
        assert isinstance(elem, Value)
        self.elem = elem
        self.value = _sub(self.value, sub)


@dataclass(eq=False)
class CopyArray(Instr):
    """Copy a whole array, or the sub-array selected by leading indices."""

    dest: Array
    dest_indices: list[Operand]
    src: Array
    src_indices: list[Operand]

    def uses(self) -> list[Operand]:
        return [*self.dest_indices, *self.src_indices]

    def replace_uses(self, sub: dict[Value, Operand]) -> None:
        self.dest_indices = [_sub(i, sub) for i in self.dest_indices]
        self.src_indices = [_sub(i, sub) for i in self.src_indices]


type Arg = Operand | Array


@dataclass(eq=False)
class Call(Instr):
    """Call a function (I6). ``dests`` receive its results: the return value's
    leaves, then the final values of its ``&mut`` scalar parameters."""

    dests: list[Value | Array]
    function: str
    args: list[Arg]
    tail: bool = False
    """Set by call planning: the caller returns the results right away, so
    code generation forwards its return address (CALLS.md C4)."""

    def defs(self) -> list[Value]:
        return [d for d in self.dests if isinstance(d, Value)]

    def uses(self) -> list[Operand]:
        return [a for a in self.args if not isinstance(a, Array)]

    def replace_uses(self, sub: dict[Value, Operand]) -> None:
        self.args = [a if isinstance(a, Array) else _sub(a, sub) for a in self.args]


@dataclass(eq=False)
class Mindustry(Instr):
    """A Mindustry operation (I7)."""

    dests: list[Value]
    name: str
    args: list[Operand]
    effect: Effect

    def defs(self) -> list[Value]:
        return list(self.dests)

    def uses(self) -> list[Operand]:
        return list(self.args)

    def replace_uses(self, sub: dict[Value, Operand]) -> None:
        self.args = [_sub(a, sub) for a in self.args]


@dataclass(eq=False)
class Save(Instr):
    """Push ``values``, and the return address if ``ret``, onto the stack
    before a call that can re-enter the function (CALLS.md C5). Stops the
    program when the stack is full."""

    values: list[Value]
    ret: bool = True
    arrays: list[Array] = field(default_factory=list)
    """Whole arrays local to the function, saved element by element after
    ``values`` (CALLS.md §6)."""
    checked: bool = True
    """Whether code generation checks for room first; cleared when the
    recursion depth is proved bounded (CALLS.md §6)."""

    def uses(self) -> list[Operand]:
        return list(self.values)

    @property
    def slots(self) -> int:
        return (
            len(self.values) + sum(a.size for a in self.arrays) + (1 if self.ret else 0)
        )


@dataclass(eq=False)
class Restore(Instr):
    """Pop what the matching ``save`` pushed back into the same variables.
    The one instruction that writes values already defined: it comes after
    all optimization (CALLS.md C5)."""

    values: list[Value]
    ret: bool = True
    arrays: list[Array] = field(default_factory=list)

    @property
    def slots(self) -> int:
        return (
            len(self.values) + sum(a.size for a in self.arrays) + (1 if self.ret else 0)
        )


# Terminators.


@dataclass(eq=False)
class Edge:
    """A control-flow edge, with the arguments for the target's parameters."""

    target: Block
    args: list[Operand] = field(default_factory=list)


@dataclass(eq=False)
class Terminator:
    def edges(self) -> list[Edge]:
        return []

    def uses(self) -> list[Operand]:
        return [a for e in self.edges() for a in e.args]

    def replace_uses(self, sub: dict[Value, Operand]) -> None:
        for e in self.edges():
            e.args = [_sub(a, sub) for a in e.args]


@dataclass(eq=False)
class Jump(Terminator):
    edge: Edge

    def edges(self) -> list[Edge]:
        return [self.edge]


@dataclass(eq=False)
class Branch(Terminator):
    """Go to ``then`` if ``left cmp right``, otherwise to ``otherwise``."""

    cmp: Cmp
    left: Operand
    right: Operand
    then: Edge
    otherwise: Edge

    def edges(self) -> list[Edge]:
        return [self.then, self.otherwise]

    def uses(self) -> list[Operand]:
        return [self.left, self.right, *super().uses()]

    def replace_uses(self, sub: dict[Value, Operand]) -> None:
        self.left = _sub(self.left, sub)
        self.right = _sub(self.right, sub)
        super().replace_uses(sub)


@dataclass(eq=False)
class Return(Terminator):
    values: list[Arg]

    def uses(self) -> list[Operand]:
        return [v for v in self.values if not isinstance(v, Array)]

    def replace_uses(self, sub: dict[Value, Operand]) -> None:
        self.values = [v if isinstance(v, Array) else _sub(v, sub) for v in self.values]


@dataclass(eq=False)
class End(Terminator):
    """The entry function is finished; MLOG restarts the program."""


@dataclass(eq=False)
class Unreachable(Terminator):
    pass


# Structure.


@dataclass(eq=False)
class Block:
    params: list[Value] = field(default_factory=list)
    instrs: list[Instr] = field(default_factory=list)
    terminator: Terminator | None = None

    def successors(self) -> list[Block]:
        return [e.target for e in self.terminator.edges()] if self.terminator else []


@dataclass(eq=False)
class Function:
    name: str
    params: list[Value | Array]
    """Scalar parameters and array objects, in order: each Mist parameter's
    leaves (I3), looking through references (I6)."""
    results: list[Type | ArrayShape]
    blocks: list[Block]
    """In order; the first is the entry block. It has no parameters: the
    function's ``params`` are defined on entry."""
    world_effects: bool = False
    """Whether the body may read or change world state (§6 exclusivity)."""
    inline: bool = False
    """Marked ``inline`` in the source: always inlined (CALLS.md C2)."""
    strategy: str | None = None
    """Set by call planning: ``"address"`` or ``"stack"`` (CALLS.md C4)."""

    @property
    def entry(self) -> Block:
        return self.blocks[0]


@dataclass
class StorageInfo:
    """What storage selection decided for the whole program (STORAGE.md)."""

    content: dict[str, tuple[str, ...]]
    """The content names of each ``lookup`` category, in order."""
    declared: frozenset[str] = frozenset()
    """The key names the program declares for keyed arrays."""
    memory: dict[str, int] = field(default_factory=dict)
    """The capacity of each memory block in use."""
    keeps_null: bool = False
    """Whether memory is taken to keep ``null`` (STORAGE.md §8.4)."""
    categories: frozenset[str] = frozenset()
    """The content categories keyed arrays use."""


@dataclass(frozen=True)
class Stack:
    """Where saved values go (CALLS.md C6)."""

    layout: Memory | Keyed
    capacity: int
    """How many values fit."""


@dataclass(eq=False)
class Program:
    functions: dict[str, Function]
    main: Function
    """The entry point: the top-level statements, ending in ``end``."""
    enums: dict[str, tuple[str, ...]] = field(default_factory=dict)
    """Each enum's variants, in order: their encoding as numbers (I2)."""
    stack: Stack | None = None
    """Set by call planning when some call re-enters a function."""
    links: tuple[str, ...] = ()
    """The blocks the program links (MINDUSTRY.md W1)."""
    inlined: dict[str, tuple[int, int]] = field(default_factory=dict)
    """For each inlined function, its call sites inlined and its size then
    (CALLS.md C2), for the size report (CODEGEN.md G6)."""
    storage: StorageInfo | None = None
    """Set by storage selection. From then on no ``elem`` is left, and data
    moves only through ``load``, ``store``, ``copy_array`` and layouts
    shared between arrays: a call's array arguments and results are shapes."""
