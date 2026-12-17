"""Tokens produced by the lexer (GRAMMAR.md §1)."""

from dataclasses import dataclass
from enum import StrEnum
from typing import override


@dataclass(frozen=True, slots=True)
class Span:
    """A region of source text: byte offsets plus the 1-based start position."""

    start: int
    end: int
    line: int
    column: int

    def to(self, other: Span) -> Span:
        """The span from the start of ``self`` to the end of ``other``."""
        return Span(self.start, other.end, self.line, self.column)

    @override
    def __str__(self) -> str:
        return f"{self.line}:{self.column}"


NO_SPAN = Span(0, 0, 0, 0)


class MistSyntaxError(Exception):
    """A lexical or syntax error, with the position where it was found."""

    def __init__(self, message: str, span: Span):
        super().__init__(f"{span}: {message}")
        self.message = message
        self.span = span


class TokenKind(StrEnum):
    # Literals and names.
    IDENT = "identifier"
    NUMBER = "number"
    STRING = "string"
    AT_IDENT = "@constant"
    EOF = "end of file"

    # Keywords.
    AND = "and"
    AS = "as"
    BREAK = "break"
    CONTINUE = "continue"
    DO = "do"
    ELSE = "else"
    ENUM = "enum"
    EXPORT = "export"
    FALSE = "false"
    FOR = "for"
    FUNC = "func"
    IF = "if"
    IN = "in"
    INLINE = "inline"
    LET = "let"
    LINK = "link"
    MATCH = "match"
    MUT = "mut"
    NOT = "not"
    OR = "or"
    PUBLIC = "public"
    REMOTE = "remote"
    REPEAT = "repeat"
    RETURN = "return"
    STRUCT = "struct"
    THEN = "then"
    UBIND = "ubind"
    UNSAFE = "unsafe"
    TRUE = "true"
    NULL = "null"
    UNTIL = "until"
    WHILE = "while"

    # Operators and punctuation.
    PLUS = "+"
    MINUS = "-"
    STAR = "*"
    SLASH = "/"
    PERCENT = "%"
    STAR_STAR = "**"
    EQ_EQ = "=="
    BANG_EQ = "!="
    LT = "<"
    LT_EQ = "<="
    GT = ">"
    GT_EQ = ">="
    AMP = "&"
    PIPE = "|"
    CARET = "^"
    TILDE = "~"
    LT_LT = "<<"
    GT_GT = ">>"
    EQ = "="
    PLUS_EQ = "+="
    MINUS_EQ = "-="
    STAR_EQ = "*="
    SLASH_EQ = "/="
    PERCENT_EQ = "%="
    ARROW = "->"
    FAT_ARROW = "=>"
    DOT_DOT = ".."
    DOT = "."
    COMMA = ","
    COLON = ":"
    COLON_COLON = "::"
    SEMICOLON = ";"
    UNDERSCORE = "_"
    LPAREN = "("
    RPAREN = ")"
    LBRACE = "{"
    RBRACE = "}"
    LBRACKET = "["
    HASH_LBRACKET = "#["
    RBRACKET = "]"


KEYWORDS: dict[str, TokenKind] = {
    kind.value: kind
    for kind in TokenKind
    if kind.value.isalpha()
    and kind not in {TokenKind.IDENT, TokenKind.NUMBER, TokenKind.STRING}
}

# Longest first, so that the lexer always takes the longest match.
OPERATORS: list[tuple[str, TokenKind]] = sorted(
    (
        (kind.value, kind)
        for kind in TokenKind
        if not kind.value[0].isalnum()
        and kind.value[0] not in "@_ "
        and kind is not TokenKind.EOF
    ),
    key=lambda pair: -len(pair[0]),
)


@dataclass(frozen=True, slots=True)
class Token:
    kind: TokenKind
    text: str
    """The source text of the token."""
    value: str | int | float | None
    """Decoded value: the number for NUMBER, the unescaped text for STRING,
    the name without ``@`` for AT_IDENT, the name for IDENT."""
    span: Span

    @override
    def __str__(self) -> str:
        if self.kind is TokenKind.EOF:
            return "end of file"
        return repr(self.text)
