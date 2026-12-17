"""Recursive-descent parser for Mist (GRAMMAR.md).

Operator levels 1-11 of GRAMMAR.md §6.1 are parsed by operator precedence in
``_operators``, with pending operators on an explicit stack. ``_unary``
handles levels 12-13, ``_postfix`` level 14 and ``_primary`` the operands.

Nesting is bounded by ``MAX_EXPRESSION_DEPTH`` (GRAMMAR.md D16). Every
recursive path through the grammar opens a level with ``_enter`` and closes it
in a ``finally``, and no level costs more than six Python frames. So the limit
is reached long before Python's recursion limit, and the parser reports the
same error at the same token whether it runs as Python or compiled by mypyc.
"""

import dataclasses
from collections.abc import Callable

from mist.syntax import ast
from mist.syntax.ast import AssignOp, BinaryOp, UnaryOp
from mist.syntax.lexer import tokenize
from mist.syntax.tokens import MistSyntaxError, Span, Token, TokenKind

K = TokenKind

_ASSIGN_OPS = {
    K.EQ: AssignOp.ASSIGN,
    K.PLUS_EQ: AssignOp.ADD,
    K.MINUS_EQ: AssignOp.SUB,
    K.STAR_EQ: AssignOp.MUL,
    K.SLASH_EQ: AssignOp.DIV,
    K.PERCENT_EQ: AssignOp.MOD,
}

# The deepest that expressions, blocks and types may nest (GRAMMAR.md D16).
MAX_EXPRESSION_DEPTH = 128

# Infix operators of levels 1-11 (GRAMMAR.md §6.1): token -> (level, operator).
_BINARY: dict[TokenKind, tuple[int, BinaryOp]] = {
    K.DOT_DOT: (1, BinaryOp.RANGE),
    K.OR: (2, BinaryOp.OR),
    K.AND: (3, BinaryOp.AND),
    K.EQ_EQ: (5, BinaryOp.EQ),
    K.BANG_EQ: (5, BinaryOp.NE),
    K.LT: (5, BinaryOp.LT),
    K.LT_EQ: (5, BinaryOp.LE),
    K.GT: (5, BinaryOp.GT),
    K.GT_EQ: (5, BinaryOp.GE),
    K.PIPE: (6, BinaryOp.BIT_OR),
    K.CARET: (7, BinaryOp.BIT_XOR),
    K.AMP: (8, BinaryOp.BIT_AND),
    K.LT_LT: (9, BinaryOp.SHL),
    K.GT_GT: (9, BinaryOp.SHR),
    K.PLUS: (10, BinaryOp.ADD),
    K.MINUS: (10, BinaryOp.SUB),
    K.STAR: (11, BinaryOp.MUL),
    K.SLASH: (11, BinaryOp.DIV),
    K.PERCENT: (11, BinaryOp.MOD),
}

# The level of prefix `not`, between `and` and the comparisons.
_NOT_LEVEL = 4

# Non-associative levels, with the error for chaining them.
_NON_ASSOCIATIVE = {
    1: "'..' cannot be chained; use parentheses",
    5: "comparison operators cannot be chained; use parentheses",
}

# Prefix operators of level 12. `**` in prefix position is two dereferences.
_PREFIX = {K.MINUS, K.TILDE, K.STAR, K.STAR_STAR, K.AMP}

_BLOCK_LIKE_STARTS = {K.LBRACE, K.IF, K.MATCH, K.WHILE, K.FOR, K.UBIND, K.UNSAFE}

_ITEM_STARTS = {
    K.PUBLIC,
    K.INLINE,
    K.FUNC,
    K.STRUCT,
    K.ENUM,
    K.LINK,
    K.EXPORT,
    K.REMOTE,
}


def _is_place(expr: ast.Expr) -> bool:
    if isinstance(expr, (ast.Name, ast.FieldAccess, ast.Index)):
        return True
    return isinstance(expr, ast.Unary) and expr.op is UnaryOp.DEREF


class Parser:
    def __init__(self, tokens: list[Token]):
        self.tokens = tokens
        self.pos = 0
        # True while parsing a `match` scrutinee, where `Name {` must open the
        # arms rather than a struct literal (GRAMMAR.md §6.4).
        self.no_struct = False
        # Nesting levels open around the current token (GRAMMAR.md D16).
        self.depth = 0

    def _enter(self) -> None:
        """Open one nesting level, starting at the current token.

        The caller closes it with ``self.depth -= 1`` in a ``finally``.
        """
        if self.depth >= MAX_EXPRESSION_DEPTH:
            raise self._error(
                f"expression is nested too deeply: the limit is "
                f"{MAX_EXPRESSION_DEPTH} levels"
            )
        self.depth += 1

    # Token helpers.

    @property
    def tok(self) -> Token:
        return self.tokens[self.pos]

    def _peek(self, offset: int = 1) -> Token:
        return self.tokens[min(self.pos + offset, len(self.tokens) - 1)]

    def _at(self, *kinds: TokenKind) -> bool:
        return self.tok.kind in kinds

    def _advance(self) -> Token:
        token = self.tok
        if token.kind is not K.EOF:
            self.pos += 1
        return token

    def _eat(self, kind: TokenKind) -> Token | None:
        return self._advance() if self._at(kind) else None

    def _expect(self, kind: TokenKind, context: str = "") -> Token:
        if self._at(kind):
            return self._advance()
        where = f" {context}" if context else ""
        raise self._error(f"expected '{kind.value}'{where}, found {self.tok}")

    def _expect_gt(self) -> None:
        """Consume `>` closing type arguments (GRAMMAR.md §4.3).

        `>>` and `>=` are split: their first `>` is consumed and the rest is
        left as a token, so `Array<Array<T, 1>>` and `Array<T, 1>= x` parse.
        """
        t = self.tok
        rest = {K.GT_GT: (K.GT, ">"), K.GT_EQ: (K.EQ, "=")}.get(t.kind)
        if rest is None:
            self._expect(K.GT, "to close the type arguments")
            return
        kind, text = rest
        half = Span(t.span.start + 1, t.span.end, t.span.line, t.span.column + 1)
        self.tokens[self.pos] = Token(kind, text, None, half)

    def _ident(self, context: str) -> Token:
        if self._at(K.IDENT):
            return self._advance()
        raise self._error(f"expected an identifier {context}, found {self.tok}")

    def _error(self, message: str, span: Span | None = None) -> MistSyntaxError:
        return MistSyntaxError(message, span or self.tok.span)

    def _span(self, start: Span) -> Span:
        """From ``start`` to the end of the last consumed token."""
        return start.to(self.tokens[max(self.pos - 1, 0)].span)

    def _comma_list[T](
        self, close: TokenKind, parse_item: Callable[[], T]
    ) -> tuple[T, ...]:
        """Parse ``item { "," item } [ "," ]`` up to (not including) ``close``."""
        items: list[T] = []
        while not self._at(close):
            items.append(parse_item())
            if not self._eat(K.COMMA):
                break
        return tuple(items)

    # Program and declarations (§3, §4).

    def program(self) -> ast.Program:
        start = self.tok.span
        attributes: list[ast.Attribute] = []
        while self._at(K.HASH_LBRACKET):
            attributes.append(self._attribute())
        body: list[ast.Item | ast.Stmt] = []
        while not self._at(K.EOF):
            if self._eat(K.SEMICOLON):
                continue
            if self._at(K.HASH_LBRACKET):
                raise self._error(
                    "an attribute must come at the top of the file, before any "
                    "declaration or statement"
                )
            if self._at(*_ITEM_STARTS):
                body.append(self._item())
            else:
                stmt = self._statement(allow_tail=False)
                assert isinstance(stmt, ast.Stmt)
                body.append(stmt)
        return ast.Program(
            body=tuple(body), attributes=tuple(attributes), span=self._span(start)
        )

    def _attribute(self) -> ast.Attribute:
        """``#[name(arg = value, …)]`` (D17)."""
        start = self.tok.span
        self._expect(K.HASH_LBRACKET)
        name = self._ident("for the attribute's name").text
        self._expect(K.LPAREN, "after the attribute's name")
        args = self._comma_list(K.RPAREN, self._attribute_arg)
        self._expect(K.RPAREN, "to close the attribute's arguments")
        self._expect(K.RBRACKET, "to close the attribute")
        return ast.Attribute(name=name, args=args, span=self._span(start))

    def _attribute_arg(self) -> ast.AttributeArg:
        name = self._ident("for the argument's name")
        self._expect(K.EQ, "after the argument's name")
        if not self._at(K.NUMBER):
            raise self._error(f"expected a number for '{name.text}', found {self.tok}")
        value = self._advance().value
        assert isinstance(value, (int, float))
        return ast.AttributeArg(name=name.text, value=value, span=self._span(name.span))

    def _item(self) -> ast.Item:
        start = self.tok.span
        if self._eat(K.LINK):
            name = self._ident("for the link name").text
            self._expect(K.EQ, "after the link name")
            block = self._block_name()
            self._expect(K.SEMICOLON, "after the link")
            return ast.Link(name=name, block=block, span=self._span(start))
        if self._eat(K.EXPORT):
            name = self._ident("for the exported variable's name").text
            self._expect(K.COLON, "after the exported variable's name")
            type_ = self._type()
            self._expect(K.SEMICOLON, "after the exported variable")
            return ast.Export(name=name, type=type_, span=self._span(start))
        if self._eat(K.REMOTE):
            name = self._ident("for the remote processor's name").text
            self._expect(K.EQ, "after the remote processor's name")
            block = self._block_name()
            self._expect(K.LBRACE, "to list the remote processor's variables")
            fields = self._comma_list(K.RBRACE, self._struct_field)
            self._expect(K.RBRACE, "to close the remote processor's variables")
            return ast.Remote(
                name=name, block=block, fields=fields, span=self._span(start)
            )
        public = self._eat(K.PUBLIC) is not None
        if self._eat(K.INLINE):
            if not self._at(K.FUNC):
                raise self._error(
                    f"expected 'func' after 'inline', found {self.tok} "
                    "(modifiers are written 'public inline func')"
                )
            return self._function(start, public, inline=True)
        if self._at(K.FUNC):
            return self._function(start, public, inline=False)
        if self._at(K.STRUCT):
            return self._struct(start, public)
        if self._at(K.ENUM):
            return self._enum(start, public)
        raise self._error(
            f"expected 'func', 'struct' or 'enum' after 'public', found {self.tok}"
        )

    def _block_name(self) -> str:
        block = self._ident("for the linked block, such as 'message1'")
        if not block.text[-1].isdigit():
            raise self._error(
                f"'{block.text}' isn't a linked block name: those end in a "
                "number, such as 'message1'"
            )
        return block.text

    def _function(self, start: Span, public: bool, inline: bool) -> ast.Function:
        self._expect(K.FUNC)
        name = self._ident("for the function name").text
        self._expect(K.LPAREN, "after the function name")
        params = self._comma_list(K.RPAREN, self._param)
        self._expect(K.RPAREN, "to close the parameter list")
        return_type = self._type() if self._eat(K.ARROW) else None
        body = self._block()
        return ast.Function(
            name=name,
            params=params,
            return_type=return_type,
            body=body,
            public=public,
            inline=inline,
            span=self._span(start),
        )

    def _param(self) -> ast.Param:
        name = self._ident("for the parameter name")
        self._expect(K.COLON, "after the parameter name")
        type_ = self._type()
        return ast.Param(name=name.text, type=type_, span=self._span(name.span))

    def _struct(self, start: Span, public: bool) -> ast.Struct:
        self._expect(K.STRUCT)
        name = self._ident("for the struct name").text
        self._expect(K.LBRACE, "to open the struct body")
        fields = self._comma_list(K.RBRACE, self._struct_field)
        self._expect(K.RBRACE, "to close the struct body")
        return ast.Struct(
            name=name, fields=fields, public=public, span=self._span(start)
        )

    def _struct_field(self) -> ast.StructField:
        name = self._ident("for the field name")
        self._expect(K.COLON, "after the field name")
        type_ = self._type()
        return ast.StructField(name=name.text, type=type_, span=self._span(name.span))

    def _enum(self, start: Span, public: bool) -> ast.Enum:
        self._expect(K.ENUM)
        name = self._ident("for the enum name").text
        self._expect(K.LBRACE, "to open the enum body")
        variants = self._comma_list(
            K.RBRACE, lambda: self._ident("for the variant name").text
        )
        self._expect(K.RBRACE, "to close the enum body")
        return ast.Enum(
            name=name, variants=variants, public=public, span=self._span(start)
        )

    # Types (§4.3).

    def _type(self) -> ast.TypeExpr:
        # Each type, including each `&` and type argument, is a level (D16).
        self._enter()
        try:
            return self._type_body()
        finally:
            self.depth -= 1

    def _type_body(self) -> ast.TypeExpr:
        start = self.tok.span
        if self._eat(K.AMP):
            mutable = self._eat(K.MUT) is not None
            inner = self._type()
            return ast.RefType(inner=inner, mutable=mutable, span=self._span(start))
        if self._eat(K.LPAREN):
            self._expect(K.RPAREN, "for the unit type '()'")
            return ast.UnitType(span=self._span(start))
        name = self._ident("for a type").text
        args: tuple[ast.TypeExpr | int, ...] = ()
        if self._eat(K.LT):
            args = self._comma_list(K.GT, self._type_arg)
            self._expect_gt()
        return ast.NamedType(name=name, args=args, span=self._span(start))

    def _type_arg(self) -> ast.TypeExpr | int:
        if self._at(K.NUMBER):
            value = self._advance().value
            if not isinstance(value, int):
                raise self._error("type arguments must be whole numbers")
            return value
        return self._type()

    # Statements and blocks (§2, §5).

    def _block(self, unsafe: bool = False) -> ast.Block:
        # A block is a level: blocks nest through statements without `_expr`.
        self._enter()
        try:
            return self._block_body(unsafe)
        finally:
            self.depth -= 1

    def _block_body(self, unsafe: bool) -> ast.Block:
        start = self._expect(K.LBRACE, "to open a block").span
        saved, self.no_struct = self.no_struct, False
        statements: list[ast.Stmt] = []
        tail: ast.Expr | None = None
        while not self._at(K.RBRACE):
            if self._at(K.EOF):
                raise self._error("expected '}' to close the block, found end of file")
            if self._eat(K.SEMICOLON):
                continue
            result = self._statement(allow_tail=True)
            if isinstance(result, ast.Expr):
                tail = result
                break
            statements.append(result)
        self._expect(K.RBRACE, "to close the block")
        self.no_struct = saved
        return ast.Block(
            statements=tuple(statements),
            tail=tail,
            unsafe=unsafe,
            span=self._span(start),
        )

    def _statement(self, allow_tail: bool) -> ast.Stmt | ast.Expr:
        """Parse one statement.

        Returns an expression instead when it is a block's final expression:
        an expression with no ``;`` directly before ``}``.
        """
        start = self.tok.span

        if self._eat(K.LET):
            return self._finish(self._let(start), start)
        if self._eat(K.RETURN):
            value = None if self._at(K.SEMICOLON) else self._expr()
            return self._finish(ast.Return(value=value), start)
        if self._eat(K.BREAK):
            return self._finish(ast.Break(), start)
        if self._eat(K.CONTINUE):
            return self._finish(ast.Continue(), start)

        if self._at(*_BLOCK_LIKE_STARTS):
            # A statement that starts with a block-like expression ends at its
            # closing `}` and needs no `;` (GRAMMAR.md §2).
            expr = self._primary()
            if self._eat(K.SEMICOLON):
                return ast.ExprStmt(expr=expr, span=self._span(start))
            if allow_tail and self._at(K.RBRACE):
                return expr
            return ast.ExprStmt(expr=expr, terminated=False, span=self._span(start))

        expr = self._expr()
        if self.tok.kind in _ASSIGN_OPS:
            op = _ASSIGN_OPS[self._advance().kind]
            if not _is_place(expr):
                raise self._error(
                    "invalid assignment target: expected a variable, '*expr', "
                    "a field or an index",
                    expr.span,
                )
            value = self._expr()
            return self._finish(ast.Assign(target=expr, op=op, value=value), start)
        if allow_tail and self._at(K.RBRACE):
            return expr
        if allow_tail and not self._at(K.SEMICOLON):
            raise self._error(
                f"expected ';' after the statement, or '}}' to end the block, "
                f"found {self.tok}"
            )
        return self._finish(ast.ExprStmt(expr=expr), start)

    def _finish[S: ast.Stmt](self, stmt: S, start: Span) -> S:
        """Require the terminating `;` and attach the statement's span."""
        if not self._at(K.SEMICOLON):
            raise self._error(f"expected ';' after the statement, found {self.tok}")
        self._advance()
        return dataclasses.replace(stmt, span=self._span(start))

    def _let(self, start: Span) -> ast.Let:
        mutable = self._eat(K.MUT) is not None
        name = self._ident("after 'let'").text
        type_ = self._type() if self._eat(K.COLON) else None
        value = self._expr() if self._eat(K.EQ) else None
        if type_ is None and value is None:
            raise self._error(
                f"'let {name}' needs a type annotation or a value", self._span(start)
            )
        return ast.Let(name=name, mutable=mutable, type=type_, value=value)

    # Expressions (§6).

    def _expr(self) -> ast.Expr:
        """Parse an expression, one nesting level deeper (GRAMMAR.md D16).

        Every expression nested in another one passes through here, except
        the operands of prefix operators and `**`, which ``_operators`` and
        ``_unary`` count themselves. The precedence levels below are not
        separate levels.
        """
        self._enter()
        try:
            return self._operators()
        finally:
            self.depth -= 1

    def _binary(self, op: BinaryOp, left: ast.Expr, right: ast.Expr) -> ast.Binary:
        return ast.Binary(op=op, left=left, right=right, span=left.span.to(right.span))

    def _operators(self) -> ast.Expr:  # levels 1-11
        """Parse levels 1-11 of GRAMMAR.md §6.1 by operator precedence.

        Operators wait on ``pending`` until one of a lower level (or the end
        of the expression) arrives, so the levels cost no Python frames. A
        pending `not` has level 4 and no operator; it holds a nesting level
        for its operand until it is applied.
        """
        operands: list[ast.Expr] = []
        pending: list[tuple[int, BinaryOp | None, Span]] = []
        depth = self.depth
        try:
            while True:
                # `not` may start an operand only where level 4 is allowed:
                # first, or after `..`, `or`, `and` or another `not`.
                while self._at(K.NOT) and (not pending or pending[-1][0] <= _NOT_LEVEL):
                    start = self._advance().span
                    self._enter()
                    pending.append((_NOT_LEVEL, None, start))
                operands.append(self._unary())
                info = _BINARY.get(self.tok.kind)
                level = 0 if info is None else info[0]
                while pending and pending[-1][0] > level:
                    self._apply(operands, pending)
                if pending and pending[-1][0] == level:
                    chained = _NON_ASSOCIATIVE.get(level)
                    if chained is not None:
                        raise self._error(chained)
                    self._apply(operands, pending)  # left-associative
                if info is None:
                    return operands[0]
                pending.append((level, info[1], self._advance().span))
        finally:
            self.depth = depth

    def _apply(
        self,
        operands: list[ast.Expr],
        pending: list[tuple[int, BinaryOp | None, Span]],
    ) -> None:
        """Apply the last pending operator of ``_operators`` to its operands."""
        _, op, start = pending.pop()
        right = operands.pop()
        if op is None:
            self.depth -= 1  # the `not` operand's level closes
            span = start.to(right.span)
            operands.append(ast.Unary(op=UnaryOp.NOT, operand=right, span=span))
        else:
            operands.append(self._binary(op, operands.pop(), right))

    def _unary(self) -> ast.Expr:  # levels 12 (prefix) and 13 (`**`, right)
        start = self.tok.span
        kind = self.tok.kind
        if kind not in _PREFIX:
            base = self._postfix()
            if not self._eat(K.STAR_STAR):
                return base
            # The exponent is a `unary`, so `**` nests to the right; count it.
            self._enter()
            try:
                exponent = self._unary()
            finally:
                self.depth -= 1
            return self._binary(BinaryOp.POW, base, exponent)
        self._advance()
        op = UnaryOp.DEREF
        if kind is K.MINUS:
            op = UnaryOp.NEG
        elif kind is K.TILDE:
            op = UnaryOp.BIT_NOT
        elif kind is K.AMP:
            op = UnaryOp.BORROW_MUT if self._eat(K.MUT) else UnaryOp.BORROW
        # The operand nests one level deeper, two for `**p`: two dereferences.
        depth = self.depth
        try:
            self._enter()
            if kind is K.STAR_STAR:
                self._enter()
            operand = self._unary()
        finally:
            self.depth = depth
        if kind is K.STAR_STAR:
            half = Span(start.start + 1, start.end, start.line, start.column + 1)
            operand = ast.Unary(
                op=UnaryOp.DEREF, operand=operand, span=half.to(operand.span)
            )
        return ast.Unary(op=op, operand=operand, span=start.to(operand.span))

    def _postfix(self) -> ast.Expr:  # level 14, left
        expr = self._primary()
        while True:
            if self._eat(K.LPAREN):
                saved, self.no_struct = self.no_struct, False
                args = self._comma_list(K.RPAREN, self._expr)
                self._expect(K.RPAREN, "to close the argument list")
                self.no_struct = saved
                expr = ast.Call(callee=expr, args=args, span=self._span(expr.span))
            elif self._eat(K.DOT):
                name = self._ident("after '.'").text
                expr = ast.FieldAccess(
                    target=expr, name=name, span=self._span(expr.span)
                )
            elif self._eat(K.LBRACKET):
                saved, self.no_struct = self.no_struct, False
                index = self._expr()
                self._expect(K.RBRACKET, "to close the index")
                self.no_struct = saved
                expr = ast.Index(target=expr, index=index, span=self._span(expr.span))
            else:
                return expr

    def _primary(self) -> ast.Expr:
        start = self.tok.span
        kind = self.tok.kind

        if kind is K.NUMBER:
            value = self._advance().value
            assert isinstance(value, (int, float))
            return ast.NumberLit(value=value, span=start)
        if kind is K.STRING:
            value = self._advance().value
            assert isinstance(value, str)
            return ast.StringLit(value=value, span=start)
        if kind in (K.TRUE, K.FALSE):
            self._advance()
            return ast.BoolLit(value=kind is K.TRUE, span=start)
        if kind is K.NULL:
            self._advance()
            return ast.NullLit(span=start)
        if kind is K.AT_IDENT:
            value = self._advance().value
            assert isinstance(value, str)
            return ast.ConstantLit(name=value, span=start)
        if kind is K.IDENT:
            return self._path_or_struct()
        if self._eat(K.LPAREN):
            if self._eat(K.RPAREN):
                return ast.UnitLit(span=self._span(start))
            saved, self.no_struct = self.no_struct, False
            inner = self._expr()
            self._expect(K.RPAREN, "to close the parenthesis")
            self.no_struct = saved
            return inner
        if kind is K.LBRACKET:
            return self._array()
        if kind is K.REPEAT:
            return self._repeat()
        # Block-like expressions are dispatched here, not through a helper:
        # every frame between two nesting levels counts (GRAMMAR.md D16).
        if kind is K.LBRACE:
            return self._block()
        if kind is K.UNSAFE:
            self._advance()
            return self._block(unsafe=True)
        if kind is K.IF:
            return self._if()
        if kind is K.MATCH:
            return self._match()
        if kind is K.WHILE:
            return self._while()
        if kind is K.UBIND:
            return self._bind()
        if kind is K.FOR:
            return self._for()
        raise self._error(f"expected an expression, found {self.tok}")

    def _path_or_struct(self) -> ast.Expr:
        first = self._advance()
        name = first.text
        if self._eat(K.COLON_COLON):
            variant = self._ident("after '::'").text
            return ast.EnumVariant(
                enum=name, variant=variant, span=self._span(first.span)
            )
        if self._at(K.LBRACE) and not self.no_struct:
            self._advance()
            saved, self.no_struct = self.no_struct, False
            # The fields are parsed here rather than through `_comma_list`,
            # to keep a nested level within six frames (GRAMMAR.md D16).
            fields: list[ast.FieldInit] = []
            while not self._at(K.RBRACE):
                field = self._ident("for the field name")
                self._expect(K.COLON, "after the field name")
                value = self._expr()
                span = self._span(field.span)
                fields.append(ast.FieldInit(name=field.text, value=value, span=span))
                if not self._eat(K.COMMA):
                    break
            self._expect(K.RBRACE, "to close the struct literal")
            self.no_struct = saved
            return ast.StructLit(
                name=name, fields=tuple(fields), span=self._span(first.span)
            )
        return ast.Name(name=name, span=first.span)

    def _array(self) -> ast.ArrayLit | ast.ArrayRepeat:
        start = self._expect(K.LBRACKET).span
        saved, self.no_struct = self.no_struct, False
        if self._at(K.RBRACKET):
            raise self._error("an array literal needs at least one element")
        first = self._expr()
        if self._eat(K.SEMICOLON):
            count = self._expect(K.NUMBER, "for the array length")
            if not isinstance(count.value, int) or count.value < 1:
                raise self._error(
                    "the array length must be a whole number of at least 1",
                    count.span,
                )
            self._expect(K.RBRACKET, "to close the array literal")
            self.no_struct = saved
            return ast.ArrayRepeat(
                value=first, count=count.value, span=self._span(start)
            )
        elements = [first]
        while self._eat(K.COMMA) and not self._at(K.RBRACKET):
            elements.append(self._expr())
        self._expect(K.RBRACKET, "to close the array literal")
        self.no_struct = saved
        return ast.ArrayLit(elements=tuple(elements), span=self._span(start))

    def _bind(self) -> ast.Bind:
        start = self._expect(K.UBIND).span
        target = self._expr()
        self._expect(K.AS, "after the unit to bind, as in 'ubind @poly as u { … }'")
        name = self._ident("for the bound unit's name").text
        release = False
        if self.tok.kind is K.IDENT and self.tok.text == "release":
            self._advance()
            release = True
        body = self._block()
        otherwise = self._block() if self._eat(K.ELSE) else None
        return ast.Bind(
            target=target,
            name=name,
            body=body,
            otherwise=otherwise,
            release=release,
            span=self._span(start),
        )

    def _if(self) -> ast.If:
        start = self._expect(K.IF).span
        condition = self._expr()
        self._expect(K.THEN, "after the 'if' condition")
        then = self._block()
        otherwise: ast.Block | ast.If | None = None
        if self._eat(K.ELSE):
            if self._at(K.IF):
                # `else if` recurses here, not through `_expr`: count it (D16).
                self._enter()
                try:
                    otherwise = self._if()
                finally:
                    self.depth -= 1
            else:
                otherwise = self._block()
        return ast.If(
            condition=condition, then=then, otherwise=otherwise, span=self._span(start)
        )

    def _while(self) -> ast.While:
        start = self._expect(K.WHILE).span
        condition = self._expr()
        self._expect(K.DO, "after the 'while' condition")
        body = self._block()
        return ast.While(condition=condition, body=body, span=self._span(start))

    def _repeat(self) -> ast.Repeat:
        start = self._expect(K.REPEAT).span
        body = self._block()
        self._expect(K.UNTIL, "after the 'repeat' body")
        condition = self._expr()
        return ast.Repeat(body=body, condition=condition, span=self._span(start))

    def _for(self) -> ast.For:
        start = self._expect(K.FOR).span
        var = self._ident("for the loop variable").text
        self._expect(K.IN, "after the loop variable")
        iterable = self._expr()
        self._expect(K.DO, "after the 'for' header")
        body = self._block()
        return ast.For(var=var, iterable=iterable, body=body, span=self._span(start))

    def _match(self) -> ast.Match:
        start = self._expect(K.MATCH).span
        saved, self.no_struct = self.no_struct, True
        scrutinee = self._expr()
        self.no_struct = saved
        self._expect(K.LBRACE, "to open the match arms")
        arms: list[ast.MatchArm] = []
        while not self._at(K.RBRACE):
            arm_start = self.tok.span
            pattern = self._pattern()
            self._expect(K.FAT_ARROW, "after the pattern")
            body = self._block() if self._at(K.LBRACE) else self._expr()
            arms.append(
                ast.MatchArm(pattern=pattern, body=body, span=self._span(arm_start))
            )
            if self._eat(K.COMMA):
                continue
            # The comma may be left out after a block body, or after the last arm.
            if not (isinstance(body, ast.Block) or self._at(K.RBRACE)):
                raise self._error(f"expected ',' between match arms, found {self.tok}")
        self._expect(K.RBRACE, "to close the match arms")
        return ast.Match(scrutinee=scrutinee, arms=tuple(arms), span=self._span(start))

    def _pattern(self) -> ast.Pattern:
        start = self.tok.span
        if self._eat(K.UNDERSCORE):
            return ast.WildcardPattern(span=start)
        if self._at(K.MINUS):
            self._advance()
            if not self._at(K.NUMBER):
                raise self._error("expected a number after '-' in a pattern")
            number = self._primary()
            assert isinstance(number, ast.NumberLit)
            lit = ast.NumberLit(value=-number.value, span=self._span(start))
            return ast.LiteralPattern(value=lit, span=lit.span)
        if self._at(K.NUMBER, K.STRING, K.TRUE, K.FALSE, K.AT_IDENT):
            lit = self._primary()
            assert isinstance(
                lit, (ast.NumberLit, ast.StringLit, ast.BoolLit, ast.ConstantLit)
            )
            return ast.LiteralPattern(value=lit, span=lit.span)
        if self._at(K.IDENT):
            name = self._advance().text
            if not self._eat(K.COLON_COLON):
                raise self._error(
                    f"'{name}' is not a pattern: use an enum variant such as "
                    f"'{name}::Variant', a literal or '_'",
                    start,
                )
            variant = self._ident("after '::'").text
            return ast.VariantPattern(
                enum=name, variant=variant, span=self._span(start)
            )
        raise self._error(f"expected a pattern, found {self.tok}")


def _run[T](parser: Parser, parse_fn: Callable[[], T]) -> T:
    # `MAX_EXPRESSION_DEPTH` stops nesting long before Python's recursion
    # limit; this is a safety net in case some path escapes the count.
    try:
        return parse_fn()
    except RecursionError:
        raise parser._error("expression is nested too deeply") from None


def parse(source: str) -> ast.Program:
    """Parse a Mist program. Raises :class:`MistSyntaxError` on error."""
    parser = Parser(tokenize(source))
    return _run(parser, parser.program)


def parse_expr(source: str) -> ast.Expr:
    """Parse a single expression (for tests and tooling)."""
    parser = Parser(tokenize(source))
    expr = _run(parser, parser._expr)
    if not parser._at(K.EOF):
        raise parser._error(f"unexpected {parser.tok} after the expression")
    return expr
