"""The language server (docs/LSP.md): what ``mist.lsp.features`` answers,
and one session with the server over its standard input and output."""

import json
import subprocess
import sys
from pathlib import Path
from typing import IO, Any

import pytest

import mist
from mist.lsp.features import Completion, Document, Problem, RenameError, Signature
from mist.lsp.positions import Lines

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
        ("P", 0, "struct P { x: number, y: number }"),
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
        ("move", "Unit.move(x: number, y: number)"),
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
            Signature("Unit.move(x: number, y: number)", ("x: number", "y: number"), 1),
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


# The server.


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
            started = request("initialize", {"capabilities": {}})["result"]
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
                    "contentChanges": [{"text": "let z = 1;\nprint(z);"}],
                },
            )
            assert receive(stdout)["params"]["diagnostics"] == []
            hover = request("textDocument/hover", place(1, 6))["result"]
            assert hover["contents"]["value"] == "```mist\nlet z: number\n```"
            found = request("textDocument/definition", place(1, 6))["result"]
            assert found["range"]["start"] == {"line": 0, "character": 4}
            renamed = request("textDocument/rename", {**place(1, 6), "newName": "n"})
            assert len(renamed["result"]["changes"][uri]) == 2
            refused = request("textDocument/rename", {**place(1, 6), "newName": "if"})
            assert refused["error"]["message"] == "'if' isn't a name"
            items = request("textDocument/completion", place(1, 7))["result"]
            assert "z" in [item["label"] for item in items]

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
