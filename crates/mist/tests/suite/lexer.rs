//! Tokens (GRAMMAR.md §1).

use mist::numbers::Number;
use mist::syntax::tokenize;
use mist::syntax::tokens::{TokenKind, TokenValue};

use crate::{assert_each, assert_rejected};

fn kinds(source: &str) -> Vec<TokenKind> {
    let mut kinds: Vec<TokenKind> = tokenize(source).unwrap().iter().map(|t| t.kind).collect();
    assert_eq!(kinds.pop(), Some(TokenKind::Eof));
    kinds
}

fn value(source: &str) -> TokenValue {
    let tokens = tokenize(source).unwrap();
    assert_eq!(tokens.len(), 2, "{source}");
    assert_eq!(&*tokens[0].text, source);
    tokens[0].value.clone()
}

#[test]
fn keywords_and_identifiers() {
    use TokenKind::*;
    assert_eq!(kinds(""), []);
    assert_eq!(
        kinds("let mut x_1 _ _y struct enum number"),
        [Let, Mut, Ident, Underscore, Ident, Struct, Enum, Ident]
    );
    assert_eq!(kinds("number bool str Array Item"), [Ident; 5]);
}

#[test]
fn numbers() {
    for (source, n) in [
        ("0", 0),
        ("42", 42),
        ("1_000", 1000),
        ("0xff", 255),
        ("0xFF_FF", 65535),
        ("0b1010", 10),
    ] {
        assert!(matches!(value(source), TokenValue::Number(Number::Int(i)) if i == n));
    }
    for (source, n) in [
        ("1.5", 1.5),
        ("1e3", 1000.0),
        ("2.5E-2", 0.025),
        ("1e+2", 100.0),
    ] {
        assert!(matches!(value(source), TokenValue::Number(Number::Float(x)) if x == n));
    }
}

#[test]
fn a_dot_after_a_number() {
    use TokenKind::*;
    assert_eq!(kinds("0..4"), [Number, DotDot, Number]);
    assert_eq!(kinds("1.x"), [Number, Dot, Ident]);
}

#[test]
fn invalid_numbers() {
    let sources = &["12abc", "0x", "0b2", "1_x", "0xg"];
    assert_each(sources, |source| tokenize(source).is_err());
}

#[test]
fn strings() {
    for (source, text) in [
        ("\"\"", ""),
        ("\"hello\"", "hello"),
        (r#""a\nb""#, "a\nb"),
        (r#""f\"\\.""#, "f\"\\."),
        ("\"{0} // not a comment\"", "{0} // not a comment"),
    ] {
        assert!(matches!(value(source), TokenValue::Text(t) if &*t == text));
    }
}

const INVALID: &[(&str, &str)] = &[
    (r#""abc"#, "unterminated string"),
    ("\"ab\ncd\"", "unterminated string"),
    (r#""a\tb""#, "invalid escape"),
    (r#""a\"#, "invalid escape"),
    ("\"a\rb\"", "carriage return"),
    ("@ x", "after '@'"),
    ("a /* b", "unterminated block comment"),
    ("!", "unexpected character"),
    ("$", "unexpected character"),
    ("a ? b", "unexpected character"),
    ("é", "unexpected character"),
];

#[test]
fn invalid_tokens() {
    assert_rejected(INVALID, tokenize);
}

#[test]
fn constants() {
    let tokens = tokenize("@copper @phase-fabric @time @0").unwrap();
    let names: Vec<&str> = tokens
        .iter()
        .filter(|t| t.kind == TokenKind::AtIdent)
        .map(|t| match &t.value {
            TokenValue::Text(name) => &**name,
            _ => panic!("a constant has a name"),
        })
        .collect();
    assert_eq!(names, ["copper", "phase-fabric", "time", "0"]);
}

#[test]
fn the_longest_operator_matches() {
    let operators = "** <= >= == != << >> -> => .. :: += -= *= /= %=";
    let texts: Vec<String> = tokenize(operators)
        .unwrap()
        .iter()
        .filter(|t| t.kind != TokenKind::Eof)
        .map(|t| t.text.to_string())
        .collect();
    assert_eq!(texts.join(" "), operators);
}

#[test]
fn comments_are_skipped() {
    let source = "a // line\n/* block\n spanning */ b /**/ c";
    assert_eq!(kinds(source), [TokenKind::Ident; 3]);
}

#[test]
fn positions_count_code_points() {
    let tokens = tokenize("let x =\n  42; // é\n \"é\" y").unwrap();
    let place = |n: usize| {
        let s = tokens[n].span;
        (s.start, s.end, s.line, s.column)
    };
    assert_eq!(place(3), (10, 12, 2, 3));
    assert_eq!(&*tokens[6].text, "y");
    assert_eq!(place(6), (24, 25, 3, 6));
    let error = tokenize("a\n  $").unwrap_err();
    assert!(error.to_string().starts_with("2:3: "), "{error}");
}
