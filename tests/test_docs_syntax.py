"""Every Mist example in DOCS.md and GRAMMAR.md must parse."""

import re
from pathlib import Path

import pytest

from mist.syntax import parse

ROOT = Path(__file__).resolve().parent.parent


def mist_blocks(name: str) -> list[object]:
    text = (ROOT / "docs" / name).read_text()
    return [
        pytest.param(m.group(1), id=f"{name}:{text[: m.start()].count(chr(10)) + 1}")
        for m in re.finditer(r"```mist\n(.*?)```", text, re.DOTALL)
    ]


# DOCS.md §2.1 has two functions named `calculate` in separate snippets, and
# several snippets are fragments (bare `match`, statements using free
# names). Parsing checks syntax only, so each snippet parses on its own.
@pytest.mark.parametrize("source", mist_blocks("DOCS.md") + mist_blocks("GRAMMAR.md"))
def test_example_parses(source: str) -> None:
    parse(source)
