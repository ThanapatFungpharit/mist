"""What the language server knows about one document (LSP.md), in offsets:
diagnostics, symbols, hover, definitions, references, renaming, completion
and signatures. Everything comes from the compiler's own lexer, parser and
checker, so the editor and ``mist`` agree."""

import dataclasses
import logging
from bisect import bisect_left
from collections.abc import Iterator
from dataclasses import dataclass

from mist.semantics.checker import (
    BUILTIN_FUNCTIONS,
    CONSTANTS,
    Analysis,
    Binding,
    FunctionSig,
    check,
)
from mist.semantics.mindustry import (
    BUILTIN_ENUMS,
    BUILTIN_STRUCTS,
    FUNCTIONS,
    METHODS,
    PROPERTIES,
    Operation,
)
from mist.semantics.types import (
    BUILTIN_TYPES,
    ErrorType,
    RefType,
    StructType,
    Type,
)
from mist.syntax import ast, parse
from mist.syntax.lexer import tokenize
from mist.syntax.tokens import (
    KEYWORDS,
    NO_SPAN,
    MistSyntaxError,
    Span,
    Token,
    TokenKind,
)

K = TokenKind

type Key = tuple[str, str, str]
"""What a name stands for: a kind, then what tells it from the others."""

_log = logging.getLogger(__name__)

PLACEHOLDER = "mist__completion"
"""Stands for the word being written, so that the source parses (L5)."""


@dataclass(frozen=True)
class Problem:
    start: int
    end: int
    message: str


@dataclass(frozen=True)
class Occurrence:
    start: int
    end: int
    key: Key
    declaration: bool


@dataclass(frozen=True)
class Outline:
    name: str
    kind: str
    """``function``, ``struct``, ``enum``, ``field``, ``variant``, ``link``,
    ``export``, ``remote`` or ``variable``."""
    detail: str
    start: int
    end: int
    name_start: int
    name_end: int
    children: tuple[Outline, ...] = ()


@dataclass(frozen=True)
class Completion:
    label: str
    kind: str
    """``keyword``, ``function``, ``method``, ``variable``, ``field``,
    ``struct``, ``enum``, ``variant``, ``constant`` or ``type``."""
    detail: str = ""


@dataclass(frozen=True)
class Signature:
    label: str
    parameters: tuple[str, ...]
    active: int


class RenameError(Exception):
    """Why a name can't be renamed."""


def _children(node: ast.Node) -> Iterator[ast.Node]:
    for f in dataclasses.fields(node):
        if f.name == "span":
            continue
        value = getattr(node, f.name)
        if isinstance(value, ast.Node):
            yield value
        elif isinstance(value, tuple):
            for item in value:
                if isinstance(item, ast.Node):
                    yield item


def walk(root: ast.Node) -> Iterator[ast.Node]:
    """Every node, parents first, without recursion: a chain of operators
    nests without limit."""
    stack = [root]
    while stack:
        node = stack.pop()
        yield node
        stack.extend(reversed(list(_children(node))))


def _operation_signature(op: Operation) -> tuple[str, tuple[str, ...]]:
    params = tuple(f"{name}: {t}" for name, t in op.params)
    if op.method == "sensor":
        # The table's parameter type stands for any of these (MINDUSTRY.md W3).
        params = ("what: an item, a liquid or a property",)
    receiver = f"{op.receiver}." if op.receiver is not None else ""
    # `sensor`'s type depends on its argument (MINDUSTRY.md W3).
    returns = "" if op.method == "sensor" else _arrow(op.returns)
    return f"{receiver}{op.method}({', '.join(params)}){returns}", params


def _arrow(t: Type) -> str:
    return "" if str(t) == "()" else f" -> {t}"


def _function_signature(sig: FunctionSig) -> tuple[str, tuple[str, ...]]:
    if sig.node is None:
        params = tuple(
            "value" if isinstance(t, ErrorType) else f"{name}: {t}"
            for name, t in sig.params
        )
        prefix = ""
    else:
        params = tuple(f"{name}: {t}" for name, t in sig.params)
        prefix = ("public " if sig.node.public else "") + (
            "inline " if sig.node.inline else ""
        )
    label = f"{prefix}func {sig.name}({', '.join(params)}){_arrow(sig.returns)}"
    return label, params


class Document:
    """One version of a source, parsed and checked."""

    def __init__(self, source: str):
        self.source = source
        self.problems: list[Problem] = []
        self.tokens: list[Token] = []
        self.program: ast.Program | None = None
        self.analysis: Analysis | None = None
        self.occurrences: list[Occurrence] = []
        self._details: dict[Key, str] = {}
        try:
            self.tokens = tokenize(source)
            self.program = parse(source)
            self.analysis = check(self.program)
        except MistSyntaxError as e:
            self.problems.append(self._problem(e.message, e.span))
            return
        except Exception:  # noqa: BLE001 - a server survives any source
            _log.exception("the checker failed")
            self.problems.append(Problem(0, 1, "internal error in the checker"))
            return
        self.problems.extend(
            self._problem(d.message, d.span) for d in self.analysis.errors
        )
        try:
            self._index(self.program, self.analysis)
        except Exception:  # noqa: BLE001 - a server survives any source
            _log.exception("indexing failed")
            self.occurrences = []

    def _problem(self, message: str, span: Span) -> Problem:
        if span == NO_SPAN:
            return Problem(0, 1, message)
        return Problem(span.start, max(span.end, span.start + 1), message)

    # Names in the source.

    def _names(self, start: int, end: int) -> Iterator[Token]:
        """The identifiers between two offsets."""
        at = bisect_left(self.tokens, start, key=lambda t: t.span.start)
        while at < len(self.tokens) and self.tokens[at].span.start < end:
            if self.tokens[at].kind is K.IDENT:
                yield self.tokens[at]
            at += 1

    def _name(self, span: Span, name: str, after: int = 0) -> Span | None:
        """Where ``name`` is first written in ``span``, at or past ``after``."""
        for token in self._names(max(span.start, after), span.end):
            if token.text == name:
                return token.span
        return None

    def _last_name(self, span: Span, name: str) -> Span | None:
        found = [t.span for t in self._names(span.start, span.end) if t.text == name]
        return found[-1] if found else None

    def _add(
        self, span: Span | None, key: Key, declaration: bool = False, detail: str = ""
    ) -> None:
        if span is None:
            return
        self.occurrences.append(Occurrence(span.start, span.end, key, declaration))
        if detail:
            self._details[key] = detail

    # The index of every name (L4).

    def _index(self, program: ast.Program, analysis: Analysis) -> None:
        values: dict[int, Key] = {}

        def value_key(binding: Binding) -> Key:
            return values.setdefault(
                id(binding.node), ("value", binding.name, str(len(values)))
            )

        def value_detail(binding: Binding) -> str:
            node = binding.node
            if isinstance(node, ast.Link):
                return f"link {node.name} = {node.block};"
            if isinstance(node, ast.Remote):
                return f"remote {node.name} = {node.block}"
            if isinstance(node, ast.Export):
                return f"export {binding.name}: {binding.type};"
            if binding.kind == "let":
                mut = "mut " if binding.mutable else ""
                return f"let {mut}{binding.name}: {binding.type}"
            what = {"param": "parameter", "for": "loop variable"}.get(
                binding.kind, "bound unit"
            )
            return f"({what}) {binding.name}: {binding.type}"

        def declare(node: ast.Node, binding: Binding, after: int = 0) -> None:
            span = self._name(node.span, binding.name, after)
            self._add(span, value_key(binding), True, value_detail(binding))

        def receiver(expr: ast.Expr) -> Type | None:
            t = analysis.types.get(id(expr))
            return t.inner if isinstance(t, RefType) else t

        methods: set[int] = set()
        for node in walk(program):
            match node:
                case ast.Let() | ast.Param() | ast.For():
                    if binding := analysis.bindings.get(id(node)):
                        declare(node, binding)
                case ast.Bind(target=target):
                    if binding := analysis.bindings.get(id(node)):
                        declare(node, binding, target.span.end)
                case ast.Link() | ast.Export() | ast.Remote():
                    link = Binding(
                        node.name,
                        analysis.exports.get(node.name, BUILTIN_TYPES["Building"]),
                        "export" if isinstance(node, ast.Export) else "link",
                        False,
                        False,
                        node,
                    )
                    declare(node, link)
                    if isinstance(node, ast.Remote):
                        for f in node.fields:
                            t = analysis.remotes.get(node.name, {}).get(f.name)
                            self._add(
                                self._name(f.span, f.name),
                                ("remote", node.name, f.name),
                                True,
                                f"(remote variable) {node.name}.{f.name}: {t}",
                            )
                case ast.Name():
                    found = analysis.names.get(id(node))
                    if isinstance(found, Binding):
                        self._add(node.span, value_key(found))
                    elif isinstance(found, FunctionSig) and found.node is not None:
                        self._add(node.span, ("func", found.name, ""))
                case ast.Function():
                    sig = analysis.functions.get(node.name)
                    if sig is not None and sig.node is node:
                        self._add(
                            self._name(node.span, node.name),
                            ("func", node.name, ""),
                            True,
                            _function_signature(sig)[0],
                        )
                case ast.Struct():
                    info = analysis.structs.get(node.name)
                    if info is None or info.node is not node:
                        continue
                    fields = ", ".join(f"{n}: {t}" for n, t in info.fields.items())
                    self._add(
                        self._name(node.span, node.name),
                        ("struct", node.name, ""),
                        True,
                        f"struct {node.name} {{ {fields} }}",
                    )
                    for f in node.fields:
                        self._add(
                            self._name(f.span, f.name),
                            ("field", node.name, f.name),
                            True,
                            f"(field) {node.name}.{f.name}: {info.fields.get(f.name)}",
                        )
                case ast.Enum():
                    enum = analysis.enums.get(node.name)
                    if enum is None or enum.node is not node:
                        continue
                    self._add(
                        self._name(node.span, node.name),
                        ("enum", node.name, ""),
                        True,
                        f"enum {node.name} {{ {', '.join(enum.variants)} }}",
                    )
                    names = self._names(node.span.start, node.span.end)
                    next(names, None)  # the enum's own name
                    for token in names:
                        self._add(
                            token.span,
                            ("variant", node.name, token.text),
                            True,
                            f"{node.name}::{token.text}",
                        )
                case ast.NamedType(name=name):
                    if name in analysis.structs and name not in BUILTIN_STRUCTS:
                        self._add(self._name(node.span, name), ("struct", name, ""))
                    elif name in analysis.enums and name not in BUILTIN_ENUMS:
                        self._add(self._name(node.span, name), ("enum", name, ""))
                case ast.StructLit(name=name, fields=inits):
                    if name in BUILTIN_STRUCTS:
                        continue
                    self._add(self._name(node.span, name), ("struct", name, ""))
                    for init in inits:
                        self._add(
                            self._name(init.span, init.name),
                            ("field", name, init.name),
                        )
                case (
                    ast.EnumVariant(enum=name, variant=variant)
                    | ast.VariantPattern(enum=name, variant=variant)
                ):
                    if name not in analysis.enums or name in BUILTIN_ENUMS:
                        continue
                    self._add(self._name(node.span, name), ("enum", name, ""))
                    self._add(
                        self._last_name(node.span, variant), ("variant", name, variant)
                    )
                case ast.Call(callee=ast.FieldAccess() as callee):
                    methods.add(id(callee))
                    t = receiver(callee.target)
                    if t is not None and (op := METHODS.get((t, callee.name))):
                        self._add(
                            self._last_name(callee.span, callee.name),
                            ("method", str(t), callee.name),
                            detail=_operation_signature(op)[0],
                        )
                case ast.FieldAccess(target=target, name=name):
                    if id(node) in methods:
                        continue
                    span = self._last_name(node.span, name)
                    if isinstance(target, ast.Name):
                        found = analysis.names.get(id(target))
                        if isinstance(found, Binding) and isinstance(
                            found.node, ast.Remote
                        ):
                            self._add(span, ("remote", found.name, name))
                            continue
                    t = receiver(target)
                    if isinstance(t, StructType) and t.name not in BUILTIN_STRUCTS:
                        self._add(span, ("field", t.name, name))
        self.occurrences.sort(key=lambda o: (o.start, o.end))

    # Queries.

    def _at(self, offset: int) -> Occurrence | None:
        """The name at ``offset``, or ending there."""
        best = None
        for o in self.occurrences:
            if o.start <= offset < o.end:
                return o
            if o.end == offset:
                best = o
        return best

    def definition(self, offset: int) -> tuple[int, int] | None:
        here = self._at(offset)
        if here is None:
            return None
        for o in self.occurrences:
            if o.key == here.key and o.declaration:
                return o.start, o.end
        return None

    def references(
        self, offset: int, *, declarations: bool = True
    ) -> list[tuple[int, int]]:
        here = self._at(offset)
        if here is None:
            return []
        return [
            (o.start, o.end)
            for o in self.occurrences
            if o.key == here.key and (declarations or not o.declaration)
        ]

    def hover(self, offset: int) -> tuple[int, int, str] | None:
        """The span at ``offset`` and the Mist that describes it."""
        here = self._at(offset)
        if here is not None and here.key in self._details:
            return here.start, here.end, self._details[here.key]
        if self.analysis is None or self.program is None:
            return None
        token = next(
            (t for t in self.tokens if t.span.start <= offset < t.span.end), None
        )
        if token is None:
            return None
        start, end = token.span.start, token.span.end
        if token.kind is K.IDENT:
            builtin = BUILTIN_FUNCTIONS.get(token.text)
            if builtin is not None:
                return start, end, _function_signature(builtin)[0]
            if op := FUNCTIONS.get(token.text):
                return start, end, _operation_signature(op)[0]
            if variants := BUILTIN_ENUMS.get(token.text):
                return start, end, f"enum {token.text} {{ {', '.join(variants)} }}"
            return None
        if token.kind not in (K.AT_IDENT, K.NUMBER, K.STRING, K.TRUE, K.FALSE, K.NULL):
            return None
        for node in walk(self.program):
            if isinstance(node, ast.Expr) and node.span == token.span:
                t = self.analysis.types.get(id(node))
                if t is None or isinstance(t, ErrorType):
                    return None
                return start, end, f"{token.text}: {t}"
        return None

    def rename(self, offset: int, new: str) -> list[tuple[int, int]]:
        """The spans to replace with ``new`` (L6). Refused when the program
        would then mean something else."""
        here = self.renameable(offset)
        try:
            tokens = tokenize(new)
        except MistSyntaxError:
            tokens = []
        if [t.kind for t in tokens] != [K.IDENT, K.EOF] or tokens[0].text != new:
            raise RenameError(f"'{new}' isn't a name")
        spans = self.references(offset)
        parts: list[str] = []
        last = 0
        for start, end in spans:
            parts.extend((self.source[last:start], new))
            last = end
        parts.append(self.source[last:])
        after = Document("".join(parts))
        if len(after.problems) != len(self.problems) or _groups(after) != _groups(self):
            raise RenameError(
                f"renaming '{here.key[1]}' to '{new}' would change what the "
                "program means, or clash with another name"
            )
        return spans

    def renameable(self, offset: int) -> Occurrence:
        """The name at ``offset``, if it can be renamed."""
        here = self._at(offset)
        if here is None or not any(
            o.declaration and o.key == here.key for o in self.occurrences
        ):
            raise RenameError("only names declared in this file can be renamed")
        detail = self._details.get(here.key, "")
        if here.key[0] == "remote" or detail.startswith("export "):
            raise RenameError(
                "another processor reads this variable by its name (MINDUSTRY.md W6)"
            )
        return here

    # The outline.

    def outline(self) -> list[Outline]:
        if self.program is None:
            return []
        result: list[Outline] = []
        for node in self.program.body:
            if found := self._outline(node):
                result.append(found)
        return result

    def _outline(self, node: ast.Item | ast.Stmt) -> Outline | None:
        children: list[Outline] = []
        match node:
            case ast.Function():
                kind = "function"
            case ast.Struct(fields=fields):
                kind = "struct"
                children = [self._member(f, f.name, "field") for f in fields]
            case ast.Remote(fields=fields):
                kind = "remote"
                children = [self._member(f, f.name, "field") for f in fields]
            case ast.Enum(name=name):
                kind = "enum"
                names = self._names(node.span.start, node.span.end)
                next(names, None)
                children = [
                    Outline(
                        t.text,
                        "variant",
                        name,
                        t.span.start,
                        t.span.end,
                        t.span.start,
                        t.span.end,
                    )
                    for t in names
                ]
            case ast.Link():
                kind = "link"
            case ast.Export():
                kind = "export"
            case ast.Let():
                kind = "variable"
            case _:
                return None
        name = node.name
        span = self._name(node.span, name) or node.span
        found = self._at(span.start)
        detail = self._details.get(found.key, "") if found else ""
        return Outline(
            name,
            kind,
            detail,
            node.span.start,
            node.span.end,
            span.start,
            span.end,
            tuple(children),
        )

    def _member(self, node: ast.Node, name: str, kind: str) -> Outline:
        span = self._name(node.span, name) or node.span
        return Outline(
            name, kind, "", node.span.start, node.span.end, span.start, span.end
        )

    # Completion (L5).

    def completions(self, offset: int) -> list[Completion]:
        start = word_start(self.source, offset)
        word = self.source[start:offset]
        try:
            tokens = tokenize(self.source[:start])
        except MistSyntaxError:
            return []  # in a string or a comment left open
        if _in_comment(self.source, start):
            return []
        previous = tokens[-2] if len(tokens) > 1 else None
        if word.startswith("@"):
            return [
                *(
                    Completion(f"@{n}", "constant", str(t))
                    for n, t in CONSTANTS.items()
                ),
                *(
                    Completion(f"@{n}", "constant", f"property: {t}")
                    for n, t in PROPERTIES.items()
                    if n not in CONSTANTS
                ),
            ]
        if previous is not None and previous.kind is K.COLON_COLON:
            enum = tokens[-3].text if len(tokens) > 2 else ""
            patched = self._patched(start)
            analysis = patched.analysis if patched else None
            info = analysis.enums.get(enum) if analysis else None
            variants = info.variants if info else BUILTIN_ENUMS.get(enum, ())
            return [Completion(v, "variant", f"{enum}::{v}") for v in variants]
        patched = self._patched(start)
        if previous is not None and previous.kind is K.DOT:
            return patched._members(start) if patched else []
        return (patched or self)._in_scope(start)

    def _patched(self, start: int) -> Document | None:
        """The document with the word at ``start`` replaced by a placeholder
        and as much added as makes it parse; what follows is dropped if need
        be."""
        end = start
        while end < len(self.source) and _is_word(self.source[end]):
            end += 1
        head = self.source[:start] + PLACEHOLDER
        rest = self.source[end:]
        closers = _closers(head)
        suffixes = ("", ";", " then {}", " do {}", " {}")
        tries = [head + rest, head + ";" + rest]
        tries += [head + s + closers for s in suffixes]
        # Past the innermost open bracket, a statement may need its `;`.
        tries += [
            head + closers[:i] + ";" + closers[i:] for i in range(1, len(closers) + 1)
        ]
        for text in tries:
            document = Document(text)
            if document.analysis is not None:
                return document
        return None

    def _members(self, start: int) -> list[Completion]:
        assert self.program is not None and self.analysis is not None
        for node in walk(self.program):
            if isinstance(node, ast.FieldAccess) and node.name == PLACEHOLDER:
                t = self.analysis.types.get(id(node.target))
                if isinstance(t, RefType):
                    t = t.inner
                if isinstance(t, StructType):
                    info = self.analysis.structs.get(t.name)
                    if info is None:
                        return []
                    return [
                        Completion(n, "field", str(f)) for n, f in info.fields.items()
                    ]
                target = node.target
                if isinstance(target, ast.Name):
                    remote = self.analysis.remotes.get(target.name)
                    if remote is not None:
                        return [
                            Completion(n, "field", str(f)) for n, f in remote.items()
                        ]
                return [
                    Completion(name, "method", _operation_signature(op)[0])
                    for (receiver, name), op in METHODS.items()
                    if receiver == t
                ]
        return []

    def _in_scope(self, offset: int) -> list[Completion]:
        """Every name that can be written at ``offset``, then the keywords."""
        found: dict[str, Completion] = {}

        def add(name: str, kind: str, detail: str = "") -> None:
            if name != PLACEHOLDER:
                found[name] = Completion(name, kind, detail)

        for word in KEYWORDS:
            add(word, "keyword")
        for name, t in BUILTIN_TYPES.items():
            add(name, "type", str(t))
        add("Array", "type", "Array<T, N>")
        for name, sig in BUILTIN_FUNCTIONS.items():
            add(name, "function", _function_signature(sig)[0])
        for name, op in FUNCTIONS.items():
            add(name, "function", _operation_signature(op)[0])
        analysis = self.analysis
        for name in analysis.structs if analysis else BUILTIN_STRUCTS:
            add(name, "struct")
        for name in analysis.enums if analysis else BUILTIN_ENUMS:
            add(name, "enum")
        if analysis is None or self.program is None:
            return list(found.values())
        for name, sig in analysis.functions.items():
            add(name, "function", _function_signature(sig)[0])

        def bind(node: ast.Node) -> None:
            assert analysis is not None
            if binding := analysis.bindings.get(id(node)):
                add(binding.name, "variable", str(binding.type))

        for item in self.program.body:
            if isinstance(item, (ast.Link, ast.Export, ast.Remote)):
                add(item.name, "variable")
        # Down the nodes around the cursor, outermost first, so that the
        # nearest of two bindings of a name is kept.
        node: ast.Node | None = self.program
        while node is not None:
            match node:
                case ast.Function(params=params):
                    for p in params:
                        bind(p)
                case ast.For(body=body) | ast.Bind(body=body):
                    if _covers(body, offset):
                        bind(node)
                case ast.Block(statements=statements):
                    for s in statements:
                        if isinstance(s, ast.Let) and s.span.end <= offset:
                            bind(s)
            inner = next((c for c in _children(node) if _covers(c, offset)), None)
            node = inner
        # Top-level bindings aren't visible in functions (SEMANTICS.md S2).
        if not any(
            isinstance(i, ast.Function) and _covers(i, offset)
            for i in self.program.body
        ):
            for item in self.program.body:
                if isinstance(item, ast.Let) and item.span.end <= offset:
                    bind(item)
        return list(found.values())

    # Signatures.

    def signature(self, offset: int) -> Signature | None:
        """The function whose arguments ``offset`` is among."""
        try:
            tokens = tokenize(self.source[:offset])
        except MistSyntaxError:
            return None
        depth = 0
        commas = 0
        for i in range(len(tokens) - 2, -1, -1):
            kind = tokens[i].kind
            if kind in (K.RPAREN, K.RBRACKET, K.RBRACE):
                depth += 1
            elif kind in (K.LPAREN, K.LBRACKET, K.HASH_LBRACKET, K.LBRACE):
                if depth:
                    depth -= 1
                    continue
                if kind is K.LBRACE:
                    return None
                if kind is not K.LPAREN:
                    commas = 0  # the commas of an array literal
                    continue
                name = tokens[i - 1] if i > 0 else None
                if name is None or name.kind is not K.IDENT:
                    commas = 0  # parentheses around an expression
                    continue
                before = tokens[i - 2].kind if i > 1 else None
                if before is K.FUNC:
                    return None
                return self._signature_of(name, before is K.DOT, commas)
            elif kind is K.COMMA and depth == 0:
                commas += 1
        return None

    def _signature_of(self, name: Token, method: bool, active: int) -> Signature | None:
        patched = self._patched(name.span.start)
        if method:
            if patched is None:
                return None
            for c in patched._members(name.span.start):
                if c.label == name.text and c.kind == "method":
                    for (receiver, n), op in METHODS.items():
                        if n == name.text and c.detail.startswith(f"{receiver}."):
                            label, params = _operation_signature(op)
                            return Signature(label, params, active)
            return None
        analysis = (patched or self).analysis
        sig = BUILTIN_FUNCTIONS.get(name.text)
        if analysis is not None:
            sig = analysis.functions.get(name.text) or sig
        if sig is None and (op := FUNCTIONS.get(name.text)):
            return Signature(*_operation_signature(op), active)
        if sig is None:
            # Cut at the call, the source may have lost the function.
            own = self.analysis.functions if self.analysis else {}
            sig = own.get(name.text)
        if sig is None:
            return None
        return Signature(*_function_signature(sig), active)


def _groups(document: Document) -> list[int]:
    """Which names stand for the same thing, however they are spelled."""
    seen: dict[Key, int] = {}
    return [seen.setdefault(o.key, len(seen)) for o in document.occurrences]


def _covers(node: ast.Node, offset: int) -> bool:
    return node.span.start <= offset < node.span.end


def _is_word(c: str) -> bool:
    return c == "_" or (c.isascii() and c.isalnum())


def word_start(source: str, offset: int) -> int:
    """Where the word, or ``@constant``, ending at ``offset`` begins."""
    start = offset
    while start > 0 and (_is_word(source[start - 1]) or source[start - 1] == "-"):
        start -= 1
    if start > 0 and source[start - 1] == "@":
        return start - 1
    # A `-` outside a constant is an operator.
    return source.rfind("-", start, offset) + 1 or start


def _in_comment(source: str, offset: int) -> bool:
    """Whether ``offset`` is in a ``//`` comment."""
    line = source[source.rfind("\n", 0, offset) + 1 : offset]
    try:
        kept = tokenize(line)
    except MistSyntaxError:
        return False
    end = kept[-2].span.end if len(kept) > 1 else 0
    return "//" in line[end:]


def _closers(source: str) -> str:
    """The brackets that close those left open in ``source``."""
    try:
        tokens = tokenize(source)
    except MistSyntaxError:
        return ""
    pairs = {K.LPAREN: ")", K.LBRACKET: "]", K.HASH_LBRACKET: "]", K.LBRACE: "}"}
    stack: list[str] = []
    for t in tokens:
        if t.kind in pairs:
            stack.append(pairs[t.kind])
        elif t.kind in (K.RPAREN, K.RBRACKET, K.RBRACE) and stack:
            stack.pop()
    return "".join(reversed(stack))
