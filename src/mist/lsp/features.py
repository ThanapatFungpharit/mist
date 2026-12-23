"""What the language server knows about one document (LSP.md), in offsets:
diagnostics, symbols, hover, definitions, references, renaming, completion
and signatures. Everything comes from the compiler's own lexer, parser and
checker, so the editor and ``mist`` agree."""

import dataclasses
import logging
from bisect import bisect_left
from collections.abc import Iterable, Iterator
from dataclasses import dataclass

from mist.lsp import descriptions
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
    PROPERTY,
    Operation,
)
from mist.semantics.types import (
    BUILTIN_TYPES,
    ArrayType,
    ErrorType,
    NeverType,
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
    doc: str = ""
    """What it is for, in Markdown."""
    snippet: str = ""
    """What to write instead of the label, for a client that takes snippets."""


@dataclass(frozen=True)
class Signature:
    label: str
    parameters: tuple[str, ...]
    active: int
    doc: str = ""


@dataclass(frozen=True)
class Hint:
    """What the source leaves out, shown at an offset in it (L8)."""

    offset: int
    label: str
    kind: str
    """``type`` or ``parameter``."""


@dataclass(frozen=True)
class SemanticToken:
    start: int
    end: int
    kind: str
    """One of ``TOKEN_KINDS``."""
    modifiers: tuple[str, ...] = ()
    """Some of ``TOKEN_MODIFIERS``."""


TOKEN_KINDS = (
    "variable",
    "parameter",
    "property",
    "function",
    "method",
    "struct",
    "enum",
    "enumMember",
    "type",
)
TOKEN_MODIFIERS = ("declaration", "readonly", "defaultLibrary")

_TOKEN_KINDS = {
    "func": "function",
    "method": "method",
    "struct": "struct",
    "field": "property",
    "remote": "property",
    "enum": "enum",
    "variant": "enumMember",
}
"""The kind of token for each kind of ``Key`` but ``value``."""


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
        params = ("what: Item | Liquid | Property",)
    receiver = f"{op.receiver}." if op.receiver is not None else ""
    # `sensor`'s type depends on its argument (MINDUSTRY.md W3).
    returns = "" if op.method == "sensor" else _arrow(op.returns)
    return f"{receiver}{op.method}({', '.join(params)}){returns}", params


def _arrow(t: Type) -> str:
    return "" if str(t) == "()" else f" -> {t}"


def _operation_doc(op: Operation) -> str:
    receiver = f"{op.receiver}." if op.receiver is not None else ""
    return descriptions.FUNCTIONS.get(f"{receiver}{op.method}", "")


def spread(code: str) -> str:
    """``code`` with each parameter, field or variant on a line of its own,
    when there is more than one."""
    opens = min((i for i in (code.find("("), code.find("{")) if i >= 0), default=-1)
    if opens < 0:
        return code
    items: list[str] = []
    depth = 0
    start = closes = opens + 1
    for i in range(opens + 1, len(code)):
        c = code[i]
        if c in "([{<":
            depth += 1
        elif c in ")]}>" and depth:
            depth -= 1
        elif c == "," and not depth:
            items.append(code[start:i].strip())
            start = i + 1
        elif c in ")}":
            items.append(code[start:i].strip())
            closes = i
            break
    if len(items) < 2:
        return code
    lines = ",\n".join(f"    {item}" for item in items)
    return f"{code[: opens + 1]}\n{lines}\n{code[closes:]}"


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
        self._docs: dict[Key, str] = {}
        self._bindings: dict[Key, Binding] = {}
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
        self,
        span: Span | None,
        key: Key,
        declaration: bool = False,
        detail: str = "",
        doc: str = "",
    ) -> None:
        if span is None:
            return
        self.occurrences.append(Occurrence(span.start, span.end, key, declaration))
        if detail:
            self._details[key] = detail
        if doc:
            self._docs[key] = doc

    def _comment(self, span: Span) -> str:
        """The ``//`` comment that describes the declaration at ``span``: the
        lines right above it, or else the end of its line (L7)."""
        source = self.source
        line = source.rfind("\n", 0, span.start) + 1
        if not source[line : span.start].strip():
            above: list[str] = []
            while line > 0:
                previous = source.rfind("\n", 0, line - 1) + 1
                text = source[previous : line - 1].strip()
                if not text.startswith("//"):
                    break
                above.append(text)
                line = previous
            if above:
                return _plain(reversed(above))
        if "\n" in source[span.start : span.end]:
            return ""
        end = source.find("\n", span.end)
        rest = source[span.end : end if end >= 0 else len(source)].lstrip(" \t;,")
        return _plain([rest]) if rest.startswith("//") else ""

    def _variants(self, node: ast.Enum) -> Iterator[Token]:
        names = self._names(node.span.start, node.span.end)
        next(names, None)  # the enum's own name
        return names

    # The index of every name (L4).

    def _index(self, program: ast.Program, analysis: Analysis) -> None:
        values: dict[int, Key] = {}

        def value_key(binding: Binding) -> Key:
            key = values.setdefault(
                id(binding.node), ("value", binding.name, str(len(values)))
            )
            self._bindings.setdefault(key, binding)
            return key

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
            # Above a loop or a `ubind`, a comment is about the block.
            block = isinstance(node, (ast.For, ast.Bind))
            doc = "" if block else self._comment(node.span)
            self._add(span, value_key(binding), True, value_detail(binding), doc)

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
                                self._comment(f.span),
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
                            self._comment(node.span),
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
                        self._comment(node.span),
                    )
                    for f in node.fields:
                        self._add(
                            self._name(f.span, f.name),
                            ("field", node.name, f.name),
                            True,
                            f"(field) {node.name}.{f.name}: {info.fields.get(f.name)}",
                            self._comment(f.span),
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
                        self._comment(node.span),
                    )
                    for token in self._variants(node):
                        self._add(
                            token.span,
                            ("variant", node.name, token.text),
                            True,
                            f"{node.name}::{token.text}",
                            self._comment(token.span),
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
                    if variant in BUILTIN_ENUMS.get(name, ()):
                        self._add(
                            self._last_name(node.span, variant),
                            ("variant", name, variant),
                            detail=f"{name}::{variant}",
                            doc=descriptions.MEMBERS.get(f"{name}.{variant}", ""),
                        )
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
                            doc=_operation_doc(op),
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
                    if not isinstance(t, StructType):
                        continue
                    if t.name not in BUILTIN_STRUCTS:
                        self._add(span, ("field", t.name, name))
                    elif f := BUILTIN_STRUCTS[t.name].get(name):
                        self._add(
                            span,
                            ("field", t.name, name),
                            detail=f"(field) {t.name}.{name}: {f}",
                            doc=descriptions.MEMBERS.get(f"{t.name}.{name}", ""),
                        )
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

    def hover(self, offset: int) -> tuple[int, int, str, str] | None:
        """The span at ``offset``, the Mist that describes it, and what it is
        for, in Markdown (L7)."""
        here = self._at(offset)
        if here is not None and here.key in self._details:
            code = self._details[here.key]
            if here.key[0] in ("func", "method", "struct", "enum"):
                code = spread(code)
            return here.start, here.end, code, self._docs.get(here.key, "")
        if self.analysis is None or self.program is None:
            return None
        token = next(
            (t for t in self.tokens if t.span.start <= offset < t.span.end), None
        )
        if token is None:
            return None
        start, end = token.span.start, token.span.end
        if token.kind is K.IDENT:
            found = _builtin(token.text)
            return None if found is None else (start, end, spread(found[0]), found[1])
        if token.kind not in (K.AT_IDENT, K.NUMBER, K.STRING, K.TRUE, K.FALSE, K.NULL):
            return None
        for node in walk(self.program):
            if isinstance(node, ast.Expr) and node.span == token.span:
                t = self.analysis.types.get(id(node))
                if t is None or isinstance(t, ErrorType):
                    return None
                code = f"{token.text}: {t}"
                doc = ""
                if token.kind is K.AT_IDENT:
                    name = token.text[1:]
                    if t == PROPERTY:
                        code = f"{token.text}: {PROPERTIES.get(name, _SENSED_TYPE)}"
                        doc = descriptions.PROPERTIES.get(name, "")
                    else:
                        doc = descriptions.VARIABLES.get(name, "")
                return start, end, code, doc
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

    # Inlay hints (L8).

    def hints(self, start: int, end: int) -> list[Hint]:
        """The types and parameter names left out between two offsets."""
        if self.program is None or self.analysis is None:
            return []
        found: list[Hint] = []
        for node in walk(self.program):
            if node.span.end < start or node.span.start > end:
                continue
            if isinstance(node, ast.Call):
                found.extend(self._argument_hints(node))
            elif isinstance(node, ast.For) or (
                isinstance(node, ast.Let)
                and node.type is None
                # These name their type.
                and not isinstance(node.value, (ast.StructLit, ast.EnumVariant))
            ):
                binding = self.analysis.bindings.get(id(node))
                if binding is None or not _is_known(binding.type):
                    continue
                if span := self._name(node.span, binding.name):
                    found.append(Hint(span.end, f": {binding.type}", "type"))
        return sorted(
            (h for h in found if start <= h.offset <= end), key=lambda h: h.offset
        )

    def _argument_hints(self, call: ast.Call) -> list[Hint]:
        assert self.analysis is not None
        if op := self.analysis.operations.get(id(call)):
            names = [name for name, _ in op.params]
        else:
            sig = self.analysis.names.get(id(call.callee))
            # The built-in functions are mathematics: `min(a: 1, b: 2)` says
            # nothing.
            if not isinstance(sig, FunctionSig) or sig.node is None:
                return []
            names = [name for name, _ in sig.params]
        if len(names) != len(call.args):
            return []
        return [
            Hint(offset, f"{name}:", "parameter")
            for offset, name, arg in zip(
                self._argument_starts(call), names, call.args, strict=False
            )
            if _written_name(arg) != name
            # The function's name is enough to tell what a lone argument is,
            # unless it is a bare value.
            and (
                len(names) > 1
                or isinstance(arg, (ast.NumberLit, ast.BoolLit, ast.NullLit))
            )
        ]

    def _argument_starts(self, call: ast.Call) -> list[int]:
        """Where each argument begins, with the parentheses around it, which
        its span may leave out."""
        at = bisect_left(self.tokens, call.callee.span.end, key=lambda t: t.span.start)
        while self.tokens[at].kind is not K.LPAREN:
            at += 1
        starts = [self.tokens[at + 1].span.start]
        depth = 0
        for i in range(at + 1, len(self.tokens)):
            kind = self.tokens[i].kind
            if kind in (K.LPAREN, K.LBRACKET, K.LBRACE):
                depth += 1
            elif kind in (K.RPAREN, K.RBRACKET, K.RBRACE):
                if not depth:
                    break
                depth -= 1
            elif kind is K.COMMA and not depth:
                starts.append(self.tokens[i + 1].span.start)
        return starts

    # Semantic tokens (L9).

    def semantic_tokens(self) -> list[SemanticToken]:
        """What each name is, in the order of the source."""
        if self.program is None or self.analysis is None:
            return []
        found: dict[int, SemanticToken] = {}
        for o in self.occurrences:
            modifiers: list[str] = ["declaration"] if o.declaration else []
            if binding := self._bindings.get(o.key):
                kind = "parameter" if binding.kind == "param" else "variable"
                if _is_readonly(binding):
                    modifiers.append("readonly")
            else:
                kind = _TOKEN_KINDS[o.key[0]]
                if o.key[0] == "method" or (
                    o.key[0] in ("field", "variant")
                    and (o.key[1] in BUILTIN_STRUCTS or o.key[1] in BUILTIN_ENUMS)
                ):
                    modifiers.append("defaultLibrary")
            found[o.start] = SemanticToken(o.start, o.end, kind, tuple(modifiers))

        def add(span: Span | None, kind: str, *modifiers: str) -> None:
            if span is not None:
                found.setdefault(
                    span.start,
                    SemanticToken(
                        span.start, span.end, kind, (*modifiers, "defaultLibrary")
                    ),
                )

        # The built-in names, which the index leaves out.
        for node in walk(self.program):
            match node:
                case ast.Call(callee=ast.Name() as callee):
                    sig = self.analysis.names.get(id(callee))
                    if id(node) in self.analysis.operations or (
                        isinstance(sig, FunctionSig) and sig.node is None
                    ):
                        add(callee.span, "function")
                case ast.NamedType(name=name):
                    if name in BUILTIN_STRUCTS:
                        add(self._name(node.span, name), "struct")
                    elif name in BUILTIN_ENUMS:
                        add(self._name(node.span, name), "enum")
                    elif name in BUILTIN_TYPES or name == "Array":
                        add(self._name(node.span, name), "type")
                case ast.StructLit(name=name, fields=inits) if name in BUILTIN_STRUCTS:
                    add(self._name(node.span, name), "struct")
                    for init in inits:
                        add(self._name(init.span, init.name), "property")
                case ast.EnumVariant(enum=name) | ast.VariantPattern(enum=name) if (
                    name in BUILTIN_ENUMS
                ):
                    add(self._name(node.span, name), "enum")
                case ast.ConstantLit():
                    # In `sensor(@health)` it names a property, not a value.
                    if self.analysis.types.get(id(node)) == PROPERTY:
                        add(node.span, "property", "readonly")
                    else:
                        add(node.span, "variable", "readonly")
        return [found[start] for start in sorted(found)]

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
                    for t in self._variants(node)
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
            return _constants(
                previous is not None
                and previous.kind is K.LPAREN
                and len(tokens) > 2
                and tokens[-3].text == "sensor"
            )
        if previous is not None and previous.kind is K.COLON_COLON:
            enum = tokens[-3].text if len(tokens) > 2 else ""
            patched = self._patched(start)
            analysis = patched.analysis if patched else None
            info = analysis.enums.get(enum) if analysis else None
            variants = info.variants if info else BUILTIN_ENUMS.get(enum, ())
            docs = {
                v: descriptions.MEMBERS.get(f"{enum}.{v}", "")
                for v in BUILTIN_ENUMS.get(enum, ())
            }
            if patched and info and enum not in BUILTIN_ENUMS:
                docs = {
                    t.text: patched._comment(t.span)
                    for t in patched._variants(info.node)
                }
            return [
                Completion(v, "variant", f"{enum}::{v}", docs.get(v, ""))
                for v in variants
            ]
        patched = self._patched(start)
        if previous is not None and previous.kind is K.DOT:
            return patched._members(start) if patched else []
        found = (patched or self)._in_scope(start)
        end = start
        while end < len(self.source) and _is_word(self.source[end]):
            end += 1
        rest = self.source[end:].split("\n", 1)[0]
        if rest.strip(" \t\r)]};"):
            return found
        # Nothing follows on the line: a keyword may bring its construct.
        return [
            dataclasses.replace(c, snippet=descriptions.SNIPPETS.get(c.label, ""))
            if c.kind == "keyword"
            else c
            for c in found
        ]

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
                    docs = {
                        n: descriptions.MEMBERS.get(f"{t.name}.{n}", "")
                        for n in info.fields
                    }
                    if t.name not in BUILTIN_STRUCTS:
                        docs = self._field_docs(info.node)
                    return [
                        Completion(n, "field", str(f), docs.get(n, ""))
                        for n, f in info.fields.items()
                    ]
                target = node.target
                if isinstance(target, ast.Name):
                    remote = self.analysis.remotes.get(target.name)
                    if remote is not None:
                        docs = {}
                        for item in self.program.body:
                            if (
                                isinstance(item, ast.Remote)
                                and item.name == target.name
                            ):
                                docs = self._field_docs(item)
                        return [
                            Completion(n, "field", str(f), docs.get(n, ""))
                            for n, f in remote.items()
                        ]
                return [
                    Completion(
                        name, "method", _operation_signature(op)[0], _operation_doc(op)
                    )
                    for (receiver, name), op in METHODS.items()
                    if receiver == t
                ]
        return []

    def _field_docs(self, node: ast.Struct | ast.Remote) -> dict[str, str]:
        return {f.name: self._comment(f.span) for f in node.fields}

    def _in_scope(self, offset: int) -> list[Completion]:
        """Every name that can be written at ``offset``, the likeliest kinds
        first and the keywords last."""
        found: dict[str, Completion] = {}

        def add(name: str, kind: str, detail: str = "", doc: str = "") -> None:
            if name != PLACEHOLDER:
                found[name] = Completion(name, kind, detail, doc)

        for word in KEYWORDS:
            add(word, "keyword")
        for name, t in BUILTIN_TYPES.items():
            add(name, "type", str(t), descriptions.TYPES.get(name, ""))
        add("Array", "type", "Array<T, N>", descriptions.TYPES["Array"])
        for name in (*BUILTIN_FUNCTIONS, *FUNCTIONS):
            if builtin := _builtin(name):
                add(name, "function", *builtin)
        analysis = self.analysis
        for name in (*BUILTIN_STRUCTS, *BUILTIN_ENUMS):
            if builtin := _builtin(name):
                add(name, "struct" if name in BUILTIN_STRUCTS else "enum", *builtin)
        if analysis is None or self.program is None:
            return _ranked(found)
        for name, info in analysis.structs.items():
            if name not in BUILTIN_STRUCTS:
                add(name, "struct", doc=self._comment(info.node.span))
        for name, enum in analysis.enums.items():
            if name not in BUILTIN_ENUMS:
                add(name, "enum", doc=self._comment(enum.node.span))
        for name, sig in analysis.functions.items():
            if sig.node is not None:
                doc = self._comment(sig.node.span)
                add(name, "function", _function_signature(sig)[0], doc)

        def bind(node: ast.Node) -> None:
            assert analysis is not None
            if binding := analysis.bindings.get(id(node)):
                block = isinstance(node, (ast.For, ast.Bind))
                doc = "" if block else self._comment(node.span)
                add(binding.name, "variable", str(binding.type), doc)

        for item in self.program.body:
            if isinstance(item, (ast.Link, ast.Export, ast.Remote)):
                add(item.name, "variable", doc=self._comment(item.span))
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
        return _ranked(found)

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
                            return Signature(label, params, active, _operation_doc(op))
            return None
        analysis = (patched or self).analysis
        sig = BUILTIN_FUNCTIONS.get(name.text)
        if analysis is not None:
            sig = analysis.functions.get(name.text) or sig
        if sig is None and (op := FUNCTIONS.get(name.text)):
            return Signature(*_operation_signature(op), active, _operation_doc(op))
        document = patched or self
        if sig is None:
            # Cut at the call, the source may have lost the function.
            own = self.analysis.functions if self.analysis else {}
            sig = own.get(name.text)
            document = self
        if sig is None:
            return None
        if sig.node is not None:
            doc = document._comment(sig.node.span)
        else:
            doc = descriptions.FUNCTIONS.get(name.text, "")
        return Signature(*_function_signature(sig), active, doc)


def _is_known(t: Type) -> bool:
    """Whether ``t`` is worth showing: no part of it is an error, and it has
    values."""
    if isinstance(t, ArrayType):
        return _is_known(t.element)
    if isinstance(t, RefType):
        return _is_known(t.inner)
    return not isinstance(t, (ErrorType, NeverType)) and str(t) != "()"


def _is_readonly(binding: Binding) -> bool:
    if isinstance(binding.type, RefType) and binding.type.mutable:
        return False  # what it refers to can be assigned
    return not binding.mutable and binding.kind != "export"


def _written_name(arg: ast.Expr) -> str:
    """The name an argument ends with: ``x`` in ``x``, ``&mut x``, ``p.x`` and
    ``b.sensor(@x)``."""
    while isinstance(arg, ast.Unary) and arg.op in (
        ast.UnaryOp.BORROW,
        ast.UnaryOp.BORROW_MUT,
        ast.UnaryOp.DEREF,
    ):
        arg = arg.operand
    match arg:
        case ast.Call(
            callee=ast.FieldAccess(name="sensor"), args=(ast.ConstantLit(name=name),)
        ):
            return name
    return arg.name if isinstance(arg, (ast.Name, ast.FieldAccess)) else ""


_SENSED_TYPE = "Block or UnitType"
"""The type of ``sensor(@type)``: a building's or a unit's (MINDUSTRY.md W3)."""

_RANKS = {"variable": 0, "function": 1, "struct": 2, "enum": 2, "type": 3}


def _ranked(found: dict[str, Completion]) -> list[Completion]:
    return sorted(found.values(), key=lambda c: _RANKS.get(c.kind, 4))


def _builtin(name: str) -> tuple[str, str] | None:
    """The Mist that describes a built-in function, type or enum, and what it
    is for."""
    doc = descriptions.FUNCTIONS.get(name, "") or descriptions.TYPES.get(name, "")
    if sig := BUILTIN_FUNCTIONS.get(name):
        return _function_signature(sig)[0], doc
    if op := FUNCTIONS.get(name):
        return _operation_signature(op)[0], doc
    if variants := BUILTIN_ENUMS.get(name):
        return f"enum {name} {{ {', '.join(variants)} }}", doc
    if fields := BUILTIN_STRUCTS.get(name):
        inner = ", ".join(f"{n}: {t}" for n, t in fields.items())
        return f"struct {name} {{ {inner} }}", doc
    if name == "Array":
        return "Array<T, N>", doc
    return (name, doc) if name in BUILTIN_TYPES else None


def _constants(sensed: bool) -> list[Completion]:
    """Everything written with ``@``: in ``sensor(…)`` the properties first,
    elsewhere the built-in variables."""
    variables = [
        Completion(f"@{n}", "constant", str(CONSTANTS[n]), doc)
        for n, doc in descriptions.VARIABLES.items()
    ]
    content = [
        Completion(f"@{n}", "constant", str(t))
        for n, t in CONSTANTS.items()
        if n not in descriptions.VARIABLES
    ]
    properties = [
        Completion(
            f"@{n}", "constant", f"property: {t}", descriptions.PROPERTIES.get(n, "")
        )
        for n, t in (*PROPERTIES.items(), ("type", _SENSED_TYPE))
        if n not in CONSTANTS
    ]
    if sensed:
        return [*properties, *content, *variables]
    return [*variables, *content, *properties]


def _plain(lines: Iterable[str]) -> str:
    """The text of ``//`` comments. A line of dashes, which Markdown would
    make a heading of, ends a paragraph as an empty one does."""
    texts = [line.lstrip("/").strip() for line in lines]
    return "\n".join(t if any(map(str.isalnum, t)) else "" for t in texts).strip()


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
