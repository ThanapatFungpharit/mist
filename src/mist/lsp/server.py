"""The protocol (LSP.md), over pygls: standard input and output, the whole
text on each change. It turns ``features``' offsets into positions, and holds
one ``Document`` for each open file.

Left as Python by ``setup.py``: pygls is the ``lsps`` extra, which the build
doesn't have."""

from importlib.metadata import PackageNotFoundError, version

from lsprotocol import types as lsp
from pygls.exceptions import JsonRpcInvalidParams
from pygls.lsp.server import LanguageServer

from mist.lsp import features
from mist.lsp.features import Document
from mist.lsp.positions import Lines

_COMPLETIONS = {
    "keyword": lsp.CompletionItemKind.Keyword,
    "function": lsp.CompletionItemKind.Function,
    "method": lsp.CompletionItemKind.Method,
    "variable": lsp.CompletionItemKind.Variable,
    "field": lsp.CompletionItemKind.Field,
    "struct": lsp.CompletionItemKind.Struct,
    "enum": lsp.CompletionItemKind.Enum,
    "variant": lsp.CompletionItemKind.EnumMember,
    "constant": lsp.CompletionItemKind.Constant,
    "type": lsp.CompletionItemKind.Class,
}

_SYMBOLS = {
    "function": lsp.SymbolKind.Function,
    "struct": lsp.SymbolKind.Struct,
    "enum": lsp.SymbolKind.Enum,
    "field": lsp.SymbolKind.Field,
    "variant": lsp.SymbolKind.EnumMember,
    "link": lsp.SymbolKind.Object,
    "export": lsp.SymbolKind.Variable,
    "remote": lsp.SymbolKind.Object,
    "variable": lsp.SymbolKind.Variable,
}

_HINTS = {
    "type": lsp.InlayHintKind.Type,
    "parameter": lsp.InlayHintKind.Parameter,
}


def _version() -> str:
    try:
        return version("mist")
    except PackageNotFoundError:
        return "0"


class MistServer(LanguageServer):
    def __init__(self) -> None:
        super().__init__(
            "mist", _version(), text_document_sync_kind=lsp.TextDocumentSyncKind.Full
        )
        self.documents: dict[str, Document] = {}

    @property
    def encoding(self) -> str:
        agreed = self.workspace.position_encoding
        # `str` of the protocol's enum gives its name, not its value.
        if isinstance(agreed, lsp.PositionEncodingKind):
            return agreed.value
        return agreed or "utf-16"

    @property
    def takes_snippets(self) -> bool:
        text = self.client_capabilities.text_document
        completion = text.completion if text else None
        item = completion.completion_item if completion else None
        return bool(item and item.snippet_support)

    def document(self, uri: str) -> Document:
        """The open file at ``uri``, checked again only when it has changed."""
        source = self.workspace.get_text_document(uri).source
        found = self.documents.get(uri)
        if found is None or found.source != source:
            found = self.documents[uri] = Document(source)
        return found

    def offset(self, document: Document, position: lsp.Position) -> int:
        lines = Lines(document.source)
        return lines.offset(position.line, position.character, self.encoding)

    def range(self, lines: Lines, start: int, end: int) -> lsp.Range:
        return lsp.Range(
            lsp.Position(*lines.position(start, self.encoding)),
            lsp.Position(*lines.position(end, self.encoding)),
        )

    def publish(self, uri: str) -> None:
        document = self.document(uri)
        lines = Lines(document.source)
        diagnostics = [
            lsp.Diagnostic(
                self.range(lines, p.start, p.end),
                p.message,
                severity=lsp.DiagnosticSeverity.Error,
                source="mist",
            )
            for p in document.problems
        ]
        self.text_document_publish_diagnostics(
            lsp.PublishDiagnosticsParams(uri, diagnostics)
        )


def _symbol(
    server: MistServer, lines: Lines, o: features.Outline
) -> lsp.DocumentSymbol:
    return lsp.DocumentSymbol(
        name=o.name,
        kind=_SYMBOLS[o.kind],
        detail=o.detail,
        range=server.range(lines, o.start, o.end),
        selection_range=server.range(lines, o.name_start, o.name_end),
        children=[_symbol(server, lines, c) for c in o.children],
    )


def _markdown(text: str) -> lsp.MarkupContent:
    return lsp.MarkupContent(lsp.MarkupKind.Markdown, text)


def _item(
    c: features.Completion, order: int, replace: lsp.Range, snippets: bool
) -> lsp.CompletionItem:
    snippet = c.snippet if snippets else ""
    return lsp.CompletionItem(
        c.label,
        kind=_COMPLETIONS[c.kind],
        detail=c.detail or None,
        documentation=_markdown(c.doc) if c.doc else None,
        # Without it, clients order equal matches by name.
        sort_text=f"{order:04}",
        insert_text_format=lsp.InsertTextFormat.Snippet if snippet else None,
        text_edit=lsp.TextEdit(replace, snippet or c.label),
    )


def create_server() -> MistServer:
    server = MistServer()

    @server.feature(lsp.TEXT_DOCUMENT_DID_OPEN)
    def did_open(params: lsp.DidOpenTextDocumentParams) -> None:
        server.publish(params.text_document.uri)

    @server.feature(lsp.TEXT_DOCUMENT_DID_CHANGE)
    def did_change(params: lsp.DidChangeTextDocumentParams) -> None:
        server.publish(params.text_document.uri)

    @server.feature(lsp.TEXT_DOCUMENT_DID_CLOSE)
    def did_close(params: lsp.DidCloseTextDocumentParams) -> None:
        uri = params.text_document.uri
        server.documents.pop(uri, None)
        server.text_document_publish_diagnostics(lsp.PublishDiagnosticsParams(uri, []))

    @server.feature(lsp.TEXT_DOCUMENT_HOVER)
    def hover(params: lsp.HoverParams) -> lsp.Hover | None:
        document = server.document(params.text_document.uri)
        found = document.hover(server.offset(document, params.position))
        if found is None:
            return None
        start, end, code, doc = found
        text = f"```mist\n{code}\n```" + (f"\n\n{doc}" if doc else "")
        return lsp.Hover(
            _markdown(text),
            server.range(Lines(document.source), start, end),
        )

    @server.feature(lsp.TEXT_DOCUMENT_DEFINITION)
    def definition(params: lsp.DefinitionParams) -> lsp.Location | None:
        uri = params.text_document.uri
        document = server.document(uri)
        found = document.definition(server.offset(document, params.position))
        if found is None:
            return None
        return lsp.Location(uri, server.range(Lines(document.source), *found))

    @server.feature(lsp.TEXT_DOCUMENT_REFERENCES)
    def references(params: lsp.ReferenceParams) -> list[lsp.Location]:
        uri = params.text_document.uri
        document = server.document(uri)
        lines = Lines(document.source)
        found = document.references(
            server.offset(document, params.position),
            declarations=params.context.include_declaration,
        )
        return [lsp.Location(uri, server.range(lines, s, e)) for s, e in found]

    @server.feature(lsp.TEXT_DOCUMENT_DOCUMENT_HIGHLIGHT)
    def highlight(
        params: lsp.DocumentHighlightParams,
    ) -> list[lsp.DocumentHighlight]:
        document = server.document(params.text_document.uri)
        lines = Lines(document.source)
        found = document.references(server.offset(document, params.position))
        return [lsp.DocumentHighlight(server.range(lines, s, e)) for s, e in found]

    @server.feature(lsp.TEXT_DOCUMENT_PREPARE_RENAME)
    def prepare_rename(params: lsp.PrepareRenameParams) -> lsp.Range | None:
        document = server.document(params.text_document.uri)
        try:
            here = document.renameable(server.offset(document, params.position))
        except features.RenameError:
            return None
        return server.range(Lines(document.source), here.start, here.end)

    @server.feature(lsp.TEXT_DOCUMENT_RENAME)
    def rename(params: lsp.RenameParams) -> lsp.WorkspaceEdit:
        uri = params.text_document.uri
        document = server.document(uri)
        try:
            found = document.rename(
                server.offset(document, params.position), params.new_name
            )
        except features.RenameError as e:
            raise JsonRpcInvalidParams(str(e)) from None
        lines = Lines(document.source)
        edits = [
            lsp.TextEdit(server.range(lines, s, e), params.new_name) for s, e in found
        ]
        return lsp.WorkspaceEdit(changes={uri: edits})

    @server.feature(lsp.TEXT_DOCUMENT_DOCUMENT_SYMBOL)
    def symbols(params: lsp.DocumentSymbolParams) -> list[lsp.DocumentSymbol]:
        document = server.document(params.text_document.uri)
        lines = Lines(document.source)
        return [_symbol(server, lines, o) for o in document.outline()]

    @server.feature(
        lsp.TEXT_DOCUMENT_COMPLETION,
        lsp.CompletionOptions(trigger_characters=[".", ":", "@"]),
    )
    def completion(params: lsp.CompletionParams) -> list[lsp.CompletionItem]:
        document = server.document(params.text_document.uri)
        offset = server.offset(document, params.position)
        # One `:` is a type annotation, not `::`.
        before = document.source[:offset]
        if before.endswith(":") and not before.endswith("::"):
            return []
        start = features.word_start(document.source, offset)
        replace = server.range(Lines(document.source), start, offset)
        snippets = server.takes_snippets
        return [
            _item(c, k, replace, snippets)
            for k, c in enumerate(document.completions(offset))
        ]

    @server.feature(
        lsp.TEXT_DOCUMENT_SIGNATURE_HELP,
        lsp.SignatureHelpOptions(trigger_characters=["(", ","]),
    )
    def signature_help(params: lsp.SignatureHelpParams) -> lsp.SignatureHelp | None:
        document = server.document(params.text_document.uri)
        found = document.signature(server.offset(document, params.position))
        if found is None:
            return None
        signature = lsp.SignatureInformation(
            found.label,
            documentation=_markdown(found.doc) if found.doc else None,
            parameters=[lsp.ParameterInformation(p) for p in found.parameters],
        )
        return lsp.SignatureHelp([signature], 0, found.active)

    @server.feature(lsp.TEXT_DOCUMENT_INLAY_HINT)
    def inlay_hints(params: lsp.InlayHintParams) -> list[lsp.InlayHint]:
        document = server.document(params.text_document.uri)
        lines = Lines(document.source)
        found = document.hints(
            server.offset(document, params.range.start),
            server.offset(document, params.range.end),
        )
        return [
            lsp.InlayHint(
                lsp.Position(*lines.position(h.offset, server.encoding)),
                h.label,
                kind=_HINTS[h.kind],
                padding_right=h.kind == "parameter",
            )
            for h in found
        ]

    @server.feature(
        lsp.TEXT_DOCUMENT_SEMANTIC_TOKENS_FULL,
        lsp.SemanticTokensLegend(
            list(features.TOKEN_KINDS), list(features.TOKEN_MODIFIERS)
        ),
    )
    def semantic_tokens(params: lsp.SemanticTokensParams) -> lsp.SemanticTokens:
        document = server.document(params.text_document.uri)
        lines = Lines(document.source)
        data: list[int] = []
        last_line = last_character = 0
        for t in document.semantic_tokens():
            line, character = lines.position(t.start, server.encoding)
            _, end = lines.position(t.end, server.encoding)
            # Each position is given from the token before.
            data += (
                line - last_line,
                character - last_character if line == last_line else character,
                end - character,
                features.TOKEN_KINDS.index(t.kind),
                sum(1 << features.TOKEN_MODIFIERS.index(m) for m in t.modifiers),
            )
            last_line, last_character = line, character
        return lsp.SemanticTokens(data)

    return server


def main() -> int:
    """Serve on standard input and output until the client says to exit."""
    create_server().start_io()
    return 0
