"""The language server (docs/LSP.md): what ``mist.lsp.features`` answers,
and one session with the server over its standard input and output."""

import json
import re
import subprocess
import sys
from itertools import pairwise
from pathlib import Path
from typing import IO, Any

import pytest

import mist
from mist.lsp import descriptions
from mist.lsp.features import Completion, Document, Problem, RenameError, Signature
from mist.lsp.positions import Lines
from mist.semantics.checker import BUILTIN_FUNCTIONS, CONSTANTS
from mist.semantics.mindustry import (
    BUILTIN_ENUMS,
    BUILTIN_STRUCTS,
    FUNCTIONS,
    METHODS,
    PROPERTIES,
)
from mist.semantics.types import BUILTIN_TYPES, CONTENT_TYPES
from mist.syntax import ast, parse
from mist.syntax.tokens import KEYWORDS, TokenKind

EXAMPLES = Path(__file__).parent.parent / "examples"

SHAPES = """\
struct P { x: number, y: number }
enum S { Idle, Run }
func twice(p: &P) -> number { p.x * 2 }
let p = P { x: 1, y: 2 };
let s = S::Idle;
print(twice(&p));
"""


def at(source: str, text: str, n: int = 0) -> int:
    """The offset of the ``n``-th occurrence of ``text``."""
    i = -1
    for _ in range(n + 1):
        i = source.index(text, i + 1)
    return i


def cursor(source: str) -> tuple[str, int]:
    """The source without its ``|``, and where that was."""
    return source.replace("|", "", 1), source.index("|")


def labels(source: str) -> list[str]:
    text, offset = cursor(source)
    return [c.label for c in Document(text).completions(offset)]


def test_errors_are_the_checkers() -> None:
    assert Document("let x: number = true;\nprint(y);\n").problems == [
        Problem(16, 20, "expected a number, found a bool"),
        Problem(28, 29, "unknown name 'y'"),
    ]
    assert Document(SHAPES).problems == []


def test_a_syntax_error_is_the_only_one() -> None:
    assert Document("let x = ;\nprint(y);").problems == [
        Problem(8, 9, "expected an expression, found ';'")
    ]


@pytest.mark.parametrize(
    ("encoding", "character"), [("utf-32", 9), ("utf-16", 10), ("utf-8", 12)]
)
def test_positions_count_the_clients_units(encoding: str, character: int) -> None:
    source = 'print("a");\r\nprint("😀"); z\n'
    lines = Lines(source)
    offset = source.index("z") - 1
    assert lines.position(offset + 1, encoding) == (1, character + 3)
    assert lines.offset(1, character + 3, encoding) == offset + 1
    # Past the end of a line stays on it, before its "\r\n".
    assert lines.offset(0, 99, encoding) == source.index("\r")
    assert lines.offset(9, 0, encoding) == len(source)


@pytest.mark.parametrize(
    ("text", "n", "hover"),
    [
        ("P", 0, "struct P {\n    x: number,\n    y: number\n}"),
        ("x * 2", 0, "(field) P.x: number"),
        ("twice(&p)", 0, "func twice(p: &P) -> number"),
        ("p));", 0, "let p: P"),
        ("p.x", 0, "(parameter) p: &P"),
        ("Idle;", 0, "S::Idle"),
        ("print", 0, "func print(value)"),
    ],
)
def test_hover(text: str, n: int, hover: str) -> None:
    found = Document(SHAPES).hover(at(SHAPES, text, n))
    assert found is not None
    assert found[2] == hover


def test_hover_over_the_world() -> None:
    source = "ubind @poly as u { u.move(1, 2); }"
    document = Document(source)
    for text, hover in (
        ("@poly", "@poly: UnitType"),
        ("u.move", "(bound unit) u: Unit"),
        ("move", "Unit.move(\n    x: number,\n    y: number\n)"),
    ):
        found = document.hover(at(source, text))
        assert found is not None
        assert found[2] == hover


def test_definition_and_references() -> None:
    document = Document(SHAPES)
    declared = at(SHAPES, "x: number")
    assert document.definition(at(SHAPES, "x * 2")) == (declared, declared + 1)
    assert document.references(declared) == [
        (declared, declared + 1),
        (at(SHAPES, "x * 2"), at(SHAPES, "x * 2") + 1),
        (at(SHAPES, "x: 1"), at(SHAPES, "x: 1") + 1),
    ]
    assert document.definition(at(SHAPES, "print")) is None


def test_two_bindings_of_a_name_are_apart() -> None:
    source = "let a = 1;\nlet a = a + 1;\nprint(a);\n"
    document = Document(source)
    assert document.references(at(source, "a")) == [(4, 5), (19, 20)]
    assert document.references(at(source, "a)")) == [(15, 16), (32, 33)]


def test_rename() -> None:
    document = Document(SHAPES)
    offset = at(SHAPES, "p = P")
    assert document.rename(offset, "origin") == [
        (offset, offset + 1),
        (at(SHAPES, "&p));") + 1, at(SHAPES, "&p));") + 2),
    ]


@pytest.mark.parametrize(
    ("source", "name", "new", "why"),
    [
        ("let a = 1;\nlet b = 2;\nprint(a + b);", "a", "b", "change what"),
        ("let a = 1;\nprint(a);", "a", "if", "isn't a name"),
        ("let a = 1;\nprint(a);", "a", "a b", "isn't a name"),
        ("print(1);", "print", "show", "declared in this file"),
        ("export job: number;\njob = 1;", "job", "work", "another processor"),
    ],
)
def test_rename_is_refused(source: str, name: str, new: str, why: str) -> None:
    with pytest.raises(RenameError, match=why):
        Document(source).rename(at(source, name), new)


def test_outline() -> None:
    assert [
        (o.name, o.kind, [c.name for c in o.children])
        for o in Document(SHAPES).outline()
    ] == [
        ("P", "struct", ["x", "y"]),
        ("S", "enum", ["Idle", "Run"]),
        ("twice", "function", []),
        ("p", "variable", []),
        ("s", "variable", []),
    ]


@pytest.mark.parametrize(
    "line",
    ["a.|", "let q = a.|", "print(a.|", "if a.| ", "while a.|", "a.| = 3;"],
)
def test_fields_complete_in_unfinished_code(line: str) -> None:
    source = (
        f"struct A {{ x: number, y: bool }}\nlet a = A {{ x: 1, y: true }};\n{line}"
    )
    assert labels(source) == ["x", "y"]


def test_methods_variants_and_constants() -> None:
    assert "set_flag" in labels("ubind @poly as u { u.| }")
    assert labels("let p = Pick::Nea|")[:2] == ["Nearest", "Farthest"]
    assert labels("enum S { Idle, Run }\nlet s = S::|") == ["Idle", "Run"]
    assert "@copper" in labels("let x = @cop|")


def test_names_in_scope() -> None:
    source = """\
let top = 1;
func f(arg: number) {
    let before = 2;
    for i in 0..arg do { print(i); }
    |
    let after = 3;
}
"""
    found = labels(source)
    assert {"f", "arg", "before", "while", "print"} <= set(found)
    assert not {"top", "i", "after"} & set(found)


def test_no_completion_in_a_comment_or_a_string() -> None:
    assert labels("let a = 1; // a.|") == []
    assert labels('print("a.|') == []


@pytest.mark.parametrize(
    ("source", "signature"),
    [
        (
            "func f(a: number, b: bool) {}\nf(max(1, 2), |",
            Signature("func f(a: number, b: bool)", ("a: number", "b: bool"), 1),
        ),
        (
            "ubind @poly as u { u.move(1, |",
            Signature(
                "Unit.move(x: number, y: number)",
                ("x: number", "y: number"),
                1,
                descriptions.FUNCTIONS["Unit.move"],
            ),
        ),
    ],
)
def test_signature(source: str, signature: Signature) -> None:
    text, offset = cursor(source)
    assert Document(text).signature(offset) == signature


def test_a_completion_names_its_type() -> None:
    text, offset = cursor("let count = 1;\nprint(cou|);")
    assert Completion("count", "variable", "number") in Document(text).completions(
        offset
    )


# Descriptions (L7).

DOCUMENTED = """\
// A header, which is about no name.

// A region of source text.
//
// Offsets count from 0.
struct Span {
    // Where it begins.
    start: number,
    end: number, // Where it ends.
    line: number,
}
enum Mode {
    Idle, // Nothing to do.
    Run,
}
let gap = 10;  // tiles between two strips
let near = 3;
// ----------
// Its length.
// ----------
func size(s: &Span) -> number { s.end - s.start }
// About the loop, not the variable.
for i in 0..2 do { print(i); }
let span = Span { start: gap, end: near, line: 1 };
print(size(&span)); print(Mode::Idle == Mode::Run);
"""


@pytest.mark.parametrize(
    ("text", "code", "doc"),
    [
        (
            "Span {",
            "struct Span {\n    start: number,\n    end: number,\n    line: number\n}",
            "A region of source text.\n\nOffsets count from 0.",
        ),
        ("start: gap", "(field) Span.start: number", "Where it begins."),
        ("end: near", "(field) Span.end: number", "Where it ends."),
        ("line: 1", "(field) Span.line: number", ""),
        ("Idle ==", "Mode::Idle", "Nothing to do."),
        ("Run)", "Mode::Run", ""),
        ("gap, ", "let gap: number", "tiles between two strips"),
        ("near, ", "let near: number", ""),
        ("size(&", "func size(s: &Span) -> number", "Its length."),
        ("i);", "(loop variable) i: number", ""),
    ],
)
def test_a_comment_describes_a_declaration(text: str, code: str, doc: str) -> None:
    found = Document(DOCUMENTED).hover(at(DOCUMENTED, text))
    assert found is not None
    assert found[2:] == (code, doc)


def test_a_comment_above_fields_on_one_line_is_not_theirs() -> None:
    source = "// A point.\nstruct P { x: number, y: number } // unused\n"
    document = Document(source)
    for text, doc in (("P {", "A point."), ("x:", ""), ("y:", "")):
        found = document.hover(at(source, text))
        assert found is not None
        assert found[3] == doc


@pytest.mark.parametrize(
    ("source", "label", "doc"),
    [
        ("|", "gap", "tiles between two strips"),
        ("|", "size", "Its length."),
        ("|", "Span", "A region of source text.\n\nOffsets count from 0."),
        ("|", "floor", descriptions.FUNCTIONS["floor"]),
        ("|", "Spot", descriptions.TYPES["Spot"]),
        ("span.|", "end", "Where it ends."),
        ("Mode::|", "Idle", "Nothing to do."),
        ("Pick::|", "Nearest", descriptions.MEMBERS["Pick.Nearest"]),
        ("@this.|", "sensor", descriptions.FUNCTIONS["Building.sensor"]),
        ("print(@|", "@mapw", descriptions.VARIABLES["mapw"]),
        ("@this.sensor(@|", "@health", descriptions.PROPERTIES["health"]),
        ("@this.sensor(@|", "@type", descriptions.PROPERTIES["type"]),
    ],
)
def test_a_completion_has_the_description(source: str, label: str, doc: str) -> None:
    text, offset = cursor(DOCUMENTED + source)
    (found,) = (c for c in Document(text).completions(offset) if c.label == label)
    assert found.doc == doc


def test_hover_describes_the_built_ins() -> None:
    source = (
        "ubind @poly as u { let s = u.locate_damaged(); let n: number = s.x; "
        "let e = u.locate_building(BlockGroup::Core, u.sensor(@dead)); "
        "print(@mapw); print(u.sensor(@type) == @poly); }"
    )
    document = Document(source)
    assert document.problems == []
    for text, code, doc in (
        (
            "locate_damaged",
            "Unit.locate_damaged() -> Spot",
            descriptions.FUNCTIONS["Unit.locate_damaged"],
        ),
        ("number", "number", descriptions.TYPES["number"]),
        ("x;", "(field) Spot.x: number", descriptions.MEMBERS["Spot.x"]),
        ("Core", "BlockGroup::Core", descriptions.MEMBERS["BlockGroup.Core"]),
        ("@dead", "@dead: bool", descriptions.PROPERTIES["dead"]),
        ("@type", "@type: Block or UnitType", descriptions.PROPERTIES["type"]),
        (
            "sensor",
            "Unit.sensor(what: Item | Liquid | Property)",
            descriptions.FUNCTIONS["Unit.sensor"],
        ),
        ("@mapw", "@mapw: number", descriptions.VARIABLES["mapw"]),
        ("print", "func print(value)", descriptions.FUNCTIONS["print"]),
    ):
        found = document.hover(at(source, text))
        assert found is not None
        assert found[2:] == (code, doc)


def test_every_built_in_has_a_description() -> None:
    methods = {f"{op.receiver}.{op.method}" for op in METHODS.values()}
    assert set(descriptions.FUNCTIONS) == {*BUILTIN_FUNCTIONS, *FUNCTIONS, *methods}
    assert set(descriptions.PROPERTIES) == {*PROPERTIES, "type"}
    assert set(descriptions.VARIABLES) == {
        n for n, t in CONSTANTS.items() if t not in CONTENT_TYPES
    }
    assert set(descriptions.TYPES) == {
        "Array",
        *BUILTIN_TYPES,
        *BUILTIN_ENUMS,
        *BUILTIN_STRUCTS,
    }
    assert set(descriptions.MEMBERS) == {
        f"{t}.{name}"
        for table in (BUILTIN_ENUMS, BUILTIN_STRUCTS)
        for t, names in table.items()
        for name in names
    }
    assert set(descriptions.SNIPPETS) <= set(KEYWORDS)


def test_the_likeliest_completions_come_first() -> None:
    found = labels("let gap = 1;\nfunc f() {}\n|")
    order = [found.index(x) for x in ("gap", "f", "Spot", "number", "while")]
    assert order == sorted(order)
    assert labels("print(@|")[0] == "@this"
    assert labels("print(@this.sensor(@|")[0] == "@totalItems"


@pytest.mark.parametrize(("source", "offered"), [("wh|", True), ("wh| x do {}", False)])
def test_a_keyword_brings_its_construct(source: str, offered: bool) -> None:
    text, offset = cursor(source)
    (found,) = (c for c in Document(text).completions(offset) if c.label == "while")
    assert bool(found.snippet) == offered


@pytest.mark.parametrize("name", sorted(descriptions.SNIPPETS))
def test_a_snippet_parses(name: str) -> None:
    text = re.sub(r"\$\{\d:([^}]*)\}|\$\d", r"\1", descriptions.SNIPPETS[name])
    parse(text)


# The server.


def hinted(source: str) -> str:
    """The source with its hints written in, between ``‹›``."""
    for h in reversed(Document(source).hints(0, len(source))):
        source = f"{source[: h.offset]}‹{h.label}›{source[h.offset :]}"
    return source


@pytest.mark.parametrize(
    "shown",
    [
        "let a‹: number› = 1;",
        "let mut a‹: Array<number, 2>› = [1, 2];",
        "let a: number = 1;",
        "for i‹: number› in 0..3 do { print(i); }",
        "let a‹: number› = min(1, 2);",
        "let u‹: Unit› = @unit; u.move(‹x:›1, ‹y:›(2 + 3) * 4);",
        "let x‹: number› = 1; let u‹: Unit› = @unit; u.move(x, ‹y:›(x));",
        "link b = cell1; @unit.move(b.sensor(@x), ‹y:›b.sensor(@x));",
        "wait(‹seconds:›0.5);",
        "let a‹: number› = 1; wait(a);",
        "let u‹: Unit› = @unit; let s‹: Spot› = u.locate_ore(@copper);",
        SHAPES,
        "func f(a: number, p: &mut number) { *p = a; } "
        + "let mut p‹: number› = 1; f(‹a:›max(1, 2), &mut p);",
        # A type with an error in it isn't shown.
        "let a = nothing;",
        "let a = [nothing, nothing];",
        # Nor are the names when their number is wrong.
        "func f(a: number, b: number) {}\nf(1);",
        # Nothing while it doesn't parse.
        "let a = 1; let b = ;",
    ],
)
def test_hints(shown: str) -> None:
    assert hinted(re.sub("‹.*?›", "", shown)) == shown


def test_hints_of_a_range() -> None:
    source = "let a = 1;\nlet b = 2;\nlet c = 3;\n"
    (hint,) = Document(source).hints(at(source, "let b"), at(source, "let c") - 1)
    assert hint.offset == at(source, " = 2")


def tokens(source: str) -> list[str]:
    return [
        " ".join((source[t.start : t.end], t.kind, *t.modifiers))
        for t in Document(source).semantic_tokens()
    ]


def test_semantic_tokens() -> None:
    assert tokens(SHAPES) == [
        "P struct declaration",
        "x property declaration",
        "number type defaultLibrary",
        "y property declaration",
        "number type defaultLibrary",
        "S enum declaration",
        "Idle enumMember declaration",
        "Run enumMember declaration",
        "twice function declaration",
        "p parameter declaration readonly",
        "P struct",
        "number type defaultLibrary",
        "p parameter readonly",
        "x property",
        "p variable declaration readonly",
        "P struct",
        "x property",
        "y property",
        "s variable declaration readonly",
        "S enum",
        "Idle enumMember",
        "print function defaultLibrary",
        "twice function",
        "p variable readonly",
    ]
    assert Document("let a = ;").semantic_tokens() == []


def test_semantic_tokens_of_the_world() -> None:
    source = """\
link c = cell1;
export n: number;
let mut h = c.sensor(@health);
h = c.sensor(@copper);
n = h;
wait(1);
ubind @poly as u {
    let s = u.locate_building(BlockGroup::Core, false);
    print(s.found);
}
"""
    assert Document(source).problems == []
    assert tokens(source) == [
        "c variable declaration readonly",
        "n variable declaration",
        "number type defaultLibrary",
        "h variable declaration",
        "c variable readonly",
        "sensor method defaultLibrary",
        "@health property readonly defaultLibrary",
        "h variable",
        "c variable readonly",
        "sensor method defaultLibrary",
        "@copper variable readonly defaultLibrary",
        "n variable",
        "h variable",
        "wait function defaultLibrary",
        "@poly variable readonly defaultLibrary",
        "u variable declaration readonly",
        "s variable declaration readonly",
        "u variable readonly",
        "locate_building method defaultLibrary",
        "BlockGroup enum defaultLibrary",
        "Core enumMember defaultLibrary",
        "print function defaultLibrary",
        "s variable readonly",
        "found property defaultLibrary",
    ]


@pytest.mark.parametrize(
    "path", sorted(EXAMPLES.rglob("*.mist")), ids=lambda path: path.stem
)
def test_the_examples_have_hints_and_tokens(path: Path) -> None:
    source = path.read_text()
    document = Document(source)
    assert all(h.label for h in document.hints(0, len(source)))
    found = document.semantic_tokens()
    assert found
    for a, b in pairwise(found):
        assert a.end <= b.start
    # Every name is told apart, but for those in the file's attributes, the
    # blocks of links, which are the game's, and `ubind`'s `release`.
    known = {t.start for t in found}
    missed = {
        t.text
        for t in document.tokens
        if t.kind is TokenKind.IDENT and t.span.start not in known
    }
    assert document.program is not None
    allowed = {"release"} | {
        node.block
        for node in document.program.body
        if isinstance(node, (ast.Link, ast.Remote))
    }
    for attribute in document.program.attributes:
        allowed |= {attribute.name, *(a.name for a in attribute.args)}
    assert missed <= allowed


def send(pipe: IO[bytes], message: dict[str, Any]) -> None:
    body = json.dumps({"jsonrpc": "2.0", **message}).encode()
    pipe.write(f"Content-Length: {len(body)}\r\n\r\n".encode() + body)
    pipe.flush()


def receive(pipe: IO[bytes]) -> dict[str, Any]:
    length = 0
    while (line := pipe.readline()) != b"\r\n":
        assert line, "the server stopped"
        name, _, value = line.decode().partition(":")
        if name.lower() == "content-length":
            length = int(value)
    message = json.loads(pipe.read(length))
    assert isinstance(message, dict)
    return message


def test_a_session() -> None:
    uri = "file:///tmp/a.mist"
    with subprocess.Popen(
        [sys.executable, "-m", "mist", "lsp"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
    ) as server:
        assert server.stdin is not None and server.stdout is not None
        stdin, stdout = server.stdin, server.stdout
        ids = iter(range(1, 100))

        def request(method: str, params: object) -> dict[str, Any]:
            number = next(ids)
            send(stdin, {"id": number, "method": method, "params": params})
            reply = receive(stdout)
            assert reply["id"] == number
            return reply

        def notify(method: str, params: object) -> None:
            send(stdin, {"method": method, "params": params})

        def place(line: int, character: int) -> dict[str, object]:
            return {
                "textDocument": {"uri": uri},
                "position": {"line": line, "character": character},
            }

        try:
            snippets = {"completion": {"completionItem": {"snippetSupport": True}}}
            started = request(
                "initialize", {"capabilities": {"textDocument": snippets}}
            )["result"]
            assert started["capabilities"]["textDocumentSync"]["change"] == 1
            assert started["capabilities"]["renameProvider"]
            notify("initialized", {})

            notify(
                "textDocument/didOpen",
                {
                    "textDocument": {
                        "uri": uri,
                        "languageId": "mist",
                        "version": 1,
                        "text": 'print("😀"); z;',
                    }
                },
            )
            (problem,) = receive(stdout)["params"]["diagnostics"]
            assert problem["message"] == "unknown name 'z'"
            # UTF-16: the face is two units.
            assert problem["range"] == {
                "start": {"line": 0, "character": 13},
                "end": {"line": 0, "character": 14},
            }

            notify(
                "textDocument/didChange",
                {
                    "textDocument": {"uri": uri, "version": 2},
                    "contentChanges": [{"text": "let z = 1; // One.\nprint(z);\n"}],
                },
            )
            assert receive(stdout)["params"]["diagnostics"] == []
            hover = request("textDocument/hover", place(1, 6))["result"]
            assert hover["contents"]["value"] == ("```mist\nlet z: number\n```\n\nOne.")
            found = request("textDocument/definition", place(1, 6))["result"]
            assert found["range"]["start"] == {"line": 0, "character": 4}
            whole = {"start": {"line": 0, "character": 0}, "end": {"line": 2}}
            whole["end"]["character"] = 0
            file = {"textDocument": {"uri": uri}}
            (hint,) = request("textDocument/inlayHint", {**file, "range": whole})[
                "result"
            ]
            assert hint["position"] == {"line": 0, "character": 5}
            assert (hint["label"], hint["kind"]) == (": number", 1)
            legend = started["capabilities"]["semanticTokensProvider"]["legend"]
            assert legend["tokenTypes"][0] == "variable"
            coloured = request("textDocument/semanticTokens/full", file)["result"]
            assert coloured["data"] == [0, 4, 1, 0, 3, 1, 0, 5, 3, 4, 0, 6, 1, 0, 2]
            renamed = request("textDocument/rename", {**place(1, 6), "newName": "n"})
            assert len(renamed["result"]["changes"][uri]) == 2
            refused = request("textDocument/rename", {**place(1, 6), "newName": "if"})
            assert refused["error"]["message"] == "'if' isn't a name"
            items = request("textDocument/completion", place(1, 7))["result"]
            (z,) = (item for item in items if item["label"] == "z")
            assert z["documentation"] == {"kind": "markdown", "value": "One."}
            items = request("textDocument/completion", place(2, 0))["result"]
            (loop,) = (item for item in items if item["label"] == "while")
            assert loop["insertTextFormat"] == 2
            assert loop["textEdit"]["newText"].startswith("while ${1:condition} do {")

            notify("textDocument/didClose", {"textDocument": {"uri": uri}})
            assert receive(stdout)["params"]["diagnostics"] == []
            assert request("shutdown", None)["result"] is None
            notify("exit", None)
            assert server.wait(timeout=30) == 0
        finally:
            server.kill()


@pytest.mark.parametrize(
    ("offered", "character"),
    [(["utf-8", "utf-16"], 15), (["utf-16"], 13), (["utf-32"], 12)],
)
def test_the_agreed_encoding(offered: list[str], character: int) -> None:
    uri = "file:///tmp/a.mist"
    with subprocess.Popen(
        [sys.executable, "-m", "mist", "lsp"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
    ) as server:
        assert server.stdin is not None and server.stdout is not None
        try:
            capabilities = {"general": {"positionEncodings": offered}}
            send(
                server.stdin,
                {
                    "id": 1,
                    "method": "initialize",
                    "params": {"capabilities": capabilities},
                },
            )
            agreed = receive(server.stdout)["result"]["capabilities"]
            units = {"utf-8": 15, "utf-16": 13, "utf-32": 12}
            assert units[agreed["positionEncoding"]] == character
            file = {"uri": uri, "languageId": "mist", "version": 1}
            send(
                server.stdin,
                {
                    "method": "textDocument/didOpen",
                    "params": {"textDocument": {**file, "text": 'print("😀"); z;'}},
                },
            )
            (problem,) = receive(server.stdout)["params"]["diagnostics"]
            assert problem["range"]["start"] == {"line": 0, "character": character}
        finally:
            server.kill()


def test_without_the_extra(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.setattr("importlib.util.find_spec", lambda name: None)
    assert mist.main(["lsp"]) == 1
    assert "install mist[lsps]" in capsys.readouterr().err


def test_features_need_nothing_outside_mist() -> None:
    """Only ``mist.lsp.server`` needs the extra (LSP.md L1)."""
    code = "import sys, mist.lsp.features; assert 'pygls' not in sys.modules"
    root = Path(__file__).parent.parent
    subprocess.run([sys.executable, "-c", code], check=True, cwd=root)
