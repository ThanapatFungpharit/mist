"""Semantic checker (SEMANTICS.md).

This pass covers names and scopes (§1), types (§2–§3), functions (§4),
mutability (§5), references (§7.1), call-local borrow checking (§7.2),
built-ins (§9), ``match`` (§10) and recursion with ``inline`` (§4.1).

Definite assignment (§6) and moves (§8) are flow analyses that build on
the tables produced here.

All tables are keyed by ``id(node)``: AST nodes compare equal by value, so
two ``Name("x")`` nodes in different places would otherwise collide
(SEMANTICS.md §11).
"""

import json
from collections.abc import Callable
from dataclasses import dataclass, field
from functools import partial
from importlib import resources
from typing import override

from mist.processors import Allocation
from mist.semantics.mindustry import (
    BUILTIN_ENUMS,
    BUILTIN_STRUCTS,
    FUNCTIONS,
    MATH_FUNCTIONS,
    METHODS,
    PROPERTIES,
    PROPERTY,
    Operation,
    renamed,
)
from mist.semantics.types import (
    BLOCK,
    BOOL,
    BUILDING,
    BUILTIN_TYPES,
    CONTENT_TYPES,
    ERROR,
    ITEM,
    LIQUID,
    NEVER,
    NULL,
    NUMBER,
    SHARED_TYPES,
    STR,
    UNIT,
    UNIT_REF,
    UNIT_TYPE,
    ArrayType,
    EnumType,
    ErrorType,
    NeverType,
    RefType,
    StructType,
    Type,
    is_copy,
    is_equatable,
    is_lenient,
    is_nullable,
)
from mist.syntax import ast
from mist.syntax.ast import AssignOp, BinaryOp, UnaryOp
from mist.syntax.tokens import Span

MAX_PROCESSORS = 32
"""The most processors of one kind ``#[parallel(…)]`` takes."""

_SHARED_WRITE = (
    "cannot write through a shared reference '&'; the parameter must be '&mut'"
)

# Symbols.


@dataclass(eq=False)
class Binding:
    """A value binding: a ``let``, a parameter or a ``for`` variable."""

    name: str
    type: Type
    kind: str
    """``"let"``, ``"param"``, ``"for"``, ``"link"`` (a remote processor
    too) or ``"export"``."""
    mutable: bool
    declared_without_value: bool
    node: ast.Node


@dataclass(eq=False)
class FunctionSig:
    name: str
    params: tuple[tuple[str, Type], ...]
    returns: Type
    node: ast.Function | None
    """``None`` for built-ins."""


@dataclass(eq=False)
class StructInfo:
    name: str
    fields: dict[str, Type]
    node: ast.Struct


@dataclass(eq=False)
class EnumInfo:
    name: str
    variants: tuple[str, ...]
    node: ast.Enum


@dataclass(frozen=True, slots=True)
class Diagnostic:
    message: str
    span: Span

    @override
    def __str__(self) -> str:
        return f"{self.span}: {self.message}"


@dataclass(eq=False)
class Analysis:
    """The result of checking a program."""

    program: ast.Program
    errors: list[Diagnostic]
    types: dict[int, Type] = field(default_factory=dict)
    """Type of every checked expression, by ``id(expr)``."""
    names: dict[int, Binding | FunctionSig] = field(default_factory=dict)
    """What each ``Name`` (and each call's callee) refers to, by ``id(node)``."""
    bindings: dict[int, Binding] = field(default_factory=dict)
    """The binding each ``Let``, parameter and ``For`` declares, by ``id(node)``."""
    functions: dict[str, FunctionSig] = field(default_factory=dict)
    structs: dict[str, StructInfo] = field(default_factory=dict)
    enums: dict[str, EnumInfo] = field(default_factory=dict)
    recursive: frozenset[str] = frozenset()
    """Functions that are part of a call-graph cycle (DOCS.md §7.3)."""
    operations: dict[int, Operation] = field(default_factory=dict)
    """The Mindustry operation each call of one performs, by ``id(call)``
    (MINDUSTRY.md)."""
    links: dict[str, str] = field(default_factory=dict)
    """Each link's block, by link name (MINDUSTRY.md W1), remote processors
    included."""
    exports: dict[str, Type] = field(default_factory=dict)
    """Each exported variable's type, by name (MINDUSTRY.md W6)."""
    allocation: Allocation | None = None
    """The processors ``#[parallel(…)]`` gives the program (CALLS.md C8)."""
    remotes: dict[str, dict[str, Type]] = field(default_factory=dict)
    """The variables declared for each remote processor, by its name
    (MINDUSTRY.md W7)."""
    null_init: set[int] = field(default_factory=set)
    """``let mut`` of a ``Unit`` or ``Building`` without a value, which starts
    as ``null``, by ``id(let)`` (SEMANTICS.md S16)."""

    @property
    def ok(self) -> bool:
        return not self.errors


def _load_constants() -> dict[str, Type]:
    data = json.loads(
        resources.files("mist.semantics").joinpath("constants.json").read_text()
    )
    table: dict[str, Type] = {}
    for type_name, names in data.items():
        if type_name.startswith("_"):
            continue
        for name in names:
            table[name] = BUILTIN_TYPES[type_name]
    return table


CONSTANTS = _load_constants()

PRINT = "print"
BUILTIN_FUNCTIONS: dict[str, FunctionSig] = {
    # `print` accepts any printable type; its parameter is checked specially.
    PRINT: FunctionSig(PRINT, (("value", ERROR),), UNIT, None),
    "rand": FunctionSig("rand", (("max", NUMBER),), NUMBER, None),
    **{
        name: FunctionSig(
            name,
            (("a", NUMBER), ("b", NUMBER)) if arity == 2 else (("x", NUMBER),),
            NUMBER,
            None,
        )
        for name, arity in MATH_FUNCTIONS.items()
    },
}

_ARITHMETIC = {
    BinaryOp.ADD,
    BinaryOp.SUB,
    BinaryOp.MUL,
    BinaryOp.DIV,
    BinaryOp.MOD,
    BinaryOp.POW,
    BinaryOp.BIT_OR,
    BinaryOp.BIT_XOR,
    BinaryOp.BIT_AND,
    BinaryOp.SHL,
    BinaryOp.SHR,
}
_ORDERING = {BinaryOp.LT, BinaryOp.LE, BinaryOp.GT, BinaryOp.GE}
_EQUALITY = {BinaryOp.EQ, BinaryOp.NE}
_LOGICAL = {BinaryOp.AND, BinaryOp.OR}


def _found(needs: str, t: Type) -> str:
    """A type error's message: what was needed, then ``t``."""
    return f"{needs}, found {_a(t)}"


def _a(t: Type) -> str:
    """``a number``, ``an Item``, ``()``."""
    text = str(t)
    if text in ("()", "!"):
        return f"'{text}'"
    article = "an" if text[0].lower() in "aeiou" else "a"
    return f"{article} {text}"


def _constant_index(expr: ast.Expr) -> int | float | None:
    if isinstance(expr, ast.NumberLit):
        return expr.value
    if (
        isinstance(expr, ast.Unary)
        and expr.op is UnaryOp.NEG
        and isinstance(expr.operand, ast.NumberLit)
    ):
        return -expr.operand.value
    return None


def _postfix_operand(expr: ast.Expr) -> ast.Expr | None:
    """The operand of a field access, an index or a method call: the next
    link down a postfix chain such as ``a.b[0].c()``. ``None`` for any
    other expression."""
    if isinstance(expr, (ast.FieldAccess, ast.Index)):
        return expr.target
    if isinstance(expr, ast.Call) and isinstance(expr.callee, ast.FieldAccess):
        return expr.callee.target
    return None


@dataclass(frozen=True)
class _Place:
    """A borrowed place, for overlap checks (SEMANTICS.md §7.2)."""

    root: Binding
    path: tuple[str | int | None, ...]
    """Field names, constant indices, or ``None`` for a run-time index."""

    def overlaps(self, other: _Place) -> bool:
        if self.root is not other.root:
            return False
        for a, b in zip(self.path, other.path, strict=False):
            if a is None or b is None:
                continue  # a run-time index may equal anything
            if a != b:
                return False
        return True


class _Context:
    """Per-body state: the enclosing function and loop depth."""

    def __init__(self, function: FunctionSig | None):
        self.function = function
        self.loop_depth = 0
        self.calls: set[str] = set()
        self.iterated: list[_Place] = []
        self.ref_return = False
        """The function declares a reference return type, already reported:
        returning a reference is then not reported again (S15)."""
        """Arrays that enclosing `for` loops iterate over (S17)."""
        self.bound: Binding | None = None
        """The unit the enclosing `ubind` block binds (MINDUSTRY.md W5)."""
        self.binds = False
        """Whether the body has a `ubind` block."""
        self.controls: set[str] = set()
        """Parameters the body controls as its bound unit."""
        self.unbound: set[str] = set()
        """Names of units whose `ubind` block in this body has ended."""


@dataclass(frozen=True)
class _UnitCall:
    """A call, as the unit-binding rules see it (MINDUSTRY.md W5)."""

    caller: str
    """``""`` for the entry point."""
    callee: str
    bound: Binding | None
    args: tuple[Binding | None, ...]
    span: Span


class Checker:
    def __init__(self, program: ast.Program):
        self.program = program
        self.result = Analysis(program=program, errors=[])
        self.scopes: list[dict[str, Binding]] = []
        self.ctx = _Context(None)
        self.call_graph: dict[str, set[str]] = {}
        self.links: dict[str, Binding] = {}
        """Links, remote processors and exported variables, visible in every
        function (MINDUSTRY.md W1, W6, W7)."""
        self.unit_calls: list[_UnitCall] = []
        self.unit_bodies: dict[str, _Context] = {}

    # Diagnostics.

    def error(self, message: str, span: Span) -> None:
        self.result.errors.append(Diagnostic(message, span))

    # Entry point.

    def check(self) -> Analysis:
        self._attributes()
        self._collect_declarations()
        for node in self.program.body:
            if isinstance(node, ast.Function):
                self._check_function(node)

        # Top-level statements: the entry point (GRAMMAR D6). Functions can't
        # see these bindings (SEMANTICS.md S2).
        self.ctx = _Context(None)
        self.scopes = [dict(self.links), {}]
        for node in self.program.body:
            if isinstance(node, ast.Stmt):
                self._statement(node)
        self.unit_bodies[""] = self.ctx

        self._check_recursion()
        self._check_unit_binding()

        from mist.semantics.flow import check_flow

        self.result.errors.extend(check_flow(self.result))
        self.result.errors.sort(key=lambda d: (d.span.start, d.message))
        return self.result

    # Attributes (GRAMMAR.md D17).

    def _attributes(self) -> None:
        seen: set[str] = set()
        for attribute in self.program.attributes:
            if attribute.name != "parallel":
                self.error(
                    f"unknown attribute '{attribute.name}'; the only one is 'parallel'",
                    attribute.span,
                )
            elif attribute.name in seen:
                self.error(
                    f"attribute '{attribute.name}' is given twice", attribute.span
                )
            else:
                seen.add(attribute.name)
                self.result.allocation = self._allocation(attribute)

    def _allocation(self, attribute: ast.Attribute) -> Allocation | None:
        """``#[parallel(micro = m, logic = l, hyper = h)]`` (CALLS.md C8)."""
        counts: dict[str, int] = {}
        ok = True
        for arg in attribute.args:
            if arg.name not in ("micro", "logic", "hyper"):
                self.error(
                    f"'parallel' takes 'micro', 'logic' and 'hyper', not '{arg.name}'",
                    arg.span,
                )
                ok = False
            elif arg.name in counts:
                self.error(f"'{arg.name}' is given twice", arg.span)
                ok = False
            elif not isinstance(arg.value, int) or arg.value > MAX_PROCESSORS:
                self.error(
                    f"'{arg.name}' must be a whole number of processors, at most "
                    f"{MAX_PROCESSORS}",
                    arg.span,
                )
                ok = False
            else:
                counts[arg.name] = arg.value
        if not ok:
            return None
        if sum(counts.values()) == 0:
            self.error("'parallel' needs at least one processor", attribute.span)
            return None
        return Allocation(**counts)

    # Declarations (§1.1, §2.2).

    def _collect_declarations(self) -> None:
        r = self.result
        type_names: dict[str, ast.Node] = {}
        for name, variants in BUILTIN_ENUMS.items():
            node = ast.Enum(name=name, variants=variants, span=self.program.span)
            r.enums[name] = EnumInfo(name, variants, node)
        for name, fields in BUILTIN_STRUCTS.items():
            node = ast.Struct(name=name, span=self.program.span)
            r.structs[name] = StructInfo(name, dict(fields), node)
        blocks: set[str] = set()
        for node in self.program.body:
            if not isinstance(node, (ast.Link, ast.Remote)):
                continue
            if node.name in self.links:
                self.error(f"link '{node.name}' is already declared", node.span)
            elif node.block in blocks:
                self.error(f"block '{node.block}' is already linked", node.span)
            else:
                blocks.add(node.block)
                self.links[node.name] = Binding(
                    node.name, BUILDING, "link", False, False, node
                )
                r.links[node.name] = node.block
        for node in self.program.body:
            if isinstance(node, (ast.Struct, ast.Enum)):
                if node.name in BUILTIN_ENUMS:
                    self.error(f"'{node.name}' is a built-in enum", node.span)
                elif node.name in BUILTIN_STRUCTS:
                    self.error(f"'{node.name}' is a built-in struct", node.span)
                elif node.name in BUILTIN_TYPES or node.name == "Array":
                    self.error(f"'{node.name}' is a built-in type", node.span)
                elif node.name in type_names:
                    self.error(f"type '{node.name}' is already declared", node.span)
                else:
                    type_names[node.name] = node
                    if isinstance(node, ast.Struct):
                        r.structs[node.name] = StructInfo(node.name, {}, node)
                    else:
                        r.enums[node.name] = EnumInfo(node.name, (), node)

        for info in r.enums.values():
            seen: list[str] = []
            for variant in info.node.variants:
                if variant in seen:
                    self.error(
                        f"variant '{variant}' is declared twice in enum '{info.name}'",
                        info.node.span,
                    )
                else:
                    seen.append(variant)
            info.variants = tuple(seen)

        for info in r.structs.values():
            for f in info.node.fields:
                t = self._resolve_type(f.type, allow_ref=False)
                if f.name in info.fields:
                    self.error(
                        f"field '{f.name}' is declared twice in struct '{info.name}'",
                        f.span,
                    )
                else:
                    info.fields[f.name] = t
        self._check_struct_cycles()
        self._collect_shared(blocks)

        for node in self.program.body:
            if not isinstance(node, ast.Function):
                continue
            params: list[tuple[str, Type]] = []
            for p in node.params:
                t = self._resolve_type(p.type, allow_ref=True)
                if any(name == p.name for name, _ in params):
                    self.error(
                        f"parameter '{p.name}' is declared twice in '{node.name}'",
                        p.span,
                    )
                params.append((p.name, t))
            returns = (
                UNIT
                if node.return_type is None
                else self._resolve_type(
                    node.return_type, allow_ref=False, what="return"
                )
            )
            if node.name in BUILTIN_FUNCTIONS or node.name in FUNCTIONS:
                self.error(f"'{node.name}' is a built-in function", node.span)
            elif node.name in r.functions:
                self.error(f"function '{node.name}' is already declared", node.span)
            else:
                r.functions[node.name] = FunctionSig(
                    node.name, tuple(params), returns, node
                )

    def _collect_shared(self, blocks: set[str]) -> None:
        """Exported variables and the variables of remote processors
        (MINDUSTRY.md W6, W7). Each holds one MLOG variable, so its type is
        a scalar that keeps its meaning when another processor writes it."""
        r = self.result
        for node in self.program.body:
            if isinstance(node, ast.Remote):
                fields: dict[str, Type] = {}
                for f in node.fields:
                    t = self._shared_type(f.type)
                    if f.name in fields:
                        self.error(
                            f"variable '{f.name}' is declared twice for remote "
                            f"processor '{node.name}'",
                            f.span,
                        )
                    else:
                        fields[f.name] = t
                if self.links[node.name].node is node:
                    r.remotes[node.name] = fields
            elif isinstance(node, ast.Export):
                t = self._shared_type(node.type)
                if node.name in self.links:
                    self.error(f"'{node.name}' is already declared", node.span)
                elif node.name.startswith("_"):
                    self.error(
                        f"exported variable '{node.name}' starts with '_', as "
                        "the compiler's own variables do",
                        node.span,
                    )
                elif CONSTANTS.get(node.name) in CONTENT_TYPES:
                    self.error(
                        f"exported variable '{node.name}' is named like "
                        f"'@{node.name}', a name keyed arrays use for their "
                        "elements",
                        node.span,
                    )
                elif node.name[-1].isdigit():
                    self.error(
                        f"exported variable '{node.name}' ends with a digit, as "
                        "linked blocks' names do",
                        node.span,
                    )
                else:
                    self.links[node.name] = Binding(
                        node.name, t, "export", True, False, node
                    )
                    r.exports[node.name] = t

    def _shared_type(self, expr: ast.TypeExpr) -> Type:
        t = self._resolve_type(expr, allow_ref=False)
        if is_lenient(t) or t in SHARED_TYPES:
            return t
        if isinstance(t, EnumType):
            why = (
                "a 'match' on a variant number another processor wrote could "
                "jump anywhere"
            )
        else:
            why = "it must be one MLOG variable"
        self.error(f"{_a(t)} can't be shared between processors: {why}", expr.span)
        return ERROR

    def _remote_field(self, expr: ast.FieldAccess) -> Type | None:
        """``w.x`` on a remote processor ``w`` (MINDUSTRY.md W7): the type of
        its variable ``x``. ``None`` for any other field access."""
        target = expr.target
        if not isinstance(target, ast.Name):
            return None
        binding = self.result.names.get(id(target))
        if (
            not isinstance(binding, Binding)
            or binding.kind != "link"
            or not isinstance(binding.node, ast.Remote)
        ):
            return None
        fields = self.result.remotes.get(binding.name, {})
        if expr.name not in fields:
            self.error(
                f"remote processor '{binding.name}' declares no variable '{expr.name}'",
                expr.span,
            )
            return ERROR
        return fields[expr.name]

    def _shared_place(self, expr: ast.Expr) -> str | None:
        """How to name ``expr`` in an error when it is an exported variable or
        a remote processor's variable, which can't be borrowed."""
        if isinstance(expr, ast.Name):
            binding = self.result.names.get(id(expr))
            if isinstance(binding, Binding) and binding.kind == "export":
                return f"exported variable '{expr.name}'"
        if isinstance(expr, ast.FieldAccess) and isinstance(expr.target, ast.Name):
            binding = self.result.names.get(id(expr.target))
            if isinstance(binding, Binding) and isinstance(binding.node, ast.Remote):
                return f"remote variable '{expr.target.name}.{expr.name}'"
        return None

    def _check_struct_cycles(self) -> None:
        """A struct can't contain itself by value: it would be infinitely large."""
        structs = self.result.structs

        def contained(t: Type) -> list[str]:
            if isinstance(t, StructType):
                return [t.name]
            if isinstance(t, ArrayType):
                return contained(t.element)
            return []

        # Peel off the structs that contain no struct still left, and those
        # that no struct still left contains: they are on no cycle, so neither
        # searching from them nor through them can report anything. Without
        # this, a long chain of structs, each a field of the one before, costs
        # a search from every struct (GRAMMAR.md D16).
        contents: dict[str, list[str]] = {}
        users: dict[str, list[str]] = {name: [] for name in structs}
        for name, info in structs.items():
            found = [i for t in info.fields.values() for i in contained(t)]
            contents[name] = [i for i in found if i in structs]
            for i in contents[name]:
                users[i].append(name)
        outs = {name: len(contents[name]) for name in structs}
        ins = {name: len(users[name]) for name in structs}
        cyclic = set(structs)
        ready = [name for name in structs if outs[name] == 0 or ins[name] == 0]
        while ready:
            name = ready.pop()
            if name not in cyclic:
                continue
            cyclic.discard(name)
            for user in users[name]:
                outs[user] -= 1
                if outs[user] == 0:
                    ready.append(user)
            for i in contents[name]:
                ins[i] -= 1
                if ins[i] == 0:
                    ready.append(i)

        reported: set[str] = set()
        for start in structs:
            # A struct already in a reported cycle can't report again.
            if start not in cyclic or start in reported:
                continue
            stack = [(start, [start])]
            visited: set[str] = set()
            while stack:
                name, path = stack.pop()
                info = structs.get(name)
                if info is None:
                    continue
                for t in info.fields.values():
                    for inner in contained(t):
                        if inner == start:
                            if start not in reported:
                                cycle = " -> ".join([*path, start])
                                self.error(
                                    f"struct '{start}' contains itself ({cycle})",
                                    structs[start].node.span,
                                )
                                reported.update(path)
                        elif inner not in visited and inner in cyclic:
                            visited.add(inner)
                            stack.append((inner, [*path, inner]))

    def _resolve_type(
        self, t: ast.TypeExpr, allow_ref: bool, what: str = "field"
    ) -> Type:
        if isinstance(t, ast.UnitType):
            return UNIT
        if isinstance(t, ast.RefType):
            if not allow_ref:
                self.error(
                    "reference types are only allowed as parameter types",
                    t.span,
                )
                return ERROR
            if isinstance(t.inner, ast.RefType):
                self.error("references to references are not allowed", t.span)
                return ERROR
            return RefType(self._resolve_type(t.inner, allow_ref=False), t.mutable)
        assert isinstance(t, ast.NamedType)
        if t.name == "Array":
            element, size = t.args if len(t.args) == 2 else (None, None)
            if not isinstance(element, ast.TypeExpr) or not isinstance(size, int):
                self.error(
                    "'Array' takes an element type and a length: Array<T, N>", t.span
                )
                return ERROR
            if size < 1:
                self.error("an array length must be at least 1", t.span)
                return ERROR
            return ArrayType(self._resolve_type(element, allow_ref=False), size)
        if t.args:
            self.error(f"'{t.name}' does not take type arguments", t.span)
            return ERROR
        if t.name in BUILTIN_TYPES:
            return BUILTIN_TYPES[t.name]
        if t.name in self.result.structs:
            return StructType(t.name)
        if t.name in self.result.enums:
            return EnumType(t.name)
        self.error(f"unknown type '{t.name}'{renamed(t.name)}", t.span)
        return ERROR

    # Functions (§4).

    def _check_function(self, node: ast.Function) -> None:
        sig = self.result.functions.get(node.name)
        if sig is None or sig.node is not node:
            sig = FunctionSig(node.name, (), UNIT, node)  # duplicate: still check body
        self.ctx = _Context(sig)
        self.ctx.ref_return = isinstance(node.return_type, ast.RefType)
        self.scopes = [dict(self.links), {}]
        for p, (_, t) in zip(node.params, sig.params, strict=False):
            binding = Binding(p.name, t, "param", False, False, p)
            self.result.bindings[id(p)] = binding
            self.scopes[-1][p.name] = binding
        body_type = self._block(node.body, returned=True)
        self._expect_type(
            body_type,
            sig.returns,
            node.body.tail.span if node.body.tail is not None else node.body.span,
            lambda: (
                f"function '{node.name}' must return {_a(sig.returns)} on every path"
                if body_type == UNIT
                else f"function '{node.name}' returns {_a(sig.returns)}, "
                f"but its body has type {body_type}"
            ),
        )
        self.call_graph[node.name] = self.ctx.calls
        self.unit_bodies[node.name] = self.ctx

    def _check_recursion(self) -> None:
        """Find call-graph cycles; `inline` is an error on them (DOCS.md §7.3)."""
        graph = self.call_graph
        index: dict[str, int] = {}
        low: dict[str, int] = {}
        stack: list[str] = []
        on_stack: set[str] = set()
        components: list[list[str]] = []
        counter = 0

        def visit(v: str) -> None:
            nonlocal counter
            index[v] = low[v] = counter
            counter += 1
            stack.append(v)
            on_stack.add(v)
            for w in graph.get(v, ()):
                if w not in graph:
                    continue
                if w not in index:
                    visit(w)
                    low[v] = min(low[v], low[w])
                elif w in on_stack:
                    low[v] = min(low[v], index[w])
            if low[v] == index[v]:
                component = []
                while True:
                    w = stack.pop()
                    on_stack.discard(w)
                    component.append(w)
                    if w == v:
                        break
                components.append(component)

        for v in graph:
            if v not in index:
                visit(v)

        recursive: set[str] = set()
        for component in components:
            if len(component) > 1 or component[0] in graph.get(component[0], ()):
                recursive.update(component)
                names = ", ".join(f"'{n}'" for n in sorted(component))
                for name in component:
                    sig = self.result.functions[name]
                    assert sig.node is not None
                    if sig.node.inline:
                        self.error(
                            f"recursive function '{name}' cannot be 'inline' "
                            f"(recursive functions: {names})",
                            sig.node.span,
                        )
        self.result.recursive = frozenset(recursive)

    # Unit binding (MINDUSTRY.md W5).

    def _check_unit_binding(self) -> None:
        """A function binds if it, or a function it calls, has a `ubind`
        block. It controls a parameter if it uses it as its bound unit,
        itself or through a call. Inside a block, nothing may bind; a
        controlled argument must be the block's unit."""
        bodies = self.unit_bodies
        params: dict[str, list[Binding | None]] = {"": []}
        for name, sig in self.result.functions.items():
            if sig.node is not None:
                params[name] = [
                    self.result.bindings.get(id(p)) for p in sig.node.params
                ]
        binds = {name: ctx.binds for name, ctx in bodies.items()}
        controls: dict[str, set[int]] = {
            name: {
                k
                for k, p in enumerate(params.get(name, []))
                if p is not None and p.name in ctx.controls
            }
            for name, ctx in bodies.items()
        }
        changed = True
        while changed:
            changed = False
            for c in self.unit_calls:
                if c.callee not in bodies or c.caller not in bodies:
                    continue
                if binds[c.callee] and not binds[c.caller]:
                    binds[c.caller] = changed = True
                if c.bound is not None:
                    continue
                for j in controls[c.callee]:
                    arg = c.args[j] if j < len(c.args) else None
                    mine = params.get(c.caller, [])
                    if arg is not None and arg in mine:
                        k = mine.index(arg)
                        if k not in controls[c.caller]:
                            controls[c.caller].add(k)
                            changed = True
        for c in self.unit_calls:
            if c.callee not in bodies:
                continue
            if c.bound is not None and binds[c.callee]:
                self.error(
                    f"'{c.callee}' binds a unit, which would replace "
                    f"'{c.bound.name}', bound here",
                    c.span,
                )
            for j in sorted(controls[c.callee]):
                arg = c.args[j] if j < len(c.args) else None
                if c.bound is not None and arg is c.bound:
                    continue
                if c.bound is None and arg in params.get(c.caller, []):
                    continue
                name = params[c.callee][j]
                self.error(
                    f"'{c.callee}' controls its unit "
                    f"'{name.name if name else '?'}': call it inside "
                    "'ubind … as u { … }' and pass 'u'",
                    c.span,
                )
        for name, sig in self.result.functions.items():
            if (
                sig.node is not None
                and controls.get(name, set())
                and binds.get(name, False)
            ):
                self.error(
                    f"function '{name}' controls the unit it is given, so it "
                    "can't bind a unit itself",
                    sig.node.span,
                )

    def _bind(self, expr: ast.Bind) -> Type:
        t = self._value(expr.target)
        if not is_lenient(t) and t not in (UNIT_TYPE, UNIT_REF):
            self.error(
                f"'ubind' takes a unit type, such as @poly, or a unit, not {_a(t)}",
                expr.target.span,
            )
        self.ctx.binds = True
        if self.ctx.bound is not None:
            self.error(
                f"'{self.ctx.bound.name}' is already bound here: 'ubind' blocks "
                "can't be nested",
                expr.span,
            )
        binding = Binding(expr.name, UNIT_REF, "bound", False, False, expr)
        self.result.bindings[id(expr)] = binding
        outer = self.ctx.bound
        self.ctx.bound = binding
        self.scopes.append({expr.name: binding})
        self._block(expr.body)
        self.scopes.pop()
        self.ctx.bound = outer
        self.ctx.unbound.add(expr.name)
        if expr.otherwise is not None:
            self._block(expr.otherwise)
        return UNIT

    def _controlled(self, receiver: ast.Expr, op: Operation) -> None:
        """A method that controls a unit needs it bound (MINDUSTRY.md W5)."""
        binding = (
            self.result.names.get(id(receiver))
            if isinstance(receiver, ast.Name)
            else None
        )
        bound = self.ctx.bound
        if bound is not None and binding is bound:
            return
        if (
            bound is None
            and isinstance(binding, Binding)
            and binding.kind == "param"
            and self.ctx.function is not None
        ):
            self.ctx.controls.add(binding.name)
            return
        where = (
            f"'{bound.name}' is the bound unit here"
            if bound
            else "no unit is bound here"
        )
        self.error(
            f"'{op.method}' controls a unit, and {where}: write it inside "
            "'ubind … as u { … }' on 'u'",
            receiver.span,
        )

    # Scopes (§1.2).

    def _declare(self, binding: Binding) -> None:
        self.scopes[-1][binding.name] = binding

    def _lookup(self, name: str) -> Binding | None:
        for scope in reversed(self.scopes):
            if name in scope:
                return scope[name]
        return None

    # Type helpers.

    def _record(self, expr: ast.Expr, t: Type) -> Type:
        self.result.types[id(expr)] = t
        return t

    def _expect_type(
        self,
        actual: Type,
        expected: Type,
        span: Span,
        message: Callable[[], str] | None = None,
    ) -> bool:
        if is_lenient(actual) or is_lenient(expected) or actual == expected:
            return True
        if actual == NULL and is_nullable(expected):
            return True
        if message is None:
            self.error(f"expected {_a(expected)}, found {_a(actual)}", span)
        else:
            self.error(message(), span)
        return False

    def _join(self, types: list[tuple[Type, Span]], what: str) -> Type:
        """The common type of several branches (§3.3)."""
        result: Type = NEVER
        for t, span in types:
            if isinstance(t, NeverType):
                continue
            if isinstance(result, (NeverType, ErrorType)):
                result = t
                continue
            if isinstance(t, ErrorType):
                continue
            if t != result:
                self.error(
                    f"{what} have different types: {_a(result)} and {_a(t)}", span
                )
                return ERROR
        return result

    # Statements and blocks (§3.3).

    def _block(
        self, block: ast.Block, scoped: bool = True, returned: bool = False
    ) -> Type:
        """Check a block. ``returned`` marks a function body, whose tail is
        the function's result."""
        if scoped:
            self.scopes.append({})
        diverges = False
        reported = False
        for stmt in block.statements:
            if diverges and not reported:
                self.error("unreachable code", stmt.span)
                reported = True
            if self._statement(stmt):
                diverges = True
        result: Type
        if block.tail is not None:
            if diverges and not reported:
                self.error("unreachable code", block.tail.span)
            tail_type = (
                self._returned(block.tail) if returned else self._value(block.tail)
            )
            result = NEVER if diverges else tail_type
        else:
            result = NEVER if diverges else UNIT
        if scoped:
            self.scopes.pop()
        return self._record(block, result)

    def _statement(self, stmt: ast.Stmt) -> bool:
        """Check a statement. Returns True if it diverges."""
        match stmt:
            case ast.Let():
                self._let(stmt)
                return False
            case ast.Assign():
                self._assign(stmt)
                return False
            case ast.Return(value=value):
                self._return(stmt, value)
                return True
            case ast.Break() | ast.Continue():
                if self.ctx.loop_depth == 0:
                    keyword = "break" if isinstance(stmt, ast.Break) else "continue"
                    self.error(f"'{keyword}' outside of a loop", stmt.span)
                return True
            case ast.ExprStmt(expr=expr, terminated=terminated):
                t = self._expr(expr)
                if not terminated and not is_lenient(t) and t != UNIT:
                    self.error(
                        f"this expression has type {t}; add ';' to discard its "
                        "value, or use it as the block's final expression",
                        expr.span,
                    )
                if isinstance(t, RefType):
                    self.error(
                        "a reference can only be dereferenced or passed to a call",
                        expr.span,
                    )
                return isinstance(t, NeverType)
        raise AssertionError(f"unknown statement {stmt!r}")

    def _let(self, stmt: ast.Let) -> None:
        declared: Type | None = None
        if stmt.type is not None:
            declared = self._resolve_type(stmt.type, allow_ref=False)
        value_type: Type | None = None
        if stmt.value is not None:
            value_type = self._value(stmt.value)
            if declared is not None:
                self._expect_type(value_type, declared, stmt.value.span)
        t = declared if declared is not None else value_type
        assert t is not None
        if isinstance(t, NeverType):
            t = ERROR
        if t == NULL:
            self.error(
                "cannot infer a type from 'null'; write 'let x: Unit = null;'",
                stmt.value.span if stmt.value else stmt.span,
            )
            t = ERROR
        starts_null = stmt.value is None and stmt.mutable and is_nullable(t)
        binding = Binding(stmt.name, t, "let", stmt.mutable, stmt.value is None, stmt)
        if starts_null:
            self.result.null_init.add(id(stmt))
        self.result.bindings[id(stmt)] = binding
        self._declare(binding)

    def _return(self, stmt: ast.Return, value: ast.Expr | None) -> None:
        fn = self.ctx.function
        if fn is None:
            self.error("'return' outside of a function", stmt.span)
            if value is not None:
                self._value(value)
            return
        if value is None:
            if fn.returns != UNIT and not is_lenient(fn.returns):
                self.error(
                    f"'return;' needs a value: '{fn.name}' returns {_a(fn.returns)}",
                    stmt.span,
                )
            return
        t = self._returned(value)
        self._expect_type(t, fn.returns, value.span)

    def _assign(self, stmt: ast.Assign) -> None:
        target_type = self._place(
            stmt.target, write=True, direct=stmt.op is AssignOp.ASSIGN
        )
        if isinstance(target_type, RefType):
            target_type = ERROR  # assigning to a reference is already reported
        value_type = self._value(stmt.value)
        self._check_not_iterated(stmt.target, "assign to", stmt.target.span)
        if stmt.op is AssignOp.ASSIGN:
            self._expect_type(value_type, target_type, stmt.value.span)
        else:
            self._expect_type(target_type, NUMBER, stmt.target.span)
            self._expect_type(value_type, NUMBER, stmt.value.span)

    # Places and mutability (§5).

    def _place(self, expr: ast.Expr, write: bool, direct: bool = False) -> Type:
        """Check a place expression. With ``write``, require it to be mutable.

        ``direct`` is true only for the whole target of an assignment, the one
        write that a binding declared without a value allows (S9).
        """
        t, mutable, reason = self._place_info(expr, direct)
        if write and not mutable and not is_lenient(t):
            self.error(reason, expr.span)
        return t

    def _place_info(
        self, expr: ast.Expr, direct: bool = False
    ) -> tuple[Type, bool, str]:
        """Return (type, mutable, reason it is not mutable)."""
        match expr:
            case ast.Name(name=name):
                binding = self._resolve_value(expr)
                if binding is None:
                    return ERROR, True, ""
                t = self._record(expr, binding.type)
                if isinstance(t, RefType):
                    return (
                        t,
                        False,
                        (
                            f"cannot assign to reference parameter '{name}'; "
                            f"write through it with '*{name} = …'"
                        ),
                    )
                if binding.mutable or (binding.declared_without_value and direct):
                    return t, True, ""
                what = {"param": "parameter", "for": "loop variable"}.get(
                    binding.kind, "variable"
                )
                hint = " (declare it with 'let mut')" if binding.kind == "let" else ""
                return t, False, f"cannot assign to immutable {what} '{name}'{hint}"
            case ast.Unary(op=UnaryOp.DEREF, operand=operand):
                inner = self._expr(operand)
                if is_lenient(inner):
                    return self._record(expr, ERROR), True, ""
                if not isinstance(inner, RefType):
                    self.error(f"cannot dereference {_a(inner)}", expr.span)
                    return self._record(expr, ERROR), True, ""
                return (
                    self._record(expr, inner.inner),
                    inner.mutable,
                    _SHARED_WRITE,
                )
            case ast.FieldAccess() | ast.Index():
                return self._place_chain(expr)
        self.error(
            "expected a place: a variable, '*expr', a field or an index", expr.span
        )
        self._expr(expr)
        return ERROR, True, ""

    def _place_chain(self, expr: ast.FieldAccess | ast.Index) -> tuple[Type, bool, str]:
        """A field or index place, and the chain of them under it, such as
        ``a.b[i].c``, without recursing down the chain (GRAMMAR.md D16).
        Each link looks through a reference to the place it is part of (S7).
        A chain on a temporary value is not mutable."""
        spine: list[ast.FieldAccess | ast.Index] = [expr]
        while isinstance(link := spine[-1].target, (ast.FieldAccess, ast.Index)):
            spine.append(link)
        base = spine[-1].target
        if isinstance(base, ast.Name) or (
            isinstance(base, ast.Unary) and base.op is UnaryOp.DEREF
        ):
            t, mutable, reason = self._place_info(base)
            through = True
        else:
            t = self._value(base)
            mutable, reason = False, "cannot assign to a part of a temporary value"
            through = False
        for link in reversed(spine):
            if through and isinstance(t, RefType):
                mutable, reason = t.mutable, _SHARED_WRITE
                t = t.inner
            through = True
            remote = (
                self._remote_field(link) if isinstance(link, ast.FieldAccess) else None
            )
            if remote is not None:
                # A remote processor's variable is written by name (W7).
                t, mutable, reason = remote, True, ""
            elif isinstance(link, ast.FieldAccess):
                t = self._field_type(t, link.name, link.span)
            else:
                t = self._index_type(t, link.index, link.span)
            self._record(link, t)
        return t, mutable, reason

    # Expressions (§3).

    def _value(self, expr: ast.Expr) -> Type:
        """Check an expression used as a value: references aren't values (S11)."""
        return self._as_value(expr, self._expr(expr))

    def _as_value(self, expr: ast.Expr, t: Type) -> Type:
        """``expr``, already checked to be of type ``t``, used as a value."""
        if isinstance(t, RefType):
            self.error(
                "a reference can only be dereferenced or passed to a call",
                expr.span,
            )
            return ERROR
        return t

    def _returned(self, expr: ast.Expr) -> Type:
        """Check a function's result: a value, except that a reference is
        not reported again when the return type was already rejected for
        being one."""
        if not self.ctx.ref_return:
            return self._value(expr)
        t = self._expr(expr)
        return ERROR if isinstance(t, RefType) else t

    def _resolve_value(self, expr: ast.Name) -> Binding | None:
        binding = self._lookup(expr.name)
        if binding is not None:
            self.result.names[id(expr)] = binding
            return binding
        if expr.name in self.result.functions or expr.name in BUILTIN_FUNCTIONS:
            self.error(
                f"'{expr.name}' is a function; functions can only be called",
                expr.span,
            )
        elif expr.name in self.ctx.unbound:
            self.error(
                f"'{expr.name}' is out of scope: a unit is bound only inside "
                "its 'ubind' block",
                expr.span,
            )
        else:
            self.error(f"unknown name '{expr.name}'", expr.span)
        return None

    def _expr(self, expr: ast.Expr) -> Type:
        t = self._expr_inner(expr)
        return self._record(expr, t)

    def _expr_inner(self, expr: ast.Expr) -> Type:
        match expr:
            case ast.NumberLit():
                return NUMBER
            case ast.StringLit():
                return STR
            case ast.BoolLit():
                return BOOL
            case ast.NullLit():
                return NULL
            case ast.UnitLit():
                return UNIT
            case ast.ConstantLit(name=name) if (
                name not in CONSTANTS and name in PROPERTIES
            ):
                self.error(
                    f"'@{name}' is a property: it can only be sensed, as in "
                    f"'b.sensor(@{name})'",
                    expr.span,
                )
                return ERROR
            case ast.ConstantLit(name=name):
                if name not in CONSTANTS:
                    self.error(f"unknown constant '@{name}'", expr.span)
                    return ERROR
                return CONSTANTS[name]
            case ast.Name():
                binding = self._resolve_value(expr)
                return ERROR if binding is None else binding.type
            case ast.EnumVariant(enum=enum, variant=variant):
                info = self.result.enums.get(enum)
                if info is None:
                    self.error(f"unknown enum '{enum}'{renamed(enum)}", expr.span)
                    return ERROR
                if variant not in info.variants:
                    self.error(f"enum '{enum}' has no variant '{variant}'", expr.span)
                    return ERROR
                return EnumType(enum)
            case ast.StructLit():
                return self._struct_lit(expr)
            case ast.ArrayLit(elements=elements):
                types = [(self._value(e), e.span) for e in elements]
                element = self._join(types, "array elements")
                if isinstance(element, NeverType):
                    element = ERROR
                return ArrayType(element, len(elements))
            case ast.ArrayRepeat(value=value, count=count):
                t = self._value(value)
                if not is_lenient(t) and not is_copy(t):
                    self.error(
                        f"'[e; N]' copies its value, but {_a(t)} is a move type; "
                        "list the elements instead",
                        value.span,
                    )
                return ArrayType(ERROR if isinstance(t, NeverType) else t, count)
            case ast.Unary():
                return self._unary(expr)
            case ast.Binary():
                return self._binary(expr)
            case ast.Call(callee=ast.FieldAccess()) | ast.FieldAccess() | ast.Index():
                return self._postfix(expr)
            case ast.Call():
                return self._call(expr)
            case ast.Block():
                return self._block(expr)
            case ast.If():
                return self._if(expr)
            case ast.Bind():
                return self._bind(expr)
            case ast.While(condition=condition, body=body):
                self._condition(condition)
                self._loop_body(body)
                return UNIT
            case ast.Repeat(body=body, condition=condition):
                self._loop_body(body)
                self._condition(condition)
                return UNIT
            case ast.For():
                return self._for(expr)
            case ast.Match():
                return self._match(expr)
        raise AssertionError(f"unknown expression {expr!r}")

    def _condition(self, expr: ast.Expr) -> None:
        t = self._value(expr)
        self._expect_type(
            t, BOOL, expr.span, lambda: f"a condition must be a bool, found {_a(t)}"
        )

    def _loop_body(self, body: ast.Block) -> None:
        self.ctx.loop_depth += 1
        t = self._block(body)
        self.ctx.loop_depth -= 1
        self._expect_type(
            t,
            UNIT,
            body.tail.span if body.tail else body.span,
            lambda: f"a loop body must have type (), found {_a(t)}",
        )

    def _struct_lit(self, expr: ast.StructLit) -> Type:
        info = self.result.structs.get(expr.name)
        if info is None:
            if expr.name in self.result.enums:
                self.error(f"'{expr.name}' is an enum, not a struct", expr.span)
            else:
                self.error(f"unknown struct '{expr.name}'", expr.span)
            for f in expr.fields:
                self._value(f.value)
            return ERROR
        given: set[str] = set()
        for f in expr.fields:
            t = self._value(f.value)
            if f.name in given:
                self.error(f"field '{f.name}' is given twice", f.span)
                continue
            given.add(f.name)
            if f.name not in info.fields:
                self.error(f"struct '{expr.name}' has no field '{f.name}'", f.span)
                continue
            self._expect_type(t, info.fields[f.name], f.value.span)
        missing = [name for name in info.fields if name not in given]
        if missing:
            names = ", ".join(f"'{m}'" for m in missing)
            self.error(f"missing field(s) {names} in '{expr.name}'", expr.span)
        return StructType(expr.name)

    def _field_type(self, base: Type, name: str, span: Span) -> Type:
        if is_lenient(base):
            return ERROR
        if not isinstance(base, StructType):
            self.error(f"{_a(base)} has no fields", span)
            return ERROR
        fields = self.result.structs[base.name].fields
        if name not in fields:
            self.error(f"struct '{base.name}' has no field '{name}'", span)
            return ERROR
        return fields[name]

    def _index_type(self, base: Type, index: ast.Expr, span: Span) -> Type:
        index_type = self._value(index)
        self._expect_type(
            index_type,
            NUMBER,
            index.span,
            lambda: f"an index must be a number, found {_a(index_type)}",
        )
        if is_lenient(base):
            return ERROR
        if not isinstance(base, ArrayType):
            self.error(f"cannot index {_a(base)}", span)
            return ERROR
        constant = _constant_index(index)
        if constant is not None and (
            constant != int(constant) or not 0 <= constant < base.size
        ):
            self.error(
                f"index {constant:g} is out of range for {base} "
                f"(valid: 0 to {base.size - 1})",
                index.span,
            )
        return base.element

    def _unary(self, expr: ast.Unary) -> Type:
        op = expr.op
        if op in (UnaryOp.BORROW, UnaryOp.BORROW_MUT):
            self.error(
                "'&' and '&mut' can only be used on a call argument",
                expr.span,
            )
            self._expr(expr.operand)
            return ERROR
        if op is UnaryOp.DEREF:
            t = self._expr(expr.operand)
            if is_lenient(t):
                return ERROR
            if not isinstance(t, RefType):
                self.error(f"cannot dereference {_a(t)}", expr.span)
                return ERROR
            return t.inner
        t = self._value(expr.operand)
        expected = BOOL if op is UnaryOp.NOT else NUMBER
        self._expect_type(
            t,
            expected,
            expr.operand.span,
            lambda: f"'{op.value}' needs {_a(expected)}, found {_a(t)}",
        )
        return expected

    def _binary(self, expr: ast.Binary) -> Type:
        """Check a binary operator and the left-associative chain under it,
        such as ``a + b + c + …``, without recursing down the chain: a chain
        is one nesting level however long it is (GRAMMAR.md D16). Each node
        is checked as recursion would check it, in the same order."""
        spine = [expr]
        while isinstance(spine[-1].left, ast.Binary):
            spine.append(spine[-1].left)
        for node in spine:
            # `..` reports before its operands are checked.
            if node.op is BinaryOp.RANGE:
                self.error("'..' is only allowed in a 'for' header", node.span)
        left = self._value(spine[-1].left)
        for node in reversed(spine[1:]):
            t = self._record(node, self._binary_node(node, left))
            left = self._as_value(node, t)
        return self._binary_node(expr, left)

    def _binary_node(self, expr: ast.Binary, left: Type) -> Type:
        """Check a binary operator whose left operand has type ``left``."""
        op = expr.op
        if op is BinaryOp.RANGE:
            self._value(expr.right)
            return ERROR
        right = self._value(expr.right)
        if op in _ARITHMETIC or op in _ORDERING:
            for t, side in ((left, expr.left), (right, expr.right)):
                self._expect_type(
                    t,
                    NUMBER,
                    side.span,
                    partial(_found, f"'{op.value}' needs numbers", t),
                )
            return NUMBER if op in _ARITHMETIC else BOOL
        if op in _LOGICAL:
            for t, side in ((left, expr.left), (right, expr.right)):
                self._expect_type(
                    t,
                    BOOL,
                    side.span,
                    partial(_found, f"'{op.value}' needs bools", t),
                )
            return BOOL
        assert op in _EQUALITY
        if is_lenient(left) or is_lenient(right):
            return BOOL
        if (left == NULL and is_nullable(right)) or (
            right == NULL and is_nullable(left)
        ):
            return BOOL
        if left != right:
            self.error(f"cannot compare {_a(left)} with {_a(right)}", expr.span)
        elif not is_equatable(left):
            self.error(
                f"values of type {left} cannot be compared with '{op.value}'", expr.span
            )
        return BOOL

    def _if(self, expr: ast.If) -> Type:
        self._condition(expr.condition)
        then_type = self._block(expr.then)
        if expr.otherwise is None:
            self._expect_type(
                then_type,
                UNIT,
                expr.then.tail.span if expr.then.tail else expr.then.span,
                lambda: (
                    f"an 'if' without 'else' must have type (), found {_a(then_type)}"
                ),
            )
            return UNIT
        else_type = self._expr(expr.otherwise)
        return self._join(
            [(then_type, expr.then.span), (else_type, expr.otherwise.span)],
            "'if' and 'else' branches",
        )

    def _for(self, expr: ast.For) -> Type:
        iterable = expr.iterable
        var_type: Type
        if isinstance(iterable, ast.Binary) and iterable.op is BinaryOp.RANGE:
            for side in (iterable.left, iterable.right):
                t = self._value(side)
                self._expect_type(
                    t,
                    NUMBER,
                    side.span,
                    partial(_found, "a range needs numbers", t),
                )
            self._record(iterable, UNIT)
            var_type = NUMBER
        else:
            t = self._expr(iterable)
            if isinstance(t, RefType):
                t = t.inner
            if is_lenient(t):
                var_type = ERROR
            elif not isinstance(t, ArrayType):
                self.error(
                    f"'for' iterates over a range 'a..b' or an array, found {_a(t)}",
                    iterable.span,
                )
                var_type = ERROR
            else:
                var_type = t.element
                if not is_copy(var_type):
                    self.error(
                        f"'for' copies each element, but {_a(var_type)} is a move "
                        "type; index the array instead",
                        iterable.span,
                    )
        self.scopes.append({})
        binding = Binding(expr.var, var_type, "for", False, False, expr)
        self.result.bindings[id(expr)] = binding
        self._declare(binding)
        iterated = None
        if not (isinstance(iterable, ast.Binary) and iterable.op is BinaryOp.RANGE):
            iterated = self._borrowed_place(iterable)
        if iterated is not None:
            self.ctx.iterated.append(iterated)
        self._loop_body(expr.body)
        if iterated is not None:
            self.ctx.iterated.pop()
        self.scopes.pop()
        return UNIT

    # Calls and borrowing (§3.5, §7, §9).

    def _operation(self, expr: ast.Call, op: Operation, receiver: Type | None) -> Type:
        """Check a call of a Mindustry operation (MINDUSTRY.md §2)."""
        self.result.operations[id(expr)] = op
        if len(expr.args) != len(op.params):
            self.error(
                f"'{op.method}' takes {len(op.params)} argument(s), "
                f"but {len(expr.args)} were given",
                expr.span,
            )
        if op.method == "sensor":
            return self._sensed(expr, receiver)
        for arg, (_, expected) in zip(expr.args, op.params, strict=False):
            # Radar filters and the like are MLOG keywords: constants.
            if isinstance(expected, EnumType) and not (
                isinstance(arg, ast.EnumVariant) and arg.enum == expected.name
            ):
                self.error(f"expected a constant {expected.name}::… variant", arg.span)
                self._expr(arg)
                continue
            t = self._value(arg)
            self._expect_type(t, expected, arg.span)
        for arg in expr.args[len(op.params) :]:
            self._expr(arg)
        return op.returns

    def _sensed(self, expr: ast.Call, receiver: Type | None) -> Type:
        """``sensor`` takes a constant, which sets the type (MINDUSTRY.md W3)."""
        if len(expr.args) != 1:
            return ERROR
        (arg,) = expr.args
        if isinstance(arg, ast.ConstantLit) and arg.name == "type":
            # A building's block, or a unit's type.
            self._record(arg, PROPERTY)
            return UNIT_TYPE if receiver == UNIT_REF else BLOCK
        if isinstance(arg, ast.ConstantLit) and arg.name in PROPERTIES:
            self._record(arg, PROPERTY)
            return PROPERTIES[arg.name]
        if isinstance(arg, ast.ConstantLit) and CONSTANTS.get(arg.name) in (
            ITEM,
            LIQUID,
        ):
            self._expr(arg)
            return NUMBER
        self.error(
            "'sensor' takes an item, a liquid or a property constant, "
            "such as @copper or @health",
            arg.span,
        )
        self._expr(arg)
        return ERROR

    def _postfix(self, expr: ast.Expr) -> Type:
        """A field access, an index or a method call, and the chain of them
        under it, such as ``a.b[0].c.d()``, without recursing down the chain
        (GRAMMAR.md D16). The innermost operand is checked first, then each
        link outwards, as recursion would; every link but ``expr`` itself
        has its type recorded here, ``expr``'s by ``_expr``."""
        spine = [expr]
        while (link := _postfix_operand(spine[-1])) is not None and (
            _postfix_operand(link) is not None
        ):
            spine.append(link)
        operand = _postfix_operand(spine[-1])
        assert operand is not None
        t = self._expr(operand)
        for link in reversed(spine[1:]):
            t = self._record(link, self._postfix_link(link, t))
        return self._postfix_link(expr, t)

    def _postfix_link(self, expr: ast.Expr, operand: Type) -> Type:
        """One link of a postfix chain, whose operand has type ``operand``."""
        if isinstance(expr, ast.Call):
            assert isinstance(expr.callee, ast.FieldAccess)
            return self._method_call(expr, self._as_value(expr.callee.target, operand))
        if isinstance(operand, RefType):
            operand = operand.inner
        if isinstance(expr, ast.FieldAccess):
            remote = self._remote_field(expr)
            if remote is not None:
                return remote
            return self._field_type(operand, expr.name, expr.span)
        assert isinstance(expr, ast.Index)
        return self._index_type(operand, expr.index, expr.span)

    def _method_call(self, expr: ast.Call, receiver: Type) -> Type:
        """``r.m(…)``, its receiver ``r`` already checked as a value."""
        callee = expr.callee
        assert isinstance(callee, ast.FieldAccess)
        op = METHODS.get((receiver, callee.name))
        if op is None:
            if receiver in (BUILDING, UNIT_REF):
                self.error(
                    f"{_a(receiver)} has no method '{callee.name}'"
                    f"{renamed(callee.name, receiver)}",
                    callee.span,
                )
            elif not is_lenient(receiver):
                self.error("only named functions can be called", callee.span)
            for arg in expr.args:
                self._expr(arg)
            return ERROR
        if op.binds:
            self._controlled(callee.target, op)
        return self._operation(expr, op, receiver)

    def _call(self, expr: ast.Call) -> Type:
        callee = expr.callee
        if isinstance(callee, ast.FieldAccess):
            return self._method_call(expr, self._value(callee.target))
        if (
            isinstance(callee, ast.Name)
            and callee.name in FUNCTIONS
            and callee.name not in self.result.functions
        ):
            return self._operation(expr, FUNCTIONS[callee.name], None)
        if not isinstance(callee, ast.Name):
            self.error("only named functions can be called", callee.span)
            for arg in expr.args:
                self._expr(arg)
            return ERROR
        sig = self.result.functions.get(callee.name) or BUILTIN_FUNCTIONS.get(
            callee.name
        )
        if sig is None:
            if self._lookup(callee.name) is not None:
                self.error(
                    f"'{callee.name}' is a variable, not a function", callee.span
                )
            else:
                self.error(
                    f"unknown function '{callee.name}'{renamed(callee.name)}",
                    callee.span,
                )
            for arg in expr.args:
                self._expr(arg)
            return ERROR
        self.result.names[id(callee)] = sig
        if sig.node is not None:
            self.ctx.calls.add(sig.name)

        if len(expr.args) != len(sig.params):
            self.error(
                f"'{sig.name}' takes {len(sig.params)} argument(s), "
                f"but {len(expr.args)} were given",
                expr.span,
            )

        borrows: list[tuple[_Place, bool, Span]] = []
        for i, arg in enumerate(expr.args):
            expected = sig.params[i][1] if i < len(sig.params) else ERROR
            if sig.name == PRINT and sig.node is None:
                if isinstance(arg, ast.Unary) and arg.op in (
                    UnaryOp.BORROW,
                    UnaryOp.BORROW_MUT,
                ):
                    self.error("'print' takes a value, not a borrow", arg.span)
                    self._expr(arg.operand)
                    continue
                t = self._value(arg)
                if not is_lenient(t) and (t == UNIT or not is_copy(t)):
                    self.error(f"cannot print {_a(t)}", arg.span)
                continue
            self._argument(arg, expected, borrows)

        # Call-local borrow check (§7.2).
        for i, (place, mutable, span) in enumerate(borrows):
            for other, other_mutable, _ in borrows[:i]:
                if (mutable or other_mutable) and place.overlaps(other):
                    kind = "mutably " if mutable and other_mutable else ""
                    self.error(
                        f"'{place.root.name}' is {kind}borrowed twice in one call "
                        "while one borrow is '&mut'",
                        span,
                    )
                    break
        if sig.node is not None:
            caller = self.ctx.function.name if self.ctx.function else ""
            args = tuple(
                b if isinstance(b := self.result.names.get(id(a)), Binding) else None
                for a in expr.args
            )
            self.unit_calls.append(
                _UnitCall(caller, sig.name, self.ctx.bound, args, expr.span)
            )
        return sig.returns

    def _argument(
        self, arg: ast.Expr, expected: Type, borrows: list[tuple[_Place, bool, Span]]
    ) -> None:
        if isinstance(arg, ast.Unary) and arg.op in (
            UnaryOp.BORROW,
            UnaryOp.BORROW_MUT,
        ):
            mutable = arg.op is UnaryOp.BORROW_MUT
            operand = arg.operand
            if not isinstance(operand, (ast.Name, ast.FieldAccess, ast.Index)) and not (
                isinstance(operand, ast.Unary) and operand.op is UnaryOp.DEREF
            ):
                self.error(
                    "can only borrow a place: a variable, a field, an index or '*p'",
                    operand.span,
                )
                self._expr(operand)
                self._record(arg, ERROR)
                return
            t = self._place(operand, write=mutable)
            shared = self._shared_place(operand)
            if shared is not None:
                self.error(
                    f"cannot borrow {shared}: another processor may change it; "
                    "copy it into a 'let' first",
                    operand.span,
                )
                self._record(arg, ERROR)
                return
            if isinstance(t, RefType):
                self.error(
                    "cannot borrow a reference; pass it directly, or borrow "
                    "what it points to with '&*' or '&mut *'",
                    operand.span,
                )
                t = ERROR
            actual = RefType(t, mutable) if not is_lenient(t) else ERROR
            self._record(arg, actual)
            place = self._borrowed_place(operand)
            if place is not None:
                borrows.append((place, mutable, arg.span))
            if mutable:
                self._check_not_iterated(operand, "borrow '&mut'", arg.span)
            self._check_argument_type(actual, expected, arg.span)
            return

        t = self._expr(arg)
        if isinstance(t, RefType):
            # Passing a reference parameter on: an implicit re-borrow (S11).
            place = self._borrowed_place(arg)
            if place is not None:
                borrows.append((place, t.mutable, arg.span))
            if t.mutable:
                self._check_not_iterated(arg, "pass '&mut'", arg.span)
            self._check_argument_type(t, expected, arg.span)
            return
        if isinstance(expected, RefType):
            if is_lenient(t):
                return
            amp = "&mut " if expected.mutable else "&"
            self.error(
                f"expected {_a(expected)}; pass a borrow such as '{amp}x'",
                arg.span,
            )
            return
        self._expect_type(t, expected, arg.span)

    def _check_argument_type(self, actual: Type, expected: Type, span: Span) -> None:
        if is_lenient(actual) or is_lenient(expected):
            return
        if not isinstance(expected, RefType):
            self.error(f"expected {_a(expected)}, found a reference {actual}", span)
            return
        assert isinstance(actual, RefType)
        if actual.inner != expected.inner and not is_lenient(actual.inner):
            self.error(f"expected {expected}, found {actual}", span)
        elif expected.mutable and not actual.mutable:
            self.error(f"expected {expected}, found {actual}; borrow with '&mut'", span)

    def _check_not_iterated(self, target: ast.Expr, what: str, span: Span) -> None:
        """A `for` loop's array can't change while it is iterated (S17)."""
        place = self._borrowed_place(target)
        if place is None:
            return
        for iterated in self.ctx.iterated:
            if place.overlaps(iterated):
                self.error(
                    f"cannot {what} '{iterated.root.name}' or its elements while "
                    "a 'for' loop iterates over it",
                    span,
                )
                return

    def _borrowed_place(self, expr: ast.Expr) -> _Place | None:
        """The binding and path a borrow refers to, for overlap checks."""
        path: list[str | int | None] = []
        node = expr
        while True:
            match node:
                case ast.Name():
                    binding = self.result.names.get(id(node))
                    if not isinstance(binding, Binding):
                        return None
                    return _Place(binding, tuple(reversed(path)))
                case ast.FieldAccess(target=target, name=name):
                    path.append(name)
                    node = target
                case ast.Index(target=target, index=index):
                    c = _constant_index(index)
                    path.append(int(c) if c is not None and c == int(c) else None)
                    node = target
                case ast.Unary(op=UnaryOp.DEREF, operand=operand):
                    node = operand
                case _:
                    return None

    # match (§10).

    def _match(self, expr: ast.Match) -> Type:
        scrutinee = self._value(expr.scrutinee)
        if not is_lenient(scrutinee) and not is_equatable(scrutinee):
            self.error(f"cannot match on {_a(scrutinee)}", expr.scrutinee.span)
            scrutinee = ERROR

        seen: set[object] = set()
        wildcard = False
        arm_types: list[tuple[Type, Span]] = []
        for arm in expr.arms:
            if wildcard:
                self.error(
                    "unreachable arm: an earlier '_' matches everything", arm.span
                )
            key = self._pattern(arm.pattern, scrutinee)
            if key is _WILDCARD:
                wildcard = True
            elif key is not None:
                if key in seen:
                    self.error(
                        "unreachable arm: this pattern is already matched", arm.span
                    )
                seen.add(key)
            arm_types.append((self._expr(arm.body), arm.body.span))

        if not wildcard and not is_lenient(scrutinee):
            missing: list[str] = []
            if isinstance(scrutinee, EnumType):
                variants = self.result.enums[scrutinee.name].variants
                missing = [
                    f"{scrutinee.name}::{v}"
                    for v in variants
                    if ("variant", v) not in seen
                ]
            elif scrutinee == BOOL:
                missing = [
                    str(v).lower()
                    for v in (True, False)
                    if ("lit", BOOL, v) not in seen
                ]
            else:
                missing = ["_"]
            if missing:
                self.error(
                    f"'match' is not exhaustive: missing {', '.join(missing)}",
                    expr.span,
                )
        if not expr.arms:
            return (
                NEVER
                if isinstance(scrutinee, EnumType)
                and not self.result.enums[scrutinee.name].variants
                else UNIT
            )
        return self._join(arm_types, "'match' arms")

    def _pattern(self, pattern: ast.Pattern, scrutinee: Type) -> object:
        """Check a pattern. Returns a key identifying what it matches."""
        match pattern:
            case ast.WildcardPattern():
                return _WILDCARD
            case ast.LiteralPattern(value=value):
                t = self._expr(value)
                if not is_lenient(t) and not is_lenient(scrutinee) and t != scrutinee:
                    self.error(
                        f"this pattern is {_a(t)}, but the value matched is {_a(scrutinee)}",
                        pattern.span,
                    )
                    return None
                literal = getattr(value, "value", None)
                if isinstance(value, ast.ConstantLit):
                    literal = value.name
                return ("lit", t, literal)
            case ast.VariantPattern(enum=enum, variant=variant):
                info = self.result.enums.get(enum)
                if info is None:
                    self.error(f"unknown enum '{enum}'{renamed(enum)}", pattern.span)
                    return None
                if variant not in info.variants:
                    self.error(
                        f"enum '{enum}' has no variant '{variant}'", pattern.span
                    )
                    return None
                if not is_lenient(scrutinee) and scrutinee != EnumType(enum):
                    self.error(
                        f"this pattern is {_a(EnumType(enum))}, but the value matched "
                        f"is {_a(scrutinee)}",
                        pattern.span,
                    )
                    return None
                return ("variant", variant)
        raise AssertionError(f"unknown pattern {pattern!r}")


_WILDCARD = object()


def check(program: ast.Program) -> Analysis:
    """Check a parsed program. Errors are collected in ``Analysis.errors``."""
    return Checker(program).check()


def check_source(source: str) -> Analysis:
    """Parse and check Mist source. Syntax errors raise ``MistSyntaxError``."""
    from mist.syntax import parse

    return check(parse(source))


__all__ = (
    "Analysis",
    "Binding",
    "Diagnostic",
    "EnumInfo",
    "FunctionSig",
    "StructInfo",
    "check",
    "check_source",
)
