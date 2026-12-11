"""Lexer for Mist source text (GRAMMAR.md §1)."""

from collections.abc import Callable
from itertools import repeat

from mist.numbers import literal_value
from mist.syntax.tokens import (
    KEYWORDS,
    OPERATORS,
    MistSyntaxError,
    Span,
    Token,
    TokenKind,
)

_ESCAPES = {"n": "\n", '"': '"', "\\": "\\"}


def _is_ident_start(c: str) -> bool:
    return c == "_" or ("a" <= c <= "z") or ("A" <= c <= "Z")


def _is_ident_char(c: str) -> bool:
    return _is_ident_start(c) or c.isdigit() and c.isascii()


def _is_digit(c: str) -> bool:
    return "0" <= c <= "9"


class Lexer:
    def __init__(self, source: str):
        self.source = source
        self.pos = 0
        self.line = 1
        self.line_start = 0

    # Position helpers.

    def _peek(self, offset: int = 0) -> str:
        i = self.pos + offset
        return self.source[i] if i < len(self.source) else ""

    def _advance(self, count: int = 1) -> None:
        for _ in repeat(None, count):
            if self.source[self.pos] == "\n":
                self.line += 1
                self.line_start = self.pos + 1
            self.pos += 1

    def _span_from(self, start: int, line: int, column: int) -> Span:
        return Span(start, self.pos, line, column)

    def _here(self) -> tuple[int, int, int]:
        return self.pos, self.line, self.pos - self.line_start + 1

    def _error(self, message: str, start: tuple[int, int, int]) -> MistSyntaxError:
        offset, line, column = start
        return MistSyntaxError(
            message, Span(offset, max(self.pos, offset + 1), line, column)
        )

    # Main loop.

    def tokens(self) -> list[Token]:
        result: list[Token] = []
        while True:
            self._skip_trivia()
            start = self._here()
            if self.pos >= len(self.source):
                result.append(Token(TokenKind.EOF, "", None, self._span_from(*start)))
                return result
            result.append(self._token(start))

    def _skip_trivia(self) -> None:
        while self.pos < len(self.source):
            c = self._peek()
            if c in " \t\r\n":
                self._advance()
            elif c == "/" and self._peek(1) == "/":
                while self.pos < len(self.source) and self._peek() != "\n":
                    self._advance()
            elif c == "/" and self._peek(1) == "*":
                start = self._here()
                self._advance(2)
                while not (self._peek() == "*" and self._peek(1) == "/"):
                    if self.pos >= len(self.source):
                        raise self._error("unterminated block comment", start)
                    self._advance()
                self._advance(2)
            else:
                return

    def _token(self, start: tuple[int, int, int]) -> Token:
        c = self._peek()
        if _is_ident_start(c):
            return self._identifier(start)
        if _is_digit(c):
            return self._number(start)
        if c == '"':
            return self._string(start)
        if c == "@":
            return self._at_ident(start)
        for text, kind in OPERATORS:
            if self.source.startswith(text, self.pos):
                self._advance(len(text))
                return Token(kind, text, None, self._span_from(*start))
        self._advance()
        raise self._error(f"unexpected character {c!r}", start)

    def _identifier(self, start: tuple[int, int, int]) -> Token:
        while _is_ident_char(self._peek()):
            self._advance()
        text = self.source[start[0] : self.pos]
        span = self._span_from(*start)
        if text == "_":
            return Token(TokenKind.UNDERSCORE, text, None, span)
        kind = KEYWORDS.get(text, TokenKind.IDENT)
        return Token(kind, text, text if kind is TokenKind.IDENT else None, span)

    def _digits(
        self, is_digit: Callable[[str], bool], start: tuple[int, int, int], what: str
    ) -> None:
        if not is_digit(self._peek()):
            raise self._error(f"expected {what} digit", start)
        while is_digit(self._peek()) or self._peek() == "_":
            self._advance()

    def _number(self, start: tuple[int, int, int]) -> Token:
        value: int | float
        if self._peek() == "0" and self._peek(1) in ("x", "b"):
            base = 16 if self._peek(1) == "x" else 2
            self._advance(2)
            if base == 16:
                self._digits(
                    lambda c: c != "" and c in "0123456789abcdefABCDEF", start, "hex"
                )
            else:
                self._digits(lambda c: c in ("0", "1") and c != "", start, "binary")
            text = self.source[start[0] : self.pos]
            value = int(text[2:].replace("_", ""), base)
        else:
            self._digits(_is_digit, start, "decimal")
            is_float = False
            # A fraction needs a digit after the dot, so `0..4` is a range.
            if self._peek() == "." and _is_digit(self._peek(1)):
                is_float = True
                self._advance()
                self._digits(_is_digit, start, "decimal")
            if self._peek() in ("e", "E") and (
                _is_digit(self._peek(1))
                or (self._peek(1) in ("+", "-") and _is_digit(self._peek(2)))
            ):
                is_float = True
                self._advance(2 if self._peek(1) in ("+", "-") else 1)
                self._digits(_is_digit, start, "exponent")
            text = self.source[start[0] : self.pos]
            cleaned = text.replace("_", "")
            # A fraction means what the game reads for it (mist.numbers).
            value = literal_value(cleaned) if is_float else int(cleaned)
        if _is_ident_char(self._peek()):
            while _is_ident_char(self._peek()):
                self._advance()
            raise self._error(
                f"invalid number literal {self.source[start[0] : self.pos]!r}", start
            )
        return Token(TokenKind.NUMBER, text, value, self._span_from(*start))

    def _string(self, start: tuple[int, int, int]) -> Token:
        self._advance()  # opening quote
        chars: list[str] = []
        while True:
            c = self._peek()
            if c == "" or c == "\n":
                raise self._error("unterminated string literal", start)
            if c == "\r":
                raise self._error("carriage return in a string literal", self._here())
            if c == '"':
                self._advance()
                break
            if c == "\\":
                escape_start = self._here()
                escaped = self._peek(1)
                if escaped not in _ESCAPES or escaped == "":
                    self._advance(2 if escaped not in ("", "\n") else 1)
                    raise self._error(
                        f"invalid escape '\\{escaped}' (only \\n, \\\" and \\\\ are allowed)",
                        escape_start,
                    )
                chars.append(_ESCAPES[escaped])
                self._advance(2)
                continue
            chars.append(c)
            self._advance()
        text = self.source[start[0] : self.pos]
        return Token(TokenKind.STRING, text, "".join(chars), self._span_from(*start))

    def _at_ident(self, start: tuple[int, int, int]) -> Token:
        self._advance()  # @
        c = self._peek()
        if not (c.isascii() and (c.isalpha() or c.isdigit())):
            raise self._error("expected a name after '@'", start)
        while (c := self._peek()) and c.isascii() and (c.isalnum() or c == "-"):
            self._advance()
        text = self.source[start[0] : self.pos]
        return Token(TokenKind.AT_IDENT, text, text[1:], self._span_from(*start))


def tokenize(source: str) -> list[Token]:
    """Split Mist source text into tokens, ending with an EOF token."""
    return Lexer(source).tokens()
