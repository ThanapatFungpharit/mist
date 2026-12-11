"""Rustc-style rendering of errors (SEMANTICS.md S15)."""

import pytest

from mist.diagnostics import SourceErrors, render, summary
from mist.ir import lower_source
from mist.syntax.tokens import NO_SPAN, Span


def test_renders_header_location_and_underline() -> None:
    source = "let a = 1;\nlet b = zed + 1;\n"
    start = source.index("zed")
    span = Span(start, start + 3, 2, 9)
    assert render(source, "unknown name 'zed'", span, path="m.mist") == (
        "error: unknown name 'zed'\n"
        " --> m.mist:2:9\n"
        "  |\n"
        "2 | let b = zed + 1;\n"
        "  |         ^^^\n"
    )


def test_gutter_widens_with_the_line_number() -> None:
    source = "\n" * 11 + "x;"
    span = Span(11, 12, 12, 1)
    lines = render(source, "bad", span).splitlines()
    assert lines[1:] == ["  --> <stdin>:12:1", "   |", "12 | x;", "   | ^"]


def test_multiline_span_is_cut_at_the_end_of_its_first_line() -> None:
    source = "foo(\n  1);"
    assert render(source, "m", Span(0, len(source), 1, 1)).endswith("  | ^^^^\n")


def test_tabs_keep_the_carets_aligned() -> None:
    source = "\tf(\tq);"
    start = source.index("q")
    assert render(source, "m", Span(start, start + 1, 1, 5)).endswith("  | \t  \t^\n")


def test_span_at_end_of_file_gets_one_caret() -> None:
    source = "let x = 1"
    span = Span(len(source), len(source) + 1, 1, len(source) + 1)
    assert render(source, "m", span).endswith("  |          ^\n")


def test_no_span_gives_the_header_alone() -> None:
    assert render("x", "too big", NO_SPAN) == "error: too big\n"
    assert render("x", "w", level="warning") == "warning: w\n"


def test_color_wraps_level_and_carets() -> None:
    text = render("x;", "bad", Span(0, 1, 1, 1), color=True)
    assert text.startswith("\x1b[1;31merror\x1b[0m")
    assert "\x1b[1;31m^\x1b[0m" in text


def test_summary_counts() -> None:
    assert summary(1) == "error: aborting due to 1 previous error\n"
    assert summary(3) == "error: aborting due to 3 previous errors\n"


def test_lowering_raises_every_error_with_its_span() -> None:
    with pytest.raises(SourceErrors) as info:
        lower_source("print(a);\nprint(b);")
    errors = info.value.errors
    assert [(m, s.line, s.column) for m, s in errors] == [
        ("unknown name 'a'", 1, 7),
        ("unknown name 'b'", 2, 7),
    ]
    assert str(info.value) == "1:7: unknown name 'a'\n2:7: unknown name 'b'"
    assert isinstance(info.value, ValueError)
