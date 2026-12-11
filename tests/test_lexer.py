import re

import pytest

from mist.syntax import MistSyntaxError, TokenKind, tokenize

K = TokenKind


def kinds(source: str) -> list[TokenKind]:
    return [t.kind for t in tokenize(source)][:-1]


def values(source: str) -> list[str | int | float | None]:
    return [t.value for t in tokenize(source)][:-1]


def test_eof_token() -> None:
    tokens = tokenize("")
    assert [t.kind for t in tokens] == [K.EOF]


def test_keywords_and_identifiers() -> None:
    assert kinds("let mut x_1 _ _y struct enum number") == [
        K.LET,
        K.MUT,
        K.IDENT,
        K.UNDERSCORE,
        K.IDENT,
        K.STRUCT,
        K.ENUM,
        K.IDENT,
    ]


def test_type_names_are_not_keywords() -> None:
    assert kinds("number bool str Array Item") == [K.IDENT] * 5


@pytest.mark.parametrize(
    ("source", "value"),
    [
        ("0", 0),
        ("42", 42),
        ("1_000", 1000),
        ("1.5", 1.5),
        ("1e3", 1000.0),
        ("2.5E-2", 0.025),
        ("1e+2", 100.0),
        ("0xff", 255),
        ("0xFF_FF", 65535),
        ("0b1010", 10),
    ],
)
def test_numbers(source: str, value: float) -> None:
    (token,) = tokenize(source)[:-1]
    assert token.kind is K.NUMBER
    assert token.value == value
    assert type(token.value) is type(value)


def test_range_is_not_a_fraction() -> None:
    assert kinds("0..4") == [K.NUMBER, K.DOT_DOT, K.NUMBER]
    assert values("0..4") == [0, None, 4]


def test_field_access_on_number_is_dot() -> None:
    assert kinds("1.x") == [K.NUMBER, K.DOT, K.IDENT]


@pytest.mark.parametrize("source", ["12abc", "0x", "0b2", "1_x", "0xg"])
def test_invalid_numbers(source: str) -> None:
    with pytest.raises(MistSyntaxError):
        tokenize(source)


@pytest.mark.parametrize(
    ("source", "value"),
    [
        ('""', ""),
        ('"hello"', "hello"),
        (r'"a\nb"', "a\nb"),
        (r'"f\"\\."', 'f"\\.'),
        ('"{0} // not a comment"', "{0} // not a comment"),
    ],
)
def test_strings(source: str, value: str) -> None:
    (token,) = tokenize(source)[:-1]
    assert token.kind is K.STRING
    assert token.value == value
    assert token.text == source


@pytest.mark.parametrize(
    ("source", "message"),
    [
        ('"abc', "unterminated string"),
        ('"ab\ncd"', "unterminated string"),
        (r'"a\tb"', "invalid escape"),
        ('"a\\', "invalid escape"),
        ('"a\rb"', "carriage return"),
    ],
)
def test_invalid_strings(source: str, message: str) -> None:
    with pytest.raises(MistSyntaxError, match=re.escape(message)):
        tokenize(source)


def test_constants() -> None:
    tokens = tokenize("@copper @phase-fabric @time @0")[:-1]
    assert [t.kind for t in tokens] == [K.AT_IDENT] * 4
    assert [t.value for t in tokens] == ["copper", "phase-fabric", "time", "0"]


def test_at_without_name() -> None:
    with pytest.raises(MistSyntaxError, match="after '@'"):
        tokenize("@ x")


def test_longest_operator_match() -> None:
    assert kinds("** <= >= == != << >> -> => .. :: += -= *= /= %=") == [
        K.STAR_STAR,
        K.LT_EQ,
        K.GT_EQ,
        K.EQ_EQ,
        K.BANG_EQ,
        K.LT_LT,
        K.GT_GT,
        K.ARROW,
        K.FAT_ARROW,
        K.DOT_DOT,
        K.COLON_COLON,
        K.PLUS_EQ,
        K.MINUS_EQ,
        K.STAR_EQ,
        K.SLASH_EQ,
        K.PERCENT_EQ,
    ]


def test_comments_are_skipped() -> None:
    source = "a // line\n/* block\n spanning */ b /**/ c"
    assert kinds(source) == [K.IDENT, K.IDENT, K.IDENT]


def test_unterminated_block_comment() -> None:
    with pytest.raises(MistSyntaxError, match="unterminated block comment"):
        tokenize("a /* b")


@pytest.mark.parametrize("source", ["!", "$", "a ? b", "é"])
def test_unexpected_characters(source: str) -> None:
    with pytest.raises(MistSyntaxError, match="unexpected character"):
        tokenize(source)


def test_spans() -> None:
    tokens = tokenize("let x =\n  42;")
    forty_two = tokens[3]
    assert forty_two.text == "42"
    assert (forty_two.span.line, forty_two.span.column) == (2, 3)
    assert (forty_two.span.start, forty_two.span.end) == (10, 12)


def test_error_position() -> None:
    with pytest.raises(MistSyntaxError) as info:
        tokenize("a\n  $")
    assert (info.value.span.line, info.value.span.column) == (2, 3)
    assert str(info.value).startswith("2:3:")
