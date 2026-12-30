//! MLOG as text: the tokens of a line, and which of them the game reads as
//! variables.

use std::fmt::Write;

use crate::numbers::{is_integer, spell};

/// Every integer up to this one, 2^53, is a `double`.
pub const EXACT_INTEGER: f64 = 9_007_199_254_740_992.0;

/// Splits a line on spaces, keeping string literals whole.
pub fn tokens(line: &str) -> Vec<&str> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut k = 0;
    while k < bytes.len() {
        let start = k;
        match bytes[k] {
            b' ' => {
                k += 1;
                continue;
            }
            b'"' => {
                k += 1;
                while k < bytes.len() && bytes[k] != b'"' {
                    k += if bytes[k] == b'\\' { 2 } else { 1 };
                }
                // A string that isn't closed ends with the line.
                k = bytes.len().min(k + 1);
            }
            _ => {
                while k < bytes.len() && bytes[k] != b' ' {
                    k += 1;
                }
            }
        }
        out.push(&line[start..k]);
    }
    out
}

/// Where an instruction takes a keyword (or a line number), or, for `uradar`,
/// a building it never reads (`LStatements`).
fn keywords(instruction: &str) -> &'static [usize] {
    match instruction {
        "op" | "lookup" | "draw" | "control" | "ucontrol" | "getblock" | "setblock" | "fetch"
        | "setrule" | "message" | "cutscene" | "effect" | "status" | "playsound" | "makemarker"
        | "setmarker" => &[1],
        "query" => &[1, 2],
        "jump" | "ulocate" => &[1, 2],
        "select" => &[2],
        "radar" => &[1, 2, 3, 4],
        "uradar" => &[1, 2, 3, 4, 5],
        _ => &[],
    }
}

/// The operands of an instruction, given as tokens: what the game reads as a
/// variable or a constant, so that a name there declares a variable (DOCS
/// §5.5). A keyword doesn't: `battery` in `ulocate building battery …` is no
/// variable.
pub fn operands<T: AsRef<str> + Copy>(tokens: &[T]) -> impl Iterator<Item = T> + '_ {
    let skipped = keywords(tokens[0].as_ref());
    (1..tokens.len())
        .filter(|k| !skipped.contains(k))
        .map(|k| tokens[k])
}

/// How many operands a kind of `draw` has, up to the last that it reads: the game
/// ignores the rest, which only name variables (CODEGEN.md G16). `rotate` reads
/// its third only.
pub fn draw_operands(kind: &str) -> Option<usize> {
    Some(match kind {
        "reset" => 0,
        "col" | "stroke" => 1,
        "translate" | "scale" => 2,
        "clear" | "print" | "rotate" => 3,
        "color" | "line" | "rect" | "lineRect" => 4,
        "poly" | "linePoly" | "image" => 5,
        "triangle" => 6,
        _ => return None,
    })
}

/// A string literal of `text`. MLOG has three escapes: a backslash, a quote and
/// a newline.
pub fn quoted(text: &str) -> String {
    let escaped = text
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n");
    format!("\"{escaped}\"")
}

/// The text of a literal that [`quoted`] made.
pub fn unquoted(literal: &str) -> String {
    let mut out = String::new();
    let mut chars = literal[1..literal.len() - 1].chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '\\' => match chars.next().expect("an escaped character") {
                'n' => '\n',
                c => c,
            },
            c => c,
        });
    }
    out
}

/// A string literal with these character codes: printable ASCII as it is, the
/// rest as `\uXXXX` (`LAssembler.unescape`).
pub fn coded(codes: impl IntoIterator<Item = u16>) -> String {
    let mut out = String::from("\"");
    for n in codes {
        match u8::try_from(n) {
            Ok(c @ 32..127) if !b"\"\\{".contains(&c) => out.push(char::from(c)),
            _ => write!(out, "\\u{n:04x}").expect("written to a string"),
        }
    }
    out.push('"');
    out
}

/// The literal the game reads back as exactly `x`: an integer without a dot,
/// and never an exponent. `None` if there is none.
pub fn number(x: f64) -> Option<String> {
    if is_integer(x) && x.abs() <= EXACT_INTEGER {
        Some((x as i64).to_string())
    } else {
        spell(x)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_stay_whole() {
        assert_eq!(
            tokens(r#"print "a \"b\" c" x"#),
            ["print", r#""a \"b\" c""#, "x"]
        );
        assert_eq!(tokens("  set  x 1 "), ["set", "x", "1"]);
    }

    #[test]
    fn keywords_are_no_operands() {
        let of = |line| operands(&tokens(line)).collect::<Vec<_>>();
        assert_eq!(of("op add x y 1"), ["x", "y", "1"]);
        assert_eq!(of("jump 3 equal a b"), ["a", "b"]);
        assert_eq!(
            of("ulocate building battery true @copper x y f b"),
            ["true", "@copper", "x", "y", "f", "b"]
        );
    }

    #[test]
    fn literals_read_back() {
        for text in ["", "a b", r#"\n "\" \\"#, "two\nlines", "é"] {
            assert_eq!(unquoted(&quoted(text)), text);
        }
        assert_eq!(quoted("a\\n\n"), r#""a\\n\n""#);
        assert_eq!(
            coded([65, 0, 34, 92, 123, 0xd800]),
            r#""A\u0000\u0022\u005c\u007b\ud800""#
        );
    }

    #[test]
    fn numbers_have_no_exponent_up_to_2_63() {
        let of = |x| number(x).unwrap();
        assert_eq!(
            [of(-0.0), of(3.0), of(-1e15)],
            ["0", "3", "-1000000000000000"]
        );
        assert_eq!([of(0.5), of(1e-7)], ["0.5", "0.0000001"]);
        assert_eq!([of(9e18), of(-1e19)], ["9000000000000000000", "-1e19"]);
        assert_eq!(number(f64::INFINITY), None);
    }
}
