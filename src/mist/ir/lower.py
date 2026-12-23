"""Lower a checked program to IR (IR.md §8).

SSA is built while walking the AST, with the algorithm of Braun et al.,
"Simple and Efficient Construction of Static Single Assignment Form" (2013).
Every scalar a source binding holds is a *variable*, keyed by the binding and
a field path (I3). Arrays are storage objects, one per array-typed leaf (I4).

Lowering relies on the checker's ``Analysis`` (types, resolved names and
bindings, by node identity) and only runs on programs without errors.
"""

from __future__ import annotations

import math
from collections.abc import Generator
from dataclasses import dataclass, field
from itertools import repeat

from mist.ir.nodes import (
    ELEM_REF,
    Array,
    ArrayShape,
    Block,
    Branch,
    Call,
    Cmp,
    Const,
    CopyArray,
    Edge,
    Effect,
    Elem,
    End,
    Function,
    Instr,
    Jump,
    Load,
    Mindustry,
    Op,
    Operand,
    OpKind,
    Program,
    Range,
    Return,
    Store,
    Symbol,
    Terminator,
    Undef,
    Unreachable,
    Value,
)
from mist.semantics.checker import Analysis, Binding, FunctionSig
from mist.semantics.mindustry import (
    EXPORT_READ,
    EXPORT_WRITE,
    MATH_FUNCTIONS,
    MATH_OPS,
    TEAM_OF,
    Operation,
)
from mist.semantics.types import (
    BOOL,
    BUILDING,
    CONTENT_TYPES,
    NUMBER,
    STR,
    TEAM,
    UNIT,
    UNIT_REF,
    ArrayType,
    EnumType,
    NeverType,
    RefType,
    StructType,
    Type,
)
from mist.syntax import ast
from mist.syntax.ast import AssignOp, BinaryOp, UnaryOp

_FIXED_BUILTINS = frozenset(
    {
        "this",
        "thisx",
        "thisy",
        "ipt",
        "mapw",
        "maph",
        "blockCount",
        "unitCount",
        "itemCount",
        "liquidCount",
    }
)
"""Built-in variables that don't change while a processor runs."""

_MATH_CONSTANTS: dict[str, float] = {
    "pi": 3.1415927410125732,
    "e": 2.7182817459106445,
    "degToRad": 0.01745329238474369,
    "radToDeg": 57.2957763671875,
}
"""Built-ins that are numbers, as the game holds them: Java floats
(``arc.math.Mathf``), widened to doubles (SEMANTICS.md S4)."""


_Reads = Generator[tuple[object, Block], Operand, Operand]
"""A step of SSA construction: yields each ``(variable, block)`` it reads,
is sent the value read, and returns its result (``_Lowerer._run``)."""


def is_fixed(symbol: Symbol) -> bool:
    """Whether ``symbol`` names the same value for the whole run: content,
    teams and a few built-ins. Others, such as ``@unit`` (changed by
    ``ubind``) and ``@time``, are read with a ``reads`` operation."""
    return symbol.type in CONTENT_TYPES or symbol.name in _FIXED_BUILTINS


class LoweringError(Exception):
    """A construct the lowering doesn't support yet."""


# Leaves (I3, I4).


@dataclass(frozen=True, slots=True)
class Leaf:
    """One scalar or array a value of some type is made of."""

    path: tuple[str, ...]
    """Field names from the root value."""
    type: Type
    """The scalar type, or the element type of an array leaf."""
    dims: tuple[int, ...] = ()
    """Empty for a scalar leaf."""


def leaves(
    t: Type, analysis: Analysis, memo: dict[Type, list[Leaf]] | None = None
) -> list[Leaf]:
    """The leaves of a value of type ``t``, in declaration order.

    The types inside ``t`` are visited with a stack of their own, not by
    recursion: structs may nest as deep as their declarations go (GRAMMAR.md
    D16). ``memo`` keeps the leaves of every type visited, for later calls."""
    if memo is None:
        memo = {}
    stack = [t]
    while stack:
        u = stack[-1]
        if u in memo:
            stack.pop()
            continue
        missing = [p for p in _parts(u, analysis) if p not in memo]
        if missing:
            stack.extend(missing)
            continue
        stack.pop()
        memo[u] = _leaves_of(u, analysis, memo)
    return list(memo[t])


def _parts(t: Type, analysis: Analysis) -> list[Type]:
    """The types a value of type ``t`` is made of, one level down."""
    match t:
        case RefType(inner=inner):
            return [inner]
        case StructType(name=name):
            return list(analysis.structs[name].fields.values())
        case ArrayType(element=element):
            return [element]
    return []


def _leaves_of(t: Type, analysis: Analysis, memo: dict[Type, list[Leaf]]) -> list[Leaf]:
    """The leaves of ``t``, from those of its parts in ``memo``."""
    match t:
        case RefType(inner=inner):
            return memo[inner]
        case StructType(name=name):
            out: list[Leaf] = []
            for f, ft in analysis.structs[name].fields.items():
                out.extend(
                    Leaf((f, *leaf.path), leaf.type, leaf.dims) for leaf in memo[ft]
                )
            return out
        case ArrayType(element=element, size=size):
            return [
                Leaf(leaf.path, leaf.type, (size, *leaf.dims)) for leaf in memo[element]
            ]
        case NeverType():
            return []
    if t == UNIT:
        return []
    return [Leaf((), t)]


type Item = Operand | Array
"""One leaf of a lowered value: a scalar operand or a whole array."""


# Places.


@dataclass(frozen=True)
class Shared:
    """A variable read and written by name: this processor's exported
    variable when ``processor`` is ``None``, else a remote processor's
    (MINDUSTRY.md W6, W7)."""

    processor: Operand | None
    name: str


@dataclass
class PlaceLeaf:
    """One leaf of a place: a variable, (part of) an array, or a fixed value
    when the place is a part of a temporary."""

    path: tuple[str, ...]
    type: Type
    var: object | None = None
    array: Array | None = None
    indices: tuple[Operand, ...] = ()
    value: Operand | None = None
    shared: Shared | None = None

    @property
    def rest(self) -> tuple[int, ...]:
        """The dimensions not yet indexed."""
        return self.array.dims[len(self.indices) :] if self.array else ()


@dataclass
class Access:
    """A resolved place leaf, ready to read or write: the ``elem`` of a full
    array index is made once, here (I4)."""

    type: Type
    var: object | None = None
    elem: Value | None = None
    array: Array | None = None
    indices: tuple[Operand, ...] = ()
    value: Operand | None = None
    shared: Shared | None = None


# The builder.


@dataclass
class _Loop:
    continue_to: Block
    break_to: Block


@dataclass
class _Body:
    """State for lowering one function body."""

    blocks: list[Block] = field(default_factory=list)
    block: Block | None = None
    defs: dict[object, dict[Block, Operand]] = field(default_factory=dict)
    var_types: dict[object, Type] = field(default_factory=dict)
    var_hints: dict[object, str] = field(default_factory=dict)
    sealed: set[Block] = field(default_factory=set)
    incomplete: dict[Block, list[tuple[object, Value]]] = field(default_factory=dict)
    preds: dict[Block, list[Block]] = field(default_factory=dict)
    edge_args: dict[Edge, dict[Value, Operand]] = field(default_factory=dict)
    param_vars: dict[Value, object] = field(default_factory=dict)
    loops: list[_Loop] = field(default_factory=list)
    release: tuple[Value, int] | None = None
    """The unit a `ubind … release` block unbinds, and the number of loops
    outside it: an exit past the block unbinds too (MINDUSTRY.md W5)."""

    def reachable(self) -> bool:
        """Whether code lowered now runs: lowering a ``return``, ``break``
        or ``continue`` ends the block, so ``block`` is ``None`` after one.
        A method rather than ``block is not None``, which a type checker
        would narrow across the calls that end the block."""
        return self.block is not None


class _Lowerer:
    def __init__(self, analysis: Analysis, unsafe: bool = False):
        self.analysis = analysis
        self.b = _Body()
        self.arrays: dict[tuple[Binding, tuple[str, ...]], Array] = {}
        self.temps: set[Array] = set()
        """Arrays made for one value only, that a binding may adopt."""
        self.sig: FunctionSig | None = None
        self.mut_params: list[Binding] = []
        self.leaf_memo: dict[Type, list[Leaf]] = {}
        self.unsafe = unsafe
        """Whether what is lowered now is inside an ``unsafe`` block, or the
        whole program counts as one (SEMANTICS.md S20)."""

    # Types and leaves.

    def type_of(self, expr: ast.Expr) -> Type:
        return self.analysis.types[id(expr)]

    def leaves(self, t: Type) -> list[Leaf]:
        return leaves(t, self.analysis, self.leaf_memo)

    def undef(self, t: Type) -> list[Item]:
        return [
            Undef(leaf.type) if not leaf.dims else self.temp_array(leaf)
            for leaf in self.leaves(t)
        ]

    def temp_array(self, leaf: Leaf, hint: str = "") -> Array:
        a = Array(leaf.type, leaf.dims, hint)
        self.temps.add(a)
        return a

    # Blocks and SSA (Braun et al.).

    def new_block(self) -> Block:
        block = Block()
        self.b.blocks.append(block)
        self.b.preds[block] = []
        self.b.incomplete[block] = []
        return block

    def emit(self, instr: Instr) -> None:
        if self.unsafe and isinstance(instr, Elem):
            instr.checked, instr.unsafe = False, True  # (SEMANTICS.md S20)
        elif self.unsafe and isinstance(instr, CopyArray):
            instr.unsafe = True
        if self.b.block is not None:
            self.b.block.instrs.append(instr)

    def terminate(self, term: Terminator) -> None:
        block = self.b.block
        if block is None:
            return
        block.terminator = term
        for edge in term.edges():
            self.b.edge_args.setdefault(edge, {})
            self.b.preds[edge.target].append(block)
        self.b.block = None
        for edge in term.edges():
            if edge.target in self.b.sealed:
                # Every parameter of a sealed block needs an argument now.
                for p in edge.target.params:
                    if p in self.b.param_vars:
                        self.b.edge_args[edge][p] = self.read_var(
                            self.b.param_vars[p], block
                        )

    def jump(self, target: Block, args: dict[Value, Operand] | None = None) -> None:
        if self.b.block is None:
            return
        edge = Edge(target)
        self.b.edge_args[edge] = dict(args or {})
        self.terminate(Jump(edge))

    def branch(
        self, cmp: Cmp, left: Operand, right: Operand, then: Block, otherwise: Block
    ) -> None:
        self.terminate(Branch(cmp, left, right, Edge(then), Edge(otherwise)))

    def seal(self, block: Block) -> None:
        if block in self.b.sealed:
            return
        self.b.sealed.add(block)
        pending = self.b.incomplete[block]
        i = 0
        while i < len(pending):
            var, param = pending[i]
            self._run(self.add_param_args(block, var, param))
            i += 1
        pending.clear()

    def declare_var(self, var: object, t: Type, hint: str = "") -> None:
        self.b.var_types[var] = t
        self.b.var_hints[var] = hint

    def write_var(
        self, var: object, value: Operand, block: Block | None = None
    ) -> None:
        block = block or self.b.block
        if block is None:
            return
        if isinstance(value, Value) and not value.hint:
            value.hint = self.b.var_hints.get(var, "")
        self.b.defs.setdefault(var, {})[block] = value

    def read_var(self, var: object, block: Block | None = None) -> Operand:
        block = block or self.b.block
        if block is None:
            return Undef(self.b.var_types[var])
        defs = self.b.defs.setdefault(var, {})
        if block in defs:
            return defs[block]
        return self._run(self.read_var_before(var, block))

    def new_param(self, block: Block, var: object) -> Value:
        param = Value(self.b.var_types[var], self.b.var_hints.get(var, ""))
        block.params.append(param)
        self.b.param_vars[param] = var
        return param

    # SSA construction reads a variable back through the blocks before it,
    # one block per step, so a long chain of blocks, from a long `and` chain
    # or many `if`s in a row, would exhaust Python's recursion. Each step is
    # a generator that yields the read it needs, and `_run` keeps the steps
    # on a stack of its own: the same reads, in the same order.

    def read_var_before(self, var: object, block: Block) -> _Reads:
        """Read ``var`` in ``block``, which doesn't define it. Yields
        ``(var, pred)`` for each read of a predecessor, sent its value."""
        value: Operand
        preds = self.b.preds[block]
        if block not in self.b.sealed:
            value = self.new_param(block, var)
            self.b.incomplete[block].append((var, value))
        elif len(preds) == 1:
            value = yield var, preds[0]
        elif not preds:
            value = Undef(self.b.var_types[var])
        else:
            value = self.new_param(block, var)
            self.write_var(var, value, block)
            yield from self.add_param_args(block, var, value)
        self.write_var(var, value, block)
        return value

    def add_param_args(self, block: Block, var: object, param: Value) -> _Reads:
        for pred in list(self.b.preds[block]):
            assert pred.terminator is not None
            value = yield var, pred
            for edge in pred.terminator.edges():
                if edge.target is block:
                    self.b.edge_args[edge][param] = value
        return param

    def _run(self, step: _Reads) -> Operand:
        """Run a step of SSA construction and every read it needs, each to
        the end before the step that needed it goes on, as calls would."""
        stack = [step]
        try:
            var, block = next(step)
        except StopIteration as done:
            result: Operand = done.value
            return result
        value: Operand
        while True:
            # `stack[-1]` needs `var` in `block`.
            defs = self.b.defs.setdefault(var, {})
            if block in defs:
                value = defs[block]
            else:
                inner = self.read_var_before(var, block)
                try:
                    var, block = next(inner)
                    stack.append(inner)
                    continue
                except StopIteration as done:
                    value = done.value
            while True:
                try:
                    var, block = stack[-1].send(value)
                    break
                except StopIteration as done:
                    stack.pop()
                    value = done.value
                    if not stack:
                        return value

    # Functions.

    def function(self, node: ast.Function) -> Function:
        sig = self.analysis.functions[node.name]
        self.sig = sig
        self.b = _Body()
        entry = self.new_block()
        self.seal(entry)
        self.b.block = entry
        params: list[Value | Array] = []
        self.mut_params = []
        for p in node.params:
            binding = self.analysis.bindings[id(p)]
            if isinstance(binding.type, RefType) and binding.type.mutable:
                self.mut_params.append(binding)
            params.extend(self.bind_params(binding))
        results: list[Type | ArrayShape] = [
            ArrayShape(leaf.type, leaf.dims) if leaf.dims else leaf.type
            for leaf in self.leaves(sig.returns)
        ]
        for binding in self.mut_params:
            results.extend(
                leaf.type for leaf in self.leaves(binding.type) if not leaf.dims
            )
        items = self.expr(node.body)
        self.ret(items)
        f = Function(node.name, params, results, self.b.blocks)
        f.inline = node.inline
        return self.finish(f)

    def bind_params(self, binding: Binding) -> list[Value | Array]:
        out: list[Value | Array] = []
        for leaf in self.leaves(binding.type):
            hint = ".".join((binding.name, *leaf.path))
            if leaf.dims:
                a = Array(leaf.type, leaf.dims, hint)
                self.arrays[(binding, leaf.path)] = a
                out.append(a)
            else:
                v = Value(leaf.type, hint)
                var = (binding, leaf.path)
                self.declare_var(var, leaf.type, hint)
                self.write_var(var, v)
                out.append(v)
        return out

    def ret(self, items: list[Item]) -> None:
        values = list(items)
        for binding in self.mut_params:
            for leaf in self.leaves(binding.type):
                if not leaf.dims:
                    values.append(self.read_var((binding, leaf.path)))
        self.terminate(Return(values))

    def main(self, statements: list[ast.Stmt]) -> Function:
        self.sig = None
        self.mut_params = []
        self.b = _Body()
        entry = self.new_block()
        self.seal(entry)
        self.b.block = entry
        for stmt in statements:
            self.stmt(stmt)
        self.terminate(End())
        return self.finish(Function("main", [], [], self.b.blocks))

    def finish(self, f: Function) -> Function:
        """Fill in jump arguments, drop unreachable blocks and trivial block
        parameters."""
        b = self.b
        for block in b.blocks:
            if block.terminator is None:
                # Only blocks nothing jumps to are left open.
                block.terminator = Unreachable()
        # Keep reachable blocks, in reverse postorder: each block comes after
        # the blocks that jump to it, loops aside.
        order: list[Block] = []
        visited: set[Block] = set()
        stack: list[tuple[Block, int]] = [(f.blocks[0], 0)]
        visited.add(f.blocks[0])
        while stack:
            block, i = stack.pop()
            successors = block.successors()[::-1]
            if i < len(successors):
                stack.append((block, i + 1))
                s = successors[i]
                if s not in visited:
                    visited.add(s)
                    stack.append((s, 0))
            else:
                order.append(block)
        f.blocks = order[::-1]

        incoming: dict[Block, list[Edge]] = {block: [] for block in f.blocks}
        for block in f.blocks:
            assert block.terminator is not None
            for edge in block.terminator.edges():
                incoming[edge.target].append(edge)

        sub: dict[Value, Operand] = {}

        def resolve(x: Operand) -> Operand:
            while isinstance(x, Value) and x in sub:
                x = sub[x]
            return x

        changed = True
        while changed:
            changed = False
            for block in f.blocks:
                for p in list(block.params):
                    values = {
                        resolve(b.edge_args[e][p])
                        for e in incoming[block]
                        if p in b.edge_args[e]
                    } - {p}
                    if len(values) == 1:
                        (sub[p],) = values
                        block.params.remove(p)
                        for e in incoming[block]:
                            b.edge_args[e].pop(p, None)
                        changed = True

        resolved = {v: resolve(v) for v in sub}
        for block in f.blocks:
            assert block.terminator is not None
            for edge in block.terminator.edges():
                args = b.edge_args[edge]
                edge.args = [args[p] for p in edge.target.params]
            for instr in block.instrs:
                instr.replace_uses(resolved)
            block.terminator.replace_uses(resolved)
        return f

    # Statements.

    def stmt(self, stmt: ast.Stmt) -> None:
        if self.b.block is None:
            return
        match stmt:
            case ast.Let(value=value):
                binding = self.analysis.bindings[id(stmt)]
                items: list[Item] | None = (
                    self.expr(value) if value is not None else None
                )
                if value is None and id(stmt) in self.analysis.null_init:
                    items = [Symbol("null", binding.type)]
                if self.b.reachable():
                    self.bind(binding, items)
            case ast.Assign(target=target, op=op, value=value):
                items = self.expr(value)
                if not self.b.reachable():
                    return
                accesses = self.resolve(self.place(target))
                if op is AssignOp.ASSIGN:
                    for access, item in zip(accesses, items, strict=True):
                        self.write(access, item)
                else:
                    (access,) = accesses
                    current = self.read(access)
                    (rhs,) = items
                    assert not isinstance(current, Array)
                    assert not isinstance(rhs, Array)
                    result = Value(NUMBER)
                    self.emit(Op(result, _COMPOUND[op], [current, rhs]))
                    self.write(access, result)
            case ast.Return(value=value):
                items = self.expr(value) if value is not None else []
                self.unbind_on_exit(-1)
                self.ret(items)
            case ast.Break():
                self.unbind_on_exit(len(self.b.loops) - 1)
                self.jump(self.b.loops[-1].break_to)
            case ast.Continue():
                self.unbind_on_exit(len(self.b.loops) - 1)
                self.jump(self.b.loops[-1].continue_to)
            case ast.ExprStmt(expr=expr):
                self.expr(expr)

    def bind(self, binding: Binding, items: list[Item] | None) -> None:
        """Declare a binding, with a value or without one."""
        for i, leaf in enumerate(self.leaves(binding.type)):
            hint = ".".join((binding.name, *leaf.path))
            key = (binding, leaf.path)
            if leaf.dims:
                item = items[i] if items is not None else None
                if isinstance(item, Array) and item in self.temps:
                    self.temps.discard(item)
                    item.hint = item.hint or hint
                    self.arrays[key] = item
                    continue
                a = Array(leaf.type, leaf.dims, hint)
                self.arrays[key] = a
                if item is not None:
                    assert isinstance(item, Array)
                    self.emit(CopyArray(a, [], item, []))
            else:
                self.declare_var(key, leaf.type, hint)
                if items is not None:
                    item = items[i]
                    assert not isinstance(item, Array)
                    self.write_var(key, item)

    # Places.

    def place(self, expr: ast.Expr) -> list[PlaceLeaf]:
        """The leaves of a place. A chain of fields and indices, such as
        ``a.b[i].c``, is walked without recursing down it (GRAMMAR.md D16):
        its innermost operand first, then each link outwards, each index
        lowered in that order."""
        spine: list[ast.FieldAccess | ast.Index] = []
        while isinstance(expr, (ast.FieldAccess, ast.Index)):
            spine.append(expr)
            expr = expr.target
        remote = spine[-1] if spine else None
        if (
            isinstance(remote, ast.FieldAccess)
            and isinstance(expr, ast.Name)
            and expr.name in self.analysis.remotes
            and self.link(expr) is not None
        ):
            # A remote processor's variable (MINDUSTRY.md W7).
            shared = Shared(self.scalar(expr), remote.name)
            out = [PlaceLeaf((), self.type_of(remote), shared=shared)]
            spine.pop()
        else:
            out = self.place_operand(expr)
        for link in reversed(spine):
            if isinstance(link, ast.FieldAccess):
                out = [
                    PlaceLeaf(p.path[1:], p.type, p.var, p.array, p.indices, p.value)
                    for p in out
                    if p.path[:1] == (link.name,)
                ]
                continue
            i = self.scalar(link.index)
            indexed = []
            for p in out:
                assert p.array is not None and p.rest
                indexed.append(
                    PlaceLeaf(p.path, p.type, array=p.array, indices=(*p.indices, i))
                )
            out = indexed
        return out

    def place_operand(self, expr: ast.Expr) -> list[PlaceLeaf]:
        """The leaves of a place that is not a field or an index."""
        match expr:
            case ast.Name():
                binding = self.analysis.names[id(expr)]
                assert isinstance(binding, Binding)
                if binding.kind == "export":
                    shared = Shared(None, binding.name)
                    return [PlaceLeaf((), binding.type, shared=shared)]
                out = []
                for leaf in self.leaves(binding.type):
                    key = (binding, leaf.path)
                    if leaf.dims:
                        out.append(
                            PlaceLeaf(leaf.path, leaf.type, array=self.arrays[key])
                        )
                    else:
                        out.append(PlaceLeaf(leaf.path, leaf.type, var=key))
                return out
            case ast.Unary(op=UnaryOp.DEREF, operand=operand):
                return self.place(operand)
        # A temporary value: its leaves can be read, and arrays indexed.
        t = self.type_of(expr)
        items = self.expr(expr)
        out = []
        for leaf, item in zip(self.leaves(t), items, strict=True):
            if isinstance(item, Array):
                out.append(PlaceLeaf(leaf.path, leaf.type, array=item))
            else:
                out.append(PlaceLeaf(leaf.path, leaf.type, value=item))
        return out

    def resolve(self, place: list[PlaceLeaf]) -> list[Access]:
        out = []
        for p in place:
            if p.shared is not None:
                out.append(Access(p.type, shared=p.shared))
            elif p.var is not None:
                out.append(Access(p.type, var=p.var))
            elif p.value is not None:
                out.append(Access(p.type, value=p.value))
            else:
                assert p.array is not None
                if p.rest:
                    out.append(Access(p.type, array=p.array, indices=p.indices))
                else:
                    e = Value(ELEM_REF)
                    self.emit(Elem(e, p.array, list(p.indices)))
                    out.append(Access(p.type, elem=e))
        return out

    def read(self, access: Access) -> Item:
        if access.shared is not None:
            return self.read_shared(access.type, access.shared)
        if access.var is not None:
            return self.read_var(access.var)
        if access.value is not None:
            return access.value
        if access.elem is not None:
            v = Value(access.type)
            self.emit(Load(v, access.elem))
            return v
        assert access.array is not None
        if not access.indices:
            return access.array
        # A sub-array as a value: copy it out.
        rest = access.array.dims[len(access.indices) :]
        a = self.temp_array(Leaf((), access.type, rest))
        self.emit(CopyArray(a, [], access.array, list(access.indices)))
        return a

    def read_shared(self, t: Type, shared: Shared) -> Value:
        """Read a variable another processor may write, afresh each time
        (MINDUSTRY.md W6, W7). A ``bool`` is whatever was written there, or
        ``null``: ``!= 0`` makes it a ``bool``, as for ``sensor`` (W3)."""
        normalize = t == BOOL
        v = Value(NUMBER if normalize else t)
        name = Const(shared.name, STR)
        if shared.processor is None:
            self.emit(Mindustry([v], EXPORT_READ, [name], Effect.READS))
        else:
            args = [shared.processor, name]
            self.emit(Mindustry([v], "Building.read_var", args, Effect.READS))
        if normalize:
            return self.op(OpKind.NOT_EQUAL, BOOL, v, Const(0, NUMBER))
        return v

    def write_shared(self, shared: Shared, item: Operand) -> None:
        name = Const(shared.name, STR)
        if shared.processor is None:
            self.emit(Mindustry([], EXPORT_WRITE, [name, item], Effect.WRITES))
        else:
            args = [shared.processor, name, item]
            self.emit(Mindustry([], "Building.write_var", args, Effect.WRITES))

    def write(self, access: Access, item: Item) -> None:
        if access.shared is not None:
            assert not isinstance(item, Array)
            self.write_shared(access.shared, item)
        elif access.var is not None:
            assert not isinstance(item, Array)
            self.write_var(access.var, item)
        elif access.elem is not None:
            assert not isinstance(item, Array)
            self.emit(Store(access.elem, item))
        else:
            assert access.array is not None and isinstance(item, Array)
            if item is not access.array or access.indices:
                self.emit(CopyArray(access.array, list(access.indices), item, []))

    # Expressions.

    def scalar(self, expr: ast.Expr) -> Operand:
        return self.as_scalar(expr, self.expr(expr))

    def as_scalar(self, expr: ast.Expr, items: list[Item]) -> Operand:
        """The one scalar of ``expr``, lowered to ``items``."""
        if not items:
            # Code after something that never finishes.
            return Undef(self.type_of(expr))
        (item,) = items
        assert not isinstance(item, Array)
        return item

    def expr(self, expr: ast.Expr) -> list[Item]:
        if self.b.block is None:
            return self.undef(self.type_of(expr))
        return self.finished(expr, self.expr_inner(expr))

    def finished(self, expr: ast.Expr, items: list[Item]) -> list[Item]:
        """``items``, just lowered from ``expr``, as its value."""
        if not self.b.reachable():
            # The expression never finishes, so its value is never used.
            return self.undef(self.type_of(expr))
        return items

    def expr_inner(self, expr: ast.Expr) -> list[Item]:
        match expr:
            case ast.NumberLit(value=value):
                return [Const(value, NUMBER)]
            case ast.StringLit(value=value):
                return [Const(value, STR)]
            case ast.BoolLit(value=value):
                return [Const(value, BOOL)]
            case ast.UnitLit():
                return []
            case ast.NullLit():
                return [Symbol("null", UNIT_REF)]
            case ast.ConstantLit(name=name) if name in _MATH_CONSTANTS:
                return [Const(_MATH_CONSTANTS[name], NUMBER)]
            case ast.ConstantLit(name=name):
                symbol = Symbol(name, self.type_of(expr))
                if is_fixed(symbol):
                    return [symbol]
                # A built-in that changes while the program runs, such as
                # @unit or @time: read it once, here.
                v = Value(symbol.type)
                self.emit(Mindustry([v], "builtin", [symbol], Effect.READS))
                return [v]
            case ast.EnumVariant(enum=enum, variant=variant):
                return [Const(variant, EnumType(enum))]
            case ast.Name() if self.link(expr) is not None:
                # A link is its block (MINDUSTRY.md W1); code generation
                # writes the block's name.
                v = Value(BUILDING, expr.name)
                block = Const(self.analysis.links[expr.name], STR)
                self.emit(Mindustry([v], "link", [block], Effect.PURE))
                return [v]
            case ast.Name() | ast.FieldAccess() | ast.Index():
                return [self.read(a) for a in self.resolve(self.place(expr))]
            case ast.Unary(op=UnaryOp.DEREF):
                return [self.read(a) for a in self.resolve(self.place(expr))]
            case ast.StructLit(name=name, fields=fields):
                given = {f.name: self.expr(f.value) for f in fields}
                out: list[Item] = []
                for f in self.analysis.structs[name].fields:
                    out.extend(given[f])
                return out
            case ast.ArrayLit(elements=elements):
                return self.array_literal(expr, [self.expr(e) for e in elements])
            case ast.ArrayRepeat(value=value, count=count):
                items = self.expr(value)
                return self.array_literal(expr, [items] * count)
            case ast.Unary(op=op, operand=operand):
                x = self.scalar(operand)
                if op is UnaryOp.NEG:
                    return [self.op(OpKind.NEG, NUMBER, x)]
                if op is UnaryOp.BIT_NOT:
                    return [self.op(OpKind.BIT_NOT, NUMBER, x)]
                if op is UnaryOp.NOT:
                    return [self.op(OpKind.NOT, BOOL, x)]
                raise LoweringError(f"a borrow outside a call argument: {op}")
            case ast.Binary(op=op):
                if op in (BinaryOp.AND, BinaryOp.OR):
                    return self.bool_value(expr)
                return [self.binary(expr)]
            case ast.Call():
                return self.call(expr)
            case ast.Block(statements=statements, tail=tail, unsafe=unsafe):
                saved, self.unsafe = self.unsafe, self.unsafe or unsafe
                for stmt in statements:
                    self.stmt(stmt)
                items = (
                    self.undef(self.type_of(expr)) if tail is None else self.expr(tail)
                )
                self.unsafe = saved
                return items
            case ast.If():
                return self.if_expr(expr)
            case ast.Match():
                return self.match(expr)
            case ast.While():
                self.while_loop(expr)
                return []
            case ast.Bind():
                self.bind_unit(expr)
                return []
            case ast.Repeat():
                self.repeat_loop(expr)
                return []
            case ast.For():
                self.for_loop(expr)
                return []
        raise AssertionError(f"unknown expression {expr!r}")

    def binary(self, expr: ast.Binary) -> Value:
        """An operator that computes a value, and the left-associative chain
        of them under it, such as ``a + b + c + …``, without recursing down
        the chain (GRAMMAR.md D16). Each node is lowered as ``scalar`` would
        lower it, in the same order. The chain stops at ``and`` and ``or``,
        which branch (``cond``)."""
        spine = [expr]
        while isinstance(left := spine[-1].left, ast.Binary) and left.op not in (
            BinaryOp.AND,
            BinaryOp.OR,
        ):
            spine.append(left)
        # Nothing is lowered on the way down, so the block that `expr`
        # found open is still open at each node below it.
        a = self.scalar(spine[-1].left)
        for node in reversed(spine[1:]):
            v = self.op(
                _BINARY[node.op], self.type_of(node), a, self.scalar(node.right)
            )
            a = self.as_scalar(node, self.finished(node, [v]))
        return self.op(_BINARY[expr.op], self.type_of(expr), a, self.scalar(expr.right))

    def op(self, kind: OpKind, t: Type, *args: Operand) -> Value:
        v = Value(t)
        self.emit(Op(v, kind, list(args)))
        return v

    def array_literal(self, expr: ast.Expr, elements: list[list[Item]]) -> list[Item]:
        out: list[Item] = []
        arrays = [self.temp_array(leaf) for leaf in self.leaves(self.type_of(expr))]
        for k, items in enumerate(elements):
            index = Const(k, NUMBER)
            for a, item in zip(arrays, items, strict=True):
                if isinstance(item, Array):
                    self.emit(CopyArray(a, [index], item, []))
                else:
                    e = Value(ELEM_REF)
                    self.emit(Elem(e, a, [index]))
                    self.emit(Store(e, item))
        out.extend(arrays)
        return out

    # Control flow.

    def cond(self, expr: ast.Expr, then: Block, otherwise: Block) -> None:
        """Branch to ``then`` if ``expr`` is true, else to ``otherwise``."""
        if self.b.block is None:
            return
        # A left-associative chain of `and` and `or`, such as `a and b and
        # c …`, is lowered without recursing down it (GRAMMAR.md D16). On the
        # way down, each operator makes the block where its right operand is
        # tested: `a and b` tests `b` once `a` is true, `a or b` once `a` is
        # false. Then each right operand is tested, innermost first.
        rights: list[tuple[Block, ast.Expr, Block, Block]] = []
        while isinstance(expr, ast.Binary) and expr.op in (BinaryOp.AND, BinaryOp.OR):
            mid = self.new_block()
            rights.append((mid, expr.right, then, otherwise))
            if expr.op is BinaryOp.AND:
                then = mid
            else:
                otherwise = mid
            expr = expr.left
        self.cond_operand(expr, then, otherwise)
        for mid, right, right_then, right_otherwise in reversed(rights):
            self.seal(mid)
            self.b.block = mid
            self.cond(right, right_then, right_otherwise)

    def cond_operand(self, expr: ast.Expr, then: Block, otherwise: Block) -> None:
        """``cond`` for an expression that is not ``and`` or ``or``."""
        match expr:
            case ast.Unary(op=UnaryOp.NOT, operand=operand):
                self.cond(operand, otherwise, then)
                return
            case ast.BoolLit(value=value):
                self.jump(then if value else otherwise)
                return
            case ast.Binary(op=op, left=left, right=right) if op in _COMPARE:
                a = self.scalar(left)
                b = self.scalar(right)
                self.branch(_COMPARE[op], a, b, then, otherwise)
                return
        v = self.scalar(expr)
        self.branch(Cmp.EQUAL, v, Const(True, BOOL), then, otherwise)

    def bool_value(self, expr: ast.Expr) -> list[Item]:
        then, otherwise, join = self.new_block(), self.new_block(), self.new_block()
        result = Value(BOOL)
        join.params.append(result)
        self.cond(expr, then, otherwise)
        self.seal(then)
        self.seal(otherwise)
        self.b.block = then
        self.jump(join, {result: Const(True, BOOL)})
        self.b.block = otherwise
        self.jump(join, {result: Const(False, BOOL)})
        self.seal(join)
        self.b.block = join
        return [result]

    def join_point(self, t: Type) -> tuple[Block, list[Item]]:
        """A block where branches meet, with parameters for their value."""
        join = self.new_block()
        items: list[Item] = []
        for leaf in self.leaves(t):
            if leaf.dims:
                items.append(self.temp_array(leaf))
            else:
                p = Value(leaf.type)
                join.params.append(p)
                items.append(p)
        return join, items

    def to_join(self, join: Block, results: list[Item], items: list[Item]) -> None:
        if self.b.block is None:
            return
        args: dict[Value, Operand] = {}
        for result, item in zip(results, items, strict=True):
            if isinstance(result, Array):
                assert isinstance(item, Array)
                self.emit(CopyArray(result, [], item, []))
            else:
                assert isinstance(result, Value) and not isinstance(item, Array)
                args[result] = item
        self.jump(join, args)

    def if_expr(self, expr: ast.If) -> list[Item]:
        t = self.type_of(expr)
        join, results = self.join_point(t)
        then, otherwise = self.new_block(), self.new_block()
        self.cond(expr.condition, then, otherwise)
        self.seal(then)
        self.seal(otherwise)
        self.b.block = then
        self.to_join(join, results, self.expr(expr.then))
        self.b.block = otherwise
        if expr.otherwise is None:
            self.to_join(join, results, [])
        else:
            self.to_join(join, results, self.expr(expr.otherwise))
        self.seal(join)
        self.b.block = join
        return results

    def match(self, expr: ast.Match) -> list[Item]:
        t = self.type_of(expr)
        scrutinee = self.scalar(expr.scrutinee)
        join, results = self.join_point(t)
        for i, arm in enumerate(expr.arms):
            if not self.b.reachable():
                break
            body = self.new_block()
            last = i == len(expr.arms) - 1
            if isinstance(arm.pattern, ast.WildcardPattern) or last:
                # The checker proved the match exhaustive (S14).
                self.jump(body)
                self.seal(body)
                self.b.block = body
                self.to_join(join, results, self.expr(arm.body))
                break
            following = self.new_block()
            self.branch(
                Cmp.EQUAL, scrutinee, self.pattern(arm.pattern), body, following
            )
            self.seal(body)
            self.seal(following)
            self.b.block = body
            self.to_join(join, results, self.expr(arm.body))
            self.b.block = following
        self.seal(join)
        self.b.block = join
        return results

    def pattern(self, pattern: ast.Pattern) -> Operand:
        match pattern:
            case ast.VariantPattern(enum=enum, variant=variant):
                return Const(variant, EnumType(enum))
            case ast.LiteralPattern(value=ast.ConstantLit(name=name)) if (
                name in _MATH_CONSTANTS
            ):
                return Const(_MATH_CONSTANTS[name], NUMBER)
            case ast.LiteralPattern(value=ast.ConstantLit(name=name) as lit):
                return Symbol(name, self.type_of(lit))
            case ast.LiteralPattern(value=ast.NumberLit(value=value)):
                return Const(value, NUMBER)
            case ast.LiteralPattern(value=ast.StringLit(value=value)):
                return Const(value, STR)
            case ast.LiteralPattern(value=ast.BoolLit(value=value)):
                return Const(value, BOOL)
        raise AssertionError(pattern)

    def loop_body(self, body: ast.Block, loop: _Loop) -> None:
        self.b.loops.append(loop)
        self.expr(body)
        self.b.loops.pop()

    def unbind_on_exit(self, target: int) -> None:
        """Before a jump to loop ``target`` (its index in ``loops``; -1 for
        a return): unbind if the jump leaves a ``release`` block."""
        if self.b.release is not None and self.b.block is not None:
            unit, outside = self.b.release
            if target < outside:
                self.emit(Mindustry([], "Unit.unbind", [unit], Effect.WRITES))

    def bind_unit(self, expr: ast.Bind) -> None:
        """``ubind target as u { body } else { otherwise }`` (MINDUSTRY.md
        W5): bind, then run the body only if a unit was bound."""
        target = self.scalar(expr.target)
        binding = self.analysis.bindings[id(expr)]
        assert isinstance(binding, Binding)
        unit = Value(UNIT_REF, expr.name)
        self.emit(Mindustry([unit], "ubind", [target], Effect.WRITES))
        join = self.new_block()
        body, otherwise = self.new_block(), self.new_block()
        self.branch(Cmp.EQUAL, unit, Symbol("null", UNIT_REF), otherwise, body)
        self.seal(body)
        self.seal(otherwise)
        self.b.block = body
        self.bind(binding, [unit])
        if expr.release:
            self.b.release = (unit, len(self.b.loops))
        self.expr(expr.body)
        self.b.release = None
        if expr.release and self.b.reachable():
            self.emit(Mindustry([], "Unit.unbind", [unit], Effect.WRITES))
        self.to_join(join, [], [])
        self.b.block = otherwise
        if expr.otherwise is not None:
            self.expr(expr.otherwise)
        self.to_join(join, [], [])
        self.seal(join)
        self.b.block = join

    def while_loop(self, expr: ast.While) -> None:
        header, body, exit_ = self.new_block(), self.new_block(), self.new_block()
        self.jump(header)
        self.b.block = header
        self.cond(expr.condition, body, exit_)
        self.seal(body)
        self.b.block = body
        self.loop_body(expr.body, _Loop(header, exit_))
        self.jump(header)
        self.seal(header)
        self.seal(exit_)
        self.b.block = exit_

    def repeat_loop(self, expr: ast.Repeat) -> None:
        body, condition, exit_ = self.new_block(), self.new_block(), self.new_block()
        self.jump(body)
        self.b.block = body
        self.loop_body(expr.body, _Loop(condition, exit_))
        self.jump(condition)
        self.seal(condition)
        self.b.block = condition
        # `until c`: leave when c is true.
        self.cond(expr.condition, exit_, body)
        self.seal(body)
        self.seal(exit_)
        self.b.block = exit_

    def for_loop(self, expr: ast.For) -> None:
        binding = self.analysis.bindings[id(expr)]
        iterable = expr.iterable
        counter = object()
        self.declare_var(counter, NUMBER, binding.name)
        element: PlaceLeaf | None = None
        if isinstance(iterable, ast.Binary) and iterable.op is BinaryOp.RANGE:
            start = self.scalar(iterable.left)
            stop = self.scalar(iterable.right)
        else:
            (element,) = self.place(iterable)
            assert element.array is not None
            start = Const(0, NUMBER)
            stop = Const(element.rest[0], NUMBER)
        self.write_var(counter, start)
        header, body, latch, exit_ = (self.new_block() for _ in repeat(None, 4))
        self.jump(header)
        self.b.block = header
        i = self.read_var(counter)
        if (
            isinstance(i, Value)
            and isinstance(start, Const)
            and isinstance(stop, Const)
            and isinstance(start.value, int)
            and isinstance(stop.value, (int, float))
        ):
            # Seeded range (I8). This is the header's counter, so it includes
            # the value that ends the loop: the first start + k >= stop.
            last = start.value + max(0, math.ceil(stop.value - start.value))
            i.range = Range(start.value, last, True)
        self.branch(Cmp.LESS_THAN, i, stop, body, exit_)
        self.seal(body)
        self.b.block = body
        key = (binding, ())
        self.declare_var(key, binding.type, binding.name)
        if element is None:
            self.write_var(key, i)
        else:
            assert element.array is not None
            e = Value(ELEM_REF)
            self.emit(Elem(e, element.array, [*element.indices, i]))
            x = Value(binding.type)
            self.emit(Load(x, e))
            self.write_var(key, x)
        self.loop_body(expr.body, _Loop(latch, exit_))
        self.jump(latch)
        self.seal(latch)
        self.b.block = latch
        if latch.terminator is None and self.b.preds[latch]:
            n = self.op(OpKind.ADD, NUMBER, self.read_var(counter), Const(1, NUMBER))
            self.write_var(counter, n)
            self.jump(header)
        else:
            self.b.block = None
        self.seal(header)
        self.seal(exit_)
        self.b.block = exit_

    # Calls (I6).

    def link(self, expr: ast.Name) -> str | None:
        binding = self.analysis.names.get(id(expr))
        if isinstance(binding, Binding) and binding.kind == "link":
            return self.analysis.links[binding.name]
        return None

    def operation(self, expr: ast.Call, op: Operation) -> list[Item]:
        """A Mindustry operation (MINDUSTRY.md §5): one ``mindustry``
        instruction, its receiver first."""
        operands: list[Operand] = []
        if op.receiver is not None:
            assert isinstance(expr.callee, ast.FieldAccess)
            operands.append(self.scalar(expr.callee.target))
        if op.method == "sensor":
            (arg,) = expr.args
            assert isinstance(arg, ast.ConstantLit)
            operands.append(Symbol(arg.name, self.type_of(arg)))
        else:
            for arg, (_, t) in zip(expr.args, op.params, strict=True):
                if isinstance(t, EnumType):
                    assert isinstance(arg, ast.EnumVariant)
                    operands.append(Const(arg.variant, t))
                else:
                    operands.append(self.scalar(arg))
        effect = Effect.WRITES if op.writes else Effect.READS
        returns = self.type_of(expr)
        if returns == UNIT:
            self.emit(Mindustry([], op.name, operands, effect))
            return []
        # MLOG gives a bool as 1 or 0, or null for a null unit or building:
        # `!= 0` makes it a bool (MINDUSTRY.md W3).
        temps = [Value(NUMBER) for _ in repeat(None, op.temps)]
        if isinstance(returns, StructType):
            # One destination per field: `Spot` (MINDUSTRY.md §2.2).
            fields = [Value(leaf.type) for leaf in self.leaves(returns)]
            self.emit(Mindustry([*fields, *temps], op.name, operands, effect))
            return list(fields)
        normalize = returns == BOOL and op.method != "within"
        # `sensor @team` gives the team's id (MINDUSTRY.md W3).
        numbered = returns == TEAM
        result = Value(NUMBER if normalize or numbered else returns)
        self.emit(Mindustry([result, *temps], op.name, operands, effect))
        if normalize:
            return [self.op(OpKind.NOT_EQUAL, BOOL, result, Const(0, NUMBER))]
        if numbered:
            team = Value(TEAM)
            self.emit(Mindustry([team], TEAM_OF, [result], Effect.PURE))
            return [team]
        return [result]

    def call(self, expr: ast.Call) -> list[Item]:
        op = self.analysis.operations.get(id(expr))
        if op is not None:
            return self.operation(expr, op)
        assert isinstance(expr.callee, ast.Name)
        sig = self.analysis.names[id(expr.callee)]
        assert isinstance(sig, FunctionSig)
        if sig.node is None:
            return self.builtin(sig.name, expr)
        # A borrowed place is resolved at its argument (an index key is
        # computed there, once), but copied in only after every argument has
        # been evaluated, so a later argument's write to it is seen, as it
        # would be through a real reference (DOCS.md §7.3).
        evaluated: list[list[Item] | tuple[list[Access], bool]] = []
        for (_, param_type), arg in zip(sig.params, expr.args, strict=True):
            if not isinstance(param_type, RefType):
                evaluated.append(self.expr(arg))
                continue
            if isinstance(arg, ast.Unary) and arg.op in (
                UnaryOp.BORROW,
                UnaryOp.BORROW_MUT,
            ):
                arg = arg.operand
            evaluated.append((self.resolve(self.place(arg)), param_type.mutable))
        args: list[Item] = []
        write_backs: list[tuple[list[Access], list[Array | None]]] = []
        for entry in evaluated:
            if isinstance(entry, list):
                args.extend(entry)
                continue
            accesses, mutable = entry
            copies: list[Array | None] = []
            for access in accesses:
                item = self.read(access)
                args.append(item)
                copies.append(
                    item if isinstance(item, Array) and access.indices else None
                )
            if mutable:
                write_backs.append((accesses, copies))
        results: list[Item] = [
            self.temp_array(leaf) if leaf.dims else Value(leaf.type)
            for leaf in self.leaves(sig.returns)
        ]
        dests: list[Value | Array] = [
            r for r in results if isinstance(r, (Value, Array))
        ]
        back_values: list[list[Value]] = []
        for accesses, _ in write_backs:
            values = [Value(a.type) for a in accesses if a.array is None]
            back_values.append(values)
            dests.extend(values)
        self.emit(Call(dests, sig.name, args))
        for (accesses, copies), values in zip(write_backs, back_values, strict=True):
            scalars = iter(values)
            for access, copy in zip(accesses, copies, strict=True):
                if access.array is None:
                    self.write(access, next(scalars))
                elif copy is not None:
                    # A sub-array passed by reference: copy it back out.
                    self.emit(CopyArray(access.array, list(access.indices), copy, []))
        return results

    def builtin(self, name: str, expr: ast.Call) -> list[Item]:
        if name == "print":
            (arg,) = expr.args
            self.emit(Mindustry([], "print", [self.scalar(arg)], Effect.WRITES))
            return []
        if name == "rand":
            # A new number each time: it reads the game's random state, so
            # it is never merged, moved out of a loop or folded.
            (arg,) = expr.args
            v = Value(NUMBER)
            self.emit(Mindustry([v], "rand", [self.scalar(arg)], Effect.READS))
            return [v]
        if name in MATH_FUNCTIONS:
            args = [self.scalar(x) for x in expr.args]
            return [self.op(OpKind(MATH_OPS.get(name, name)), NUMBER, *args)]
        raise LoweringError(f"built-in '{name}' can't be lowered yet")


_BINARY = {
    BinaryOp.ADD: OpKind.ADD,
    BinaryOp.SUB: OpKind.SUB,
    BinaryOp.MUL: OpKind.MUL,
    BinaryOp.DIV: OpKind.DIV,
    BinaryOp.MOD: OpKind.MOD,
    BinaryOp.POW: OpKind.POW,
    BinaryOp.BIT_AND: OpKind.BIT_AND,
    BinaryOp.BIT_OR: OpKind.BIT_OR,
    BinaryOp.BIT_XOR: OpKind.BIT_XOR,
    BinaryOp.SHL: OpKind.SHL,
    BinaryOp.SHR: OpKind.SHR,
    BinaryOp.EQ: OpKind.EQUAL,
    BinaryOp.NE: OpKind.NOT_EQUAL,
    BinaryOp.LT: OpKind.LESS_THAN,
    BinaryOp.LE: OpKind.LESS_THAN_EQ,
    BinaryOp.GT: OpKind.GREATER_THAN,
    BinaryOp.GE: OpKind.GREATER_THAN_EQ,
}

_COMPARE = {
    BinaryOp.EQ: Cmp.EQUAL,
    BinaryOp.NE: Cmp.NOT_EQUAL,
    BinaryOp.LT: Cmp.LESS_THAN,
    BinaryOp.LE: Cmp.LESS_THAN_EQ,
    BinaryOp.GT: Cmp.GREATER_THAN,
    BinaryOp.GE: Cmp.GREATER_THAN_EQ,
}

_COMPOUND = {
    AssignOp.ADD: OpKind.ADD,
    AssignOp.SUB: OpKind.SUB,
    AssignOp.MUL: OpKind.MUL,
    AssignOp.DIV: OpKind.DIV,
    AssignOp.MOD: OpKind.MOD,
}


def lower(analysis: Analysis, unsafe: bool = False) -> Program:
    """Lower a checked program (``analysis.ok`` must be true) to IR. With
    ``unsafe``, all of it counts as inside an ``unsafe`` block, function
    bodies too (SEMANTICS.md S20)."""
    if not analysis.ok:
        raise ValueError("lowering needs a program without errors")
    lowerer = _Lowerer(analysis, unsafe)
    functions = {
        node.name: lowerer.function(node)
        for node in analysis.program.body
        if isinstance(node, ast.Function)
    }
    main = lowerer.main([n for n in analysis.program.body if isinstance(n, ast.Stmt)])
    enums = {name: info.variants for name, info in analysis.enums.items()}
    program = Program(functions, main, enums)
    program.links = tuple(analysis.links.values())
    program.allocation = analysis.allocation
    mark_effects(program)
    return program


def mark_effects(program: Program) -> None:
    """Record which functions may read or change world state (I6, I7)."""
    every = [*program.functions.values(), program.main]
    for f in every:
        f.world_effects = any(
            isinstance(i, Mindustry) and i.effect is not Effect.PURE
            for b in f.blocks
            for i in b.instrs
        )
    changed = True
    while changed:
        changed = False
        for f in every:
            if f.world_effects:
                continue
            for b in f.blocks:
                for i in b.instrs:
                    if (
                        isinstance(i, Call)
                        and program.functions[i.function].world_effects
                    ):
                        f.world_effects = True
                        changed = True


def lower_source(source: str, unsafe: bool = False) -> Program:
    """Parse, check and lower Mist source, as ``lower`` does. Raise ``SourceErrors`` (a
    ``ValueError``) when the checker finds errors."""
    from mist.diagnostics import SourceErrors
    from mist.semantics import check_source

    analysis = check_source(source)
    if not analysis.ok:
        raise SourceErrors([(e.message, e.span) for e in analysis.errors])
    return lower(analysis, unsafe)
