//! Long chains (GRAMMAR.md D16): left-associative operators, such as
//! `x + x + … + x`, and postfix links, such as `a.f.f.….v` or `x[0][0]…`.
//!
//! A chain is one nesting level however long it is, so the parser accepts any
//! length, and nothing after it may recurse down one.

use mist::analysis::dispatch::Dispatches;
use mist::analysis::dominators::Dominators;
use mist::analysis::frequency::BlockFrequencies;
use mist::analysis::ranges::integral_values;
use mist::content::Content;
use mist::opt::tabulate;
use mist::semantics::check_source;
use mist::storage::{self, select_storage};
use mist::syntax::parser::MAX_EXPRESSION_DEPTH;
use mist::syntax::{parse, printer};
use mist::{CompileError, Options, compile_program};
use mist_vm::{Ending, interpret, interpreter};

use crate::codegen::emulated;
use crate::{in_time, lowered};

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
        let found = errors(&source);
        assert!(found[0].0.contains("Range"), "{found:#?}");
        let source = format!("let x = 3;\nfor i in {difference}..{sum} {{ print(i); }}");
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
        assert_eq!(read(".m()"), [found("a number has no method 'm'", 17, 20)]);
        // But every index is checked, at its own span.
        let mut expected = vec![found("cannot index a number", 19, 32)];
        expected.extend((0..n).map(|k| {
            found(
                "an index must be a number, content or a variant, found a bool",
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
                format!("func same(s: S0) -> S0 {{ return s; }}\nsame(a0){v} = 1;"),
                "same(a0)",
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

const METHODS: &str = "struct P { x: number }\nimpl P { func f(self) -> P { self } func add(&self, o: P) -> P { P { x: self.x + o.x } } }\nlet p = P { x: 1 };\n";

/// Method calls in a chain nest, as each works on the one before it.
#[test]
fn method_chains_are_bounded() {
    let limit = MAX_EXPRESSION_DEPTH;
    let too_many = |source: &str| {
        let errors = errors(source);
        let is_that = |(message, ..): &Found| message.starts_with("too many method calls");
        assert!(
            errors.len() <= 1 && errors.iter().all(is_that),
            "{errors:?}"
        );
        !errors.is_empty()
    };
    let chain = |n: usize| format!("{METHODS}print(p{}.x);", ".f()".repeat(n));
    assert!(!too_many(&chain(limit)));
    for n in [limit + 1, 30_000] {
        assert!(too_many(&chain(n)));
    }
    // Those in the arguments of a call are deeper than it, inside all that
    // comes after it.
    let nested = |n: usize| {
        let calls = ".f()".repeat(n);
        format!("{METHODS}print(p.add(P {{ x: 2 }}{calls}){calls}.x);")
    };
    assert!(!too_many(&nested(63)));
    assert!(too_many(&nested(64)));
    // With the deepest nesting of the parser too, the later passes keep within
    // a thread's stack.
    let depth = limit - 2;
    let source = format!(
        "{METHODS}print({}p{}.x{});",
        "(".repeat(depth),
        ".f()".repeat(limit),
        " + 1)".repeat(depth)
    );
    assert!(!too_many(&source));
    assert_eq!(compiled(&source), (depth + 1).to_string());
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

// What long chains print, on the reference interpreter, unoptimized.

#[track_caller]
fn assert_prints(source: &str, printed: &[impl AsRef<str>]) {
    let options = interpreter::Options {
        steps: 1_000_000,
        ..Default::default()
    };
    let result = interpret(&lowered(source), &options);
    assert_eq!(result.ending, Ending::End);
    let printed: Vec<&str> = printed.iter().map(AsRef::as_ref).collect();
    assert_eq!(result.printed, printed);
}

#[test]
fn arithmetic_chains_run() {
    for n in LENGTHS {
        let source = format!(
            "let x = 3;\nprint({});\nprint(x{});",
            chain(n, "+", "x"),
            " - 1".repeat(n)
        );
        let left = 3 - n as i64;
        assert_prints(&source, &[(3 * n).to_string(), left.to_string()]);
        // Mixed precedence: a `+` chain whose operands are `*`.
        let source = format!(
            "let x = 3;\nprint({});\nprint(1{});",
            chain(n, "+", "x * 2"),
            " + x - 2".repeat(n / 2)
        );
        assert_prints(&source, &[(6 * n).to_string(), (1 + n / 2).to_string()]);
    }
}

#[test]
fn logical_chains_run() {
    // As values, as an `if` condition, and with `and` under `or`: `t or f and
    // t and …` is `t or (f and t and …)`, and `f and t or f or …` is
    // `((f and t) or f) or …`.
    for n in SHORTER {
        let and = chain(n, "and", "t");
        let source = format!(
            "let t = @time >= 0;\nlet f = not t;\nprint({and});\nprint({} or t);\n\
             if {and} and f {{ print(1); }} else {{ print(2); }}\n\
             print(f or f and {and});\nprint(f and t{});",
            chain(n - 1, "or", "f"),
            " or f".repeat(n)
        );
        assert_prints(&source, &["true", "true", "2", "false", "false"]);
    }
}

#[test]
fn chains_run_left_to_right() {
    // And `and` stops at the first false operand.
    for n in SHORTER {
        let terms: Vec<String> = (1..=n).map(|k| format!("{{ print({k}); {k} }}")).collect();
        let source = format!(
            "print({});\nlet t = @time >= 0;\nlet mut k = 0;\nprint(t{});\nprint(k);",
            terms.join(" + "),
            " and { k += 1; k < 7 }".repeat(n)
        );
        let mut printed: Vec<String> = (1..=n).map(|k| k.to_string()).collect();
        printed.extend([(n * (n + 1) / 2).to_string(), "false".into(), "7".into()]);
        assert_prints(&source, &printed);
    }
}

#[test]
fn a_chain_that_never_finishes() {
    // An operand that returns: the operands after it are never lowered as
    // running code.
    for n in LENGTHS {
        let x = chain(n, "+", "x");
        let source = format!(
            "func f(x: number) -> number {{\n  return {x} + {{ return 1; }} + {x};\n}}\nprint(f(2));"
        );
        assert_prints(&source, &["1"]);
    }
}

#[test]
fn long_block_chains_run() {
    // Not a chain in the source, but the same chain of blocks: `x` is read
    // back through every `if` before the `print`.
    for n in SHORTER {
        let source = format!(
            "let t = @time >= 0;\nlet mut x = 1;\nlet y = 2;\n{}print(x);\nprint(y);",
            "if t { x += 1; }\n".repeat(n)
        );
        assert_prints(&source, &[(n + 1).to_string(), "2".into()]);
    }
}

#[test]
fn field_chains_run() {
    // Read, assign, compound-assign and borrow through the chain, directly
    // and through references.
    for n in SHORTER {
        let fs = ".f".repeat(n);
        let v = format!("a0{fs}.v");
        let source = nested(n, "2")
            + &format!(
                "print({v});\n{v} = 10;\nprint({v});\n{v} += 5;\nprint({v});\n\
                 func bump(x: &mut number) {{ *x += 100; }}\n\
                 bump(&mut {v});\nprint({v});\n\
                 func get(s: &S0) -> number {{ return s{fs}.v; }}\n\
                 print(get(&a0));\n\
                 func double(s: &mut S0) {{ s{fs}.v *= 2; }}\n\
                 double(&mut a0);\nprint({v});"
            );
        assert_prints(&source, &["2", "10", "15", "115", "115", "230"]);
    }
}

/// Indices at both ends of a field chain, one of them computed at run time,
/// and a field halfway down.
fn mixed_postfix_chain(n: usize) -> String {
    let half = n / 2;
    let mut source = String::new();
    for i in 0..n {
        let g = if i == half { ", g: number" } else { "" };
        source += &format!("struct S{i} {{ f: S{}{g} }}\n", i + 1);
    }
    source += &format!("struct S{n} {{ v: number, w: Array<number, 3> }}\n");
    for (name, v, w) in [("a", "@time", "[1, 2, 3]"), ("c", "5", "[4, 5, 6]")] {
        source += &format!("let {name}{n} = S{n} {{ v: {v}, w: {w} }};\n");
        for i in (0..n).rev() {
            let g = if i == half {
                format!(", g: {i}")
            } else {
                String::new()
            };
            source += &format!("let {name}{i} = S{i} {{ f: {name}{}{g} }};\n", i + 1);
        }
    }
    let (fs, halfway) = (".f".repeat(n), ".f".repeat(half));
    source
        + &format!(
            "let mut arr = [a0, c0];\nprint(arr[1]{fs}.v);\narr[1]{fs}.w[2] += 10;\n\
             print(arr[1]{fs}.w[2]);\nprint(arr[0]{fs}.w[2]);\nprint(arr[1]{halfway}.g);\n\
             func bump(x: &mut number) {{ *x += 100; }}\n\
             bump(&mut arr[0]{fs}.v);\nprint(arr[0]{fs}.v);\n\
             let i = floor(@time % 2);\nprint(arr[i]{fs}.w[i]);"
        )
}

#[test]
fn mixed_postfix_chains_run() {
    for n in SHORTER {
        let half = (n / 2).to_string();
        let printed = ["5", "16", "3", &half, "101", "5"];
        assert_prints(&mixed_postfix_chain(n), &printed);
    }
}

// The whole compiler, checked in the emulator, where `@time` is 1.

/// What the compiled program prints.
fn compiled(source: &str) -> String {
    let compiled = compile_program(source, &Options::default()).unwrap();
    emulated(&compiled.program, compiled.output, 1).printed()
}

/// With `@time` nothing folds and the program grows with the chain: past the limit
/// is an error, not a crash.
#[test]
fn arithmetic_chains_compile() {
    let source = |x: &str, n: usize| {
        let subtracted = " - 1".repeat(n);
        format!(
            "let x = {x};\nprint({});\nprint(x{subtracted});",
            chain(n, "+", "x")
        )
    };
    for n in [300, 1_000, 5_000] {
        assert_eq!(
            compiled(&source("3", n)),
            format!("{}{}", 3 * n, 3 - n as i64)
        );
    }
    assert_eq!(compiled(&source("@time", 300)), "300-299");
    let error = compile_program(&source("@time", 1_000), &Options::default());
    assert!(matches!(error, Err(CompileError::Codegen(_))));
}

#[test]
fn field_chains_compile() {
    for n in [300, 1_000] {
        let v = format!("a0{}.v", ".f".repeat(n));
        let source = nested(n, "@time") + &format!("print({v});\n{v} += 5;\nprint({v});");
        assert_eq!(compiled(&source), "16");
    }
}

/// Threading a long `and` or `or` chain moves an edge per term: rebuilding the
/// dominator tree for each is quadratic in a chain's join, and took minutes
/// (OPTIMIZE.md O9). MLOG prints a bool as 1 or 0; both conditions are false.
#[test]
fn long_logical_chains_compile() {
    for (op, term, printed) in [("and", "t", "12"), ("or", "f", "02")] {
        let terms = chain(3_000, op, term);
        let source = format!(
            "let t = @time >= 0;\nlet f = not t;\nprint({terms});\n\
             if {terms} {op} f {{ print(1); }} else {{ print(2); }}"
        );
        assert_eq!(compiled(&source), printed);
    }
}

/// How often lines run (CODEGEN.md G11), what a string can replace (OPTIMIZE.md O15) and
/// where a dispatch starts (G4) are looked for at every test of a chain. Each took time for
/// the square of its length.
#[test]
fn long_chains_of_tests_are_analyzed_soon() {
    let tests: Vec<String> = (0..6_000).map(|n| format!("x != {n}")).collect();
    let mut program = lowered(&format!(
        "let x = @links;\nif {} {{ print(x); }}",
        tests.join(" and ")
    ));
    select_storage(&mut program, &storage::Options::default()).unwrap();
    in_time(4, move || {
        let weights = [BlockFrequencies::new(&program.main).runs];
        assert!(!tabulate(&mut program, &weights));
        let dispatches = Dispatches {
            f: &program.main,
            predecessors: &program.main.predecessors(),
            integral: &integral_values(&program.main),
            enums: &program.enums,
            content: &Content::default(),
        };
        // No string holds more than the last 512.
        let found = dispatches.all(&Dominators::new(&program.main).rpo);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].table.len(), 512);
    });
}
