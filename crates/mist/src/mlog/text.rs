//! MLOG as text: the tokens of a line, and which of them the game reads as
//! variables.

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
                while bytes[k] != b'"' {
                    k += if bytes[k] == b'\\' { 2 } else { 1 };
                }
                k += 1;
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
        "op" | "lookup" | "draw" | "control" | "ucontrol" => &[1],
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

/// How many operands a kind of `draw` reads: the game ignores the rest, which
/// only name variables (CODEGEN.md G16).
pub fn draw_operands(kind: &str) -> Option<usize> {
    Some(match kind {
        "reset" => 0,
        "col" | "stroke" | "rotate" => 1,
        "translate" | "scale" => 2,
        "clear" | "print" => 3,
        "color" | "line" | "rect" | "lineRect" => 4,
        "poly" | "linePoly" | "image" => 5,
        "triangle" => 6,
        _ => return None,
    })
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
}
