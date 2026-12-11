"""Definite assignment and moves (SEMANTICS.md S10 and S12).

A forward data-flow pass over a type-checked program. A binding holds a value
once it is declared with one, or assigned, and stops holding it when a move
takes the value away. The state at each point holds three sets:

- ``must``: bindings that hold a value on every path reaching this point;
- ``may``: bindings assigned on at least one such path, used to assign an
  immutable ``let x: T;`` only once;
- ``moved``: bindings moved on at least one such path, used to word errors.

Every use needs ``must``. Code that can't be reached has no state; it joins as
the identity.
"""

from __future__ import annotations

from dataclasses import dataclass, field

from mist.semantics.checker import Analysis, Binding, Diagnostic
from mist.semantics.types import RefType, Type, is_copy, is_lenient
from mist.syntax import ast
from mist.syntax.ast import AssignOp, BinaryOp, UnaryOp
from mist.syntax.tokens import Span


@dataclass
class _State:
    must: set[Binding] = field(default_factory=set)
    may: set[Binding] = field(default_factory=set)
    moved: set[Binding] = field(default_factory=set)

    def copy(self) -> _State:
        return _State(set(self.must), set(self.may), set(self.moved))


def _copy(state: _State | None) -> _State | None:
    return None if state is None else state.copy()


def _join(a: _State | None, b: _State | None) -> _State | None:
    """The state after two paths meet. ``None`` is an unreachable path."""
    if a is None:
        return _copy(b)
    if b is None:
        return a.copy()
    return _State(a.must & b.must, a.may | b.may, a.moved | b.moved)


@dataclass
class _Loop:
    outer: frozenset[Binding]
    """Bindings declared outside the loop."""
    entry: _State | None
    breaks: _State | None = None
    continues: _State | None = None


class _Flow:
    def __init__(self, analysis: Analysis):
        self.analysis = analysis
        self.errors: list[Diagnostic] = []
        self.state: _State | None = _State()
        self.loops: list[_Loop] = []
        self.declared: set[Binding] = set()
        """Bindings declared so far in the current body."""
        self.move_sites: dict[Binding, Span] = {}
        """Where each binding was last moved."""
        self.reported_loop_moves: set[Span] = set()

    def error(self, message: str, span: Span) -> None:
        self.errors.append(Diagnostic(message, span))

    def _binding(self, expr: ast.Name) -> Binding | None:
        b = self.analysis.names.get(id(expr))
        # A link always holds its block (MINDUSTRY.md W1), and an exported
        # variable is never uninitialized or moved: it is the processor's (W6).
        return (
            b if isinstance(b, Binding) and b.kind not in ("link", "export") else None
        )

    def _type(self, expr: ast.Expr) -> Type | None:
        return self.analysis.types.get(id(expr))

    # Bodies.

    def _reset(self) -> None:
        self.state = _State()
        self.loops = []
        self.declared = set()

    def body(self, node: ast.Function) -> None:
        self._reset()
        for p in node.params:
            self.declare(self.analysis.bindings.get(id(p)), assigned=True)
        self.expr(node.body, consume=True)

    def statements(self, statements: list[ast.Stmt]) -> None:
        self._reset()
        for stmt in statements:
            self.stmt(stmt)

    # Bindings.

    def declare(self, b: Binding | None, assigned: bool) -> None:
        if b is None:
            return
        self.declared.add(b)
        if self.state is None:
            return
        # A loop body declares its bindings afresh on each iteration.
        self.state.may.discard(b)
        self.state.moved.discard(b)
        if assigned:
            self.state.must.add(b)
        else:
            self.state.must.discard(b)

    def read(self, expr: ast.Name) -> Binding | None:
        """A use of a binding's value: it must hold one."""
        b = self._binding(expr)
        if b is None or self.state is None or b in self.state.must:
            return b
        if b in self.state.moved:
            message = f"'{b.name}' is used after it was moved"
            if b in self.state.may or not b.declared_without_value:
                message += " (assign it a new value first)"
        elif b in self.state.may:
            message = f"variable '{b.name}' may be unassigned here"
        else:
            message = f"variable '{b.name}' is used before it is assigned"
        self.error(message, expr.span)
        # Report each binding once on a path (S15).
        self.state.must.add(b)
        self.state.moved.discard(b)
        return b

    def move(self, b: Binding, span: Span) -> None:
        if self.state is None:
            return
        self.state.must.discard(b)
        self.state.moved.add(b)
        self.move_sites[b] = span

    def assign(self, expr: ast.Name) -> None:
        b = self._binding(expr)
        if b is None or self.state is None:
            return
        if b.declared_without_value and not b.mutable:
            if any(b in loop.outer for loop in self.loops):
                self.error(
                    f"immutable variable '{b.name}' is assigned in a loop, which "
                    "could assign it more than once (declare it with 'let mut')",
                    expr.span,
                )
            elif b in self.state.may:
                message = (
                    "is already assigned"
                    if b in self.state.must
                    else "may already be assigned"
                )
                self.error(
                    f"immutable variable '{b.name}' {message} "
                    "(declare it with 'let mut')",
                    expr.span,
                )
        self.state.must.add(b)
        self.state.may.add(b)
        self.state.moved.discard(b)

    # Statements.

    def stmt(self, stmt: ast.Stmt) -> None:
        match stmt:
            case ast.Let(value=value):
                if value is not None:
                    self.expr(value, consume=True)
                self.declare(
                    self.analysis.bindings.get(id(stmt)),
                    assigned=value is not None or id(stmt) in self.analysis.null_init,
                )
            case ast.Assign(target=target, op=op, value=value):
                self.expr(value, consume=True)
                if isinstance(target, ast.Name) and op is AssignOp.ASSIGN:
                    self.assign(target)
                else:
                    # `x += e`, `x.f = e` and `a[i] = e` need `x` assigned (S10).
                    self.expr(target)
            case ast.Return(value=value):
                if value is not None:
                    self.expr(value, consume=True)
                self.state = None
            case ast.Break():
                if self.loops:
                    self.loops[-1].breaks = _join(self.loops[-1].breaks, self.state)
                self.state = None
            case ast.Continue():
                if self.loops:
                    loop = self.loops[-1]
                    loop.continues = _join(loop.continues, self.state)
                self.state = None
            case ast.ExprStmt(expr=expr):
                self.expr(expr, consume=True)

    # Expressions.

    def expr(self, expr: ast.Expr, consume: bool = False) -> None:
        """Visit an expression. With ``consume``, its value is used by value:
        a place with a move type is moved (S12)."""
        match expr:
            case ast.Name():
                b = self.read(expr)
                t = self._type(expr)
                if consume and b is not None and self._moves(t):
                    self.move(b, expr.span)
            case (
                ast.NumberLit()
                | ast.StringLit()
                | ast.BoolLit()
                | ast.NullLit()
                | ast.UnitLit()
                | ast.ConstantLit()
                | ast.EnumVariant()
            ):
                pass
            case ast.StructLit(fields=fields):
                for f in fields:
                    self.expr(f.value, consume=True)
            case ast.ArrayLit(elements=elements):
                for e in elements:
                    self.expr(e, consume=True)
            case ast.ArrayRepeat(value=value):
                self.expr(value)
            case ast.Unary(op=UnaryOp.DEREF, operand=operand):
                self.expr(operand)
                if consume and self._moves(self._type(expr)):
                    self._move_out(expr)
            case ast.Unary(operand=operand):
                # Borrows don't move (S12); other operators take copy types.
                self.expr(operand)
            case ast.Binary():
                # A left-associative chain, such as `a + b + c + …`, is
                # visited without recursing down it (GRAMMAR.md D16): its
                # leftmost operand first, then each right operand.
                spine = [expr]
                while isinstance(spine[-1].left, ast.Binary):
                    spine.append(spine[-1].left)
                self.expr(spine[-1].left)
                for node in reversed(spine):
                    if node.op in (BinaryOp.AND, BinaryOp.OR):
                        # The right operand may not run.
                        before = _copy(self.state)
                        self.expr(node.right)
                        self.state = _join(before, self.state)
                    else:
                        self.expr(node.right)
            case ast.Call(args=args):
                for a in args:
                    self.expr(a, consume=True)
            case ast.FieldAccess() | ast.Index():
                # A chain such as `a.b[i].c` is visited without recursing
                # down it (GRAMMAR.md D16): its innermost operand first, then
                # each index, innermost first. Only the whole chain is used
                # by value.
                links: list[ast.FieldAccess | ast.Index] = [expr]
                while isinstance(
                    link := links[-1].target, (ast.FieldAccess, ast.Index)
                ):
                    links.append(link)
                self.expr(links[-1].target)
                for link in reversed(links):
                    if isinstance(link, ast.Index):
                        self.expr(link.index)
                if consume and self._moves(self._type(expr)):
                    self._move_out(expr)
            case ast.Block(statements=statements, tail=tail):
                for stmt in statements:
                    self.stmt(stmt)
                if tail is not None:
                    self.expr(tail, consume)
            case ast.If(condition=condition, then=then, otherwise=otherwise):
                self.expr(condition)
                before = _copy(self.state)
                self.expr(then, consume)
                after_then = self.state
                self.state = before
                if otherwise is not None:
                    self.expr(otherwise, consume)
                self.state = _join(after_then, self.state)
            case ast.Bind(target=target, body=body, otherwise=otherwise):
                self.expr(target)
                before = _copy(self.state)
                self.declare(self.analysis.bindings.get(id(expr)), assigned=True)
                self.expr(body, consume=True)
                after_body = self.state
                self.state = before
                if otherwise is not None:
                    self.expr(otherwise, consume=True)
                self.state = _join(after_body, self.state)
            case ast.Match(scrutinee=scrutinee, arms=arms):
                self.expr(scrutinee)
                before = self.state
                result: _State | None = None
                for arm in arms:
                    self.state = _copy(before)
                    self.expr(arm.body, consume)
                    result = _join(result, self.state)
                self.state = result if arms else before
            case ast.While(condition=condition, body=body):
                self.expr(condition)
                loop = self._enter_loop()
                self.expr(body, consume=True)
                self._leave_loop(loop, _join(self.state, loop.continues))
                self.state = self._loop_exit(loop)
            case ast.Repeat(body=body, condition=condition):
                loop = self._enter_loop()
                self.expr(body, consume=True)
                # `continue` jumps to the condition; the body runs at least once.
                self.state = _join(self.state, loop.continues)
                self.expr(condition)
                self._leave_loop(loop, self.state)
                self.state = _join(self.state, loop.breaks)
            case ast.For(iterable=iterable, body=body):
                self.expr(iterable)
                loop = self._enter_loop()
                self.declare(self.analysis.bindings.get(id(expr)), assigned=True)
                self.expr(body, consume=True)
                self._leave_loop(loop, _join(self.state, loop.continues))
                self.state = self._loop_exit(loop)
            case _:
                raise AssertionError(f"unknown expression {expr!r}")

    def _moves(self, t: Type | None) -> bool:
        return t is not None and not is_lenient(t) and not is_copy(t)

    def _move_out(self, expr: ast.Expr) -> None:
        """Moving out of a field, an element or a reference is an error (S12)."""
        root = expr
        through_reference = False
        while True:
            match root:
                case ast.FieldAccess(target=target) | ast.Index(target=target):
                    root = target
                case ast.Unary(op=UnaryOp.DEREF):
                    through_reference = True
                    break
                case ast.Name():
                    through_reference |= isinstance(self._type(root), RefType)
                    break
                case _:
                    # A part of a temporary value: nothing else can use it.
                    return
        if through_reference:
            message = "cannot move a value out of a reference"
        elif isinstance(expr, ast.FieldAccess):
            message = "cannot move a field out of a struct"
        else:
            message = "cannot move an element out of an array"
        self.error(f"{message}; pass it by reference instead", expr.span)

    # Loops.

    def _enter_loop(self) -> _Loop:
        loop = _Loop(outer=frozenset(self.declared), entry=_copy(self.state))
        self.loops.append(loop)
        return loop

    def _leave_loop(self, loop: _Loop, back: _State | None) -> None:
        """Check the state that starts the next iteration (S12, moves in loops)."""
        self.loops.pop()
        if loop.entry is None or back is None:
            return
        for b in loop.entry.must - back.must:
            if b in loop.outer and b in back.moved:
                span = self.move_sites[b]
                if span not in self.reported_loop_moves:
                    self.reported_loop_moves.add(span)
                    self.error(
                        f"'{b.name}' is moved in a loop; assign it a new value "
                        "before the next iteration",
                        span,
                    )

    def _loop_exit(self, loop: _Loop) -> _State | None:
        """The state after a `while` or `for`, whose body may run zero times.

        The loop ends at its head, reached from the entry and from the end of
        every iteration, or at a `break`.
        """
        entry = loop.entry
        head = _join(_join(entry, self.state), loop.continues)
        if head is not None and entry is not None:
            # Assignments in the body may have run, but aren't certain.
            head.must &= entry.must
        return _join(head, loop.breaks)


def check_flow(analysis: Analysis) -> list[Diagnostic]:
    """Check definite assignment and moves (S10, S12) on a typed program."""
    flow = _Flow(analysis)
    for node in analysis.program.body:
        if isinstance(node, ast.Function):
            flow.body(node)
    flow.statements([n for n in analysis.program.body if isinstance(n, ast.Stmt)])
    return flow.errors
