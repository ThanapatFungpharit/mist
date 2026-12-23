//! Long chains (GRAMMAR.md D16): left-associative operators, such as
//! `x + x + … + x`, and postfix links, such as `a.f.f.….v` or `x[0][0]…`.
//!
//! A chain is one nesting level however long it is, so the parser accepts any
//! length, and nothing after it may recurse down one.

use mist::semantics::check_source;
use mist::syntax::{parse, printer};

const LENGTHS: [usize; 3] = [300, 3_000, 30_000];
/// For programs that take time quadratic in the length to write out.
const SHORTER: [usize; 2] = [300, 3_000];

/// A message and where it starts and ends.
type Found = (String, usize, usize);

fn errors(source: &str) -> Vec<Found> {
    let (_, result) = check_source(source).unwrap();
    result
        .errors
        .into_iter()
        .map(|e| (e.message, e.span.start, e.span.end))
        .collect()
}

fn found(message: &str, start: usize, end: usize) -> Found {
    (message.to_owned(), start, end)
}

pub fn chain(n: usize, op: &str, term: &str) -> String {
    vec![term; n].join(&format!(" {op} "))
}

/// Structs `S0` … `Sn`, each the field `f` of the one before; the last holds
/// `v: number`.
pub fn structs(n: usize) -> String {
    let mut text = String::new();
    for i in 0..n {
        text += &format!("struct S{i} {{ f: S{} }}\n", i + 1);
    }
    text + &format!("struct S{n} {{ v: number }}\n")
}

/// `structs(n)` and a mutable `a0: S0`, built from the inside out.
pub fn nested(n: usize, value: &str) -> String {
    let mut text = structs(n) + &format!("let a{n} = S{n} {{ v: {value} }};\n");
    for i in (0..n).rev() {
        text += &format!("let mut a{i} = S{i} {{ f: a{} }};\n", i + 1);
    }
    text
}

#[test]
fn every_operand_is_reported() {
    // At its own span, with no cascade (S15).
    for n in LENGTHS {
        let stride = "true + ".len();
        let expected: Vec<Found> = (0..n)
            .map(|k| {
                let start = 6 + k * stride;
                found("'+' needs numbers, found a bool", start, start + 4)
            })
            .collect();
        assert_eq!(
            errors(&format!("print({});", chain(n, "+", "true"))),
            expected
        );
        let expected: Vec<Found> = (0..n)
            .map(|k| found("'and' needs bools, found a number", 17 + k * 6, 18 + k * 6))
            .collect();
        assert_eq!(
            errors(&format!("let x = 3;\nprint({});", chain(n, "and", "x"))),
            expected
        );
    }
}

#[test]
fn a_range_in_a_chain() {
    for n in LENGTHS {
        let (sum, difference) = (chain(n, "+", "x"), chain(n, "-", "x"));
        let source = format!("let x = 3;\nprint({sum}..{difference});");
        assert_eq!(
            errors(&source),
            [found(
                "'..' is only allowed in a 'for' header",
                17,
                source.len() - 2
            )]
        );
        let source = format!("let x = 3;\nfor i in {difference}..{sum} do {{ print(i); }}");
        assert_eq!(errors(&source), []);
    }
}

#[test]
fn the_flow_through_a_chain() {
    // Initialization (S10): only the first read is reported, and an
    // assignment in an `and` operand might not run.
    for n in LENGTHS {
        let source = format!("let x: number;\nprint({});", chain(n, "+", "x"));
        assert_eq!(
            errors(&source),
            [found("variable 'x' is used before it is assigned", 21, 22)]
        );
        let source = format!(
            "let x: number;\nlet b = @time > 3;\nprint(b and {{ x = 1; true }} and {} and x > 0);",
            chain(n, "and", "b")
        );
        let end = source.len() - " > 0);".len();
        assert_eq!(
            errors(&source),
            [found("variable 'x' may be unassigned here", end - 1, end)]
        );
    }
}

#[test]
fn the_first_link_that_fails_is_reported() {
    // And none above it (S15).
    for n in LENGTHS {
        let read = |links: &str| errors(&format!("let x = 3;\nprint(x{});", links.repeat(n)));
        assert_eq!(read(".a"), [found("a number has no fields", 17, 20)]);
        assert_eq!(read("[0]"), [found("cannot index a number", 17, 21)]);
        assert_eq!(
            read(".m()"),
            [found("only named functions can be called", 17, 20)]
        );
        // But every index is checked, at its own span.
        let mut expected = vec![found("cannot index a number", 19, 32)];
        expected.extend((0..n).map(|k| {
            found(
                "an index must be a number, found a bool",
                21 + 6 * k,
                25 + 6 * k,
            )
        }));
        let source = format!("let x = [1];\nprint(x{});", "[true]".repeat(n));
        assert_eq!(errors(&source), expected);
    }
}

#[test]
fn a_place_at_the_end_of_a_chain() {
    for n in SHORTER {
        let v = ".f".repeat(n) + ".v";
        let structs = nested(n, "@time");
        for (rest, base, message) in [
            (
                format!("func copy(s: S0) -> S0 {{ return s; }}\ncopy(a0){v} = 1;"),
                "copy(a0)",
                "cannot assign to a part of a temporary value",
            ),
            (
                format!("func set(s: &S0) {{ s{v} = 1; }}"),
                "s",
                "cannot write through a shared reference '&'; the parameter must be '&mut'",
            ),
            (
                format!("let b = a0;\nb{v} += 1;"),
                "b",
                "cannot assign to immutable variable 'b' (declare it with 'let mut')",
            ),
        ] {
            let source = format!("{structs}{rest}");
            let start = source.rfind(&format!("{base}.f")).unwrap();
            let end = start + base.len() + v.len();
            assert_eq!(errors(&source), [found(message, start, end)]);
        }
    }
}

#[test]
fn moves_and_reads_through_a_chain() {
    // A struct can't be moved out of a field however deep (S12), and a chain
    // on an unassigned variable reads it (S10).
    for n in SHORTER {
        let fields = ".f".repeat(n);
        let source = nested(n, "@time") + &format!("let s = a0{fields};");
        let start = source.rfind("a0").unwrap();
        assert_eq!(
            errors(&source),
            [found(
                "cannot move a field out of a struct; pass it by reference instead",
                start,
                start + 2 + 2 * n
            )]
        );
        let source = structs(n) + &format!("let a: S0;\nprint(a{fields}.v);");
        let start = source.rfind("a.f").unwrap();
        assert_eq!(
            errors(&source),
            [found(
                "variable 'a' is used before it is assigned",
                start,
                start + 1
            )]
        );
    }
}

#[test]
fn long_struct_cycles() {
    // Each cycle is reported once, at its first struct, and a long chain of
    // structs leading into a cycle reports nothing more.
    for n in SHORTER {
        let lines: Vec<String> = (0..n)
            .map(|i| format!("struct S{i} {{ f: S{} }}", (i + 1) % n))
            .collect();
        let cycle: Vec<String> = (0..n).chain([0]).map(|i| format!("S{i}")).collect();
        let message = format!("struct 'S0' contains itself ({})", cycle.join(" -> "));
        assert_eq!(
            errors(&lines.join("\n")),
            [found(&message, 0, lines[0].len())]
        );
        let source = structs(n).replace("{ v: number }", "{ c: C0 }")
            + "struct C0 { d: C1 }\nstruct C1 { d: C0 }";
        let start = source.find("struct C0").unwrap();
        assert_eq!(
            errors(&source),
            [found(
                "struct 'C0' contains itself (C0 -> C1 -> C0)",
                start,
                start + 19
            )]
        );
    }
}

#[test]
fn printed_chains() {
    let printed = |source: String| printer::program(&parse(&source).unwrap());
    for n in LENGTHS {
        let m = n - 1;
        assert_eq!(
            printed(format!("x{};", " + x".repeat(m))),
            format!("(expr {}x{})", "(+ ".repeat(m), " x)".repeat(m))
        );
        assert_eq!(
            printed(format!("a{};", ".b[0].c()".repeat(n))),
            format!(
                "(expr {}a{})",
                "(call (. (index (. ".repeat(n),
                " b) 0) c))".repeat(n)
            )
        );
        assert_eq!(
            printed(format!("f(1){};", "(x - 1)".repeat(n))),
            format!(
                "(expr {}f 1){})",
                "(call ".repeat(n + 1),
                " (- x 1))".repeat(n)
            )
        );
    }
}
