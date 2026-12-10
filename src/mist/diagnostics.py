"""Render errors the way rustc does (SEMANTICS.md S15): a header, the file
and position, then the source line with the span underlined.

    error: unknown name 'z'
     --> main.mist:3:11
      |
    3 |   let y = z + 1;
      |           ^
"""

from __future__ import annotations

from collections.abc import Sequence

from mist.syntax.tokens import Span

_RESET = "\x1b[0m"
_BOLD = "\x1b[1m"
_LEVEL = {"error": "\x1b[1;31m", "warning": "\x1b[1;33m"}
_GUTTER = "\x1b[1;34m"


class SourceErrors(ValueError):
    """Errors found in the source, each with a span (SEMANTICS.md S15).

    ``str()`` gives one ``line:column: message`` per error, as before."""

    def __init__(self, errors: Sequence[tuple[str, Span]]):
        self.errors = tuple(errors)
        super().__init__("\n".join(f"{span}: {message}" for message, span in errors))


def render(
    source: str,
    message: str,
    span: Span | None = None,
    *,
    path: str = "<stdin>",
    level: str = "error",
    color: bool = False,
) -> str:
    """One diagnostic, ending in a newline. Without a span (or with
    ``NO_SPAN``) only the header line is given."""

    def paint(style: str, text: str) -> str:
        return f"{style}{text}{_RESET}" if color else text

    header = paint(_LEVEL.get(level, _BOLD), level) + paint(_BOLD, f": {message}")
    if span is None or span.line <= 0:
        return header + "\n"
    start = min(span.start, len(source))
    line_start = source.rfind("\n", 0, start) + 1
    line_end = source.find("\n", start)
    if line_end < 0:
        line_end = len(source)
    text = source[line_start:line_end].rstrip("\r")
    # Underline to the span's end, or to the end of its first line.
    width = max(1, min(span.end, line_start + len(text)) - start)
    # Keep tabs in the padding, so the carets line up under them.
    pad = "".join(c if c == "\t" else " " for c in text[: start - line_start])
    number = str(span.line)
    blank = " " * len(number)
    bar = paint(_GUTTER, "|")
    return (
        f"{header}\n"
        f"{blank}{paint(_GUTTER, '-->')} {path}:{span.line}:{span.column}\n"
        f"{blank} {bar}\n"
        f"{paint(_GUTTER, number)} {bar} {text}\n"
        f"{blank} {bar} {pad}{paint(_LEVEL.get(level, _BOLD), '^' * width)}\n"
    )


def summary(count: int, *, color: bool = False) -> str:
    """The closing line, as rustc gives it."""
    errors = "1 previous error" if count == 1 else f"{count} previous errors"
    return render("", f"aborting due to {errors}", color=color)
