//! Jumps as values, patterns wherever a name is declared, lengths that take a calculation,
//! and words that are also names (GRAMMAR.md D22, D27, D33, D45, D46).

use mist::semantics::check_source;
use mist::syntax::parse;

use crate::{errors, lowered, run};

/// Programs, and what each prints.
pub const PRINTED: &[(&str, &str)] = &[
    // `return`, `break` and `continue` stand where a value does (D45).
    (
        "func f(o: Option<number>) -> number { let v = match o { Option::Some(v) => v, \
         Option::None => return -1, }; v * 2 } print(f(Option::None), f(Option::Some(4)));",
        "-18",
    ),
    (
        "let mut i = 0; loop { match i { 3 => break, _ => { i += 1; } } } print(i);",
        "3",
    ),
    (
        "for i in 0..4 { let v = match i { 1 => continue, 3 => break, _ => i }; print(v); }",
        "02",
    ),
    (
        "func f(n: number) { match n { 1 => return, _ => print(n) } print(\"!\"); } f(1); f(2);",
        "2!",
    ),
    (
        "let mut n = 0; let r = loop { n += 1; match n { 5 => break n * 2, _ => () } }; print(r);",
        "10",
    ),
    (
        "outer: for i in 0..3 { for j in 0..3 { match i + j { 3 => break outer, 1 => continue outer, _ => print(i, j) } } }",
        "0020",
    ),
    // The `;` after one may be left out before a `}`, like that of any last expression.
    (
        "func f(c: bool) -> number { if c { return 1 } 2 } let mut i = 0; \
         let r = loop { i += 1; if i > 2 { break i } }; print(f(true), f(false), r);",
        "123",
    ),
    // A `loop` that gives no value, where a type is declared.
    (
        "a: for i in 0..2 { print(i); let v: number = loop { break a; }; } print(\"end\");",
        "0end",
    ),
    (
        "func f() -> number { let v: number = loop { return 1; }; } print(f());",
        "1",
    ),
    ("print(1); let v: number = loop { stop(); };", "1"),
    // Patterns name what a loop goes over (D33).
    (
        "let ps = [(1, 2), (3, 4)]; for (a, b) in ps { print(a * b); } for i, (a, _) in ps { print(i, a); }",
        "2120113",
    ),
    (
        "struct P { x: number, y: number } let ps = [P { x: 1, y: 2 }, P { x: 3, y: 4 }]; \
         for P { x, y: h } in ps { print(x, h); } for P { mut x, .. } in ps { x += 1; print(x); }",
        "123424",
    ),
    (
        "let mut v: Vec<(number, bool), 4> = Vec::new(); v.push((1, true)); v.push((2, false)); \
         for (n, is_on) in v { print(n, is_on); } print(v.len);",
        "1true2false2",
    ),
    (
        "for _ in 0..3 { print(\"x\"); } for i, _ in [7, 8] { print(i); }",
        "xxx01",
    ),
    (
        "for ((a, b), c) in [((1, 2), 3)] { for (a, b) in [(a + b, c)] { print(a, b); } }",
        "33",
    ),
    (
        "struct C { n: number } impl C { func next(&mut self) -> Option<(number, number)> { \
         self.n += 1; if self.n > 2 { Option::None } else { Option::Some((self.n, -self.n)) } } } \
         for (a, b) in (C { n: 0 }) { print(a, b); }",
        "1-12-2",
    ),
    // And the parameters of functions and closures.
    (
        "func sum((a, b): (number, number), _: bool, c: number) -> number { a + b + c } print(sum((1, 2), true, 4));",
        "7",
    ),
    (
        "struct P { x: number, y: number } impl P { func dot(&self, P { x, y }: &P) -> number { self.x * x + self.y * y } } \
         print(P { x: 1, y: 2 }.dot(&P { x: 3, y: 4 }));",
        "11",
    ),
    (
        "func first<T>((a, _): (T, T)) -> T { a } print(first((1, 2)), first((true, false)));",
        "1true",
    ),
    (
        "func each(ps: &Array<(number, number), 2>, f: func(number, (number, number))) { for i, p in ps { f(i, copy(p)); } } \
         let mut t = 0; each(&[(1, 2), (3, 4)], |_, (a, b)| { t += a * b; }); print(t); \
         each(&[(1, 2), (3, 4)], |i, (a, _)| { print(i, a); });",
        "140113",
    ),
    (
        "func ap(f: func(number, number) -> number) -> number { f(4, 5) } print(ap(|_, _| 1), ap(|_, b| b));",
        "15",
    ),
    (
        "let add = |(a, b): (number, number)| -> number { a + b }; print(add((1, 2)));",
        "3",
    ),
    // `let _` runs what it is given.
    (
        "func f() -> number { print(\"ran\"); 1 } let _ = f(); let _: number = f();",
        "ranran",
    ),
    // A length in a type may be calculated (D27).
    (
        "const N = 2; let a: Array<number, N * 2> = [7; 4]; let b: Array<number, (N + 1) * 2 - 1> = [1; 5]; \
         print(a.len, b.len);",
        "45",
    ),
    (
        "func grown<T, const N>(a: &Array<T, N>, last: T) -> Array<T, N + 1> { let mut b: Array<T, N + 1> = [last; N + 1]; \
         for i, x in a { b[i] = x; } b } let g = grown(&grown(&[1, 2], 3), 4); print(g.len); for x in g { print(x); }",
        "41234",
    ),
    (
        "struct Grid<const W, const H> { cells: Array<number, W * H> } \
         let g: Grid<3, 1 + 1> = Grid { cells: [5; 6] }; print(g.cells.len);",
        "6",
    ),
    (
        "const N = 3; type Row<const M> = Array<number, M * 2 + N>; let r: Row<2> = [0; 7]; \
         let v: Vec<Array<number, N - 1>, N % 2 + 1> = Vec::new(); print(r.len, v.capacity());",
        "72",
    ),
    (
        "func z<const N>() -> number { N } print(z::<2 * 3>()); const N = 8; let m: Array<number, N / 4>= [1, 2]; print(m[1]);",
        "62",
    ),
    // `link`, `remote`, `expose` and `processors` are names too (D46).
    (
        "let link = 1; let mut remote = 2; remote += link; struct S { expose: number } \
         let processors = S { expose: remote }; if processors.expose == 3 { print(link, remote); }",
        "13",
    ),
    (
        "func link(remote: number) -> number { remote + 1 } let mut expose = link(1); expose = link(expose); print(expose);",
        "3",
    ),
];

#[test]
fn programs_print_what_they_should() {
    let mut wrong = Vec::new();
    for (source, printed) in PRINTED {
        let found = match check_source(source) {
            Ok((_, analysis)) if analysis.is_ok() => run(&lowered(source)).printed.concat(),
            Ok((_, analysis)) => format!("{:?}", analysis.errors),
            Err(e) => e.to_string(),
        };
        if found != *printed {
            wrong.push((source, found));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Programs that parse, and the one error of each.
#[test]
fn wrong_uses_are_one_error() {
    let cases: &[(&str, &str)] = &[
        // What follows something that never finishes (SEMANTICS.md §3.3).
        (
            "func f() -> number { let v = { return 1; }; 3 } print(f());",
            "unreachable code",
        ),
        (
            "a: for i in 0..2 { let v: number = loop { break a; }; print(v); }",
            "unreachable code",
        ),
        (
            "func f() -> number { let mut v = 1; v = return 2; v } print(f());",
            "unreachable code",
        ),
        (
            "func f() -> number { let (a, b) = { return 2; }; 3 } print(f());",
            "unreachable code",
        ),
        (
            "func f() -> number { let x = return 1; x } print(f());",
            "unreachable code",
        ),
        // A label and a variable of one name (D22).
        (
            "let mut best = 0; best: for i in 0..3 { let v = loop { break best; }; }",
            "'best' is a label and a variable: 'break (best);' gives the loop the variable's value, and \
             another name for the label makes this leave it",
        ),
        (
            "const N = 1; let v = N: loop { break N; };",
            "'N' is a label and a variable",
        ),
        (
            "outer: loop { loop { break outr; } }",
            "unknown name 'outr', and no loop around this has that label",
        ),
        // A parameter without a name.
        (
            "func f((a, b): (number, number), n: number) { print(a, b, n); } f(n: 1);",
            "'f' also needs '_'",
        ),
        (
            "let f = |(a, b)| a + b;",
            "nothing here says what '_' is: write its type, as in '|_: number|'",
        ),
        // Patterns that don't match all there is.
        (
            "for Option::Some(x) in [Option::Some(1)] { print(x); }",
            "this pattern doesn't match every value, such as Option::None: name the value, and take it \
             apart with 'if let' or 'match'",
        ),
        (
            "func f(Option::Some(x): Option<number>) { print(x); } f(Option::None);",
            "this pattern doesn't match every value, such as Option::None: name the value",
        ),
        ("for (a, b) in 0..3 { print(a); }", "number"),
        // Lengths.
        (
            "const N = 3; let a: Array<number, N / 2> = [0; 1];",
            "an array length must be a whole number of at least 1",
        ),
        (
            "const N = 3; let a: Array<number, N - 3> = [0; 1];",
            "a whole number of at least 1",
        ),
        (
            "let a: Array<number, M + 1> = [0; 1];",
            "'M' isn't a constant",
        ),
        (
            "let n = 2; let a: Array<number, n + 1> = [0; 3];",
            "'n' isn't a constant",
        ),
        (
            "struct B<T> { x: T } let a: B<1 + 1> = B { x: 1 };",
            "'T' is a type, not a number",
        ),
        (
            "func f<const N>(a: &Array<number, N + 1>) -> number { N } print(f(&[1, 2]));",
            "nothing here says what 'N' of 'f' stands for",
        ),
    ];
    let mut wrong = Vec::new();
    for (source, part) in cases {
        let found = match check_source(source) {
            Ok((_, analysis)) => analysis.errors.into_iter().map(|e| e.message).collect(),
            Err(e) => vec![format!("syntax: {}", e.message), String::new()],
        };
        if found.len() != 1 || !found[0].contains(part) {
            wrong.push((source, found));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// `break name;` with a label is no question in a loop that has no value, or with one.
#[test]
fn a_label_with_the_name_of_a_variable_is_fine_where_nothing_else_fits() {
    for source in [
        "let row = 1; row: for i in 0..3 { for j in 0..3 { break row; } }",
        "let row = 1; row: for i in 0..3 { loop { continue row; } }",
        "let row = 1; let v = row: loop { loop { break row 5; } }; print(v);",
        "let row = 1; let v = row: loop { break (row); }; print(v);",
    ] {
        assert_eq!(errors(source), Vec::<String>::new(), "{source}");
    }
}

/// What other languages have, and mistakes that would read as something else: each error
/// says what to write.
#[test]
fn syntax_errors_say_what_to_write() {
    let cases: &[(&str, &str)] = &[
        (
            "let mut x = 0; match x { 0 => x = 2, _ => () }",
            "an assignment is a statement, not a value: put it in a block, as in '{ x = 2; }'",
        ),
        (
            "let mut x = 0; match x { 0 => x += 2, _ => () }",
            "an assignment is a statement, not a value",
        ),
        (
            "let o = Option::Some(3); if let Option::Some(x) = o and x > 1 { print(x); }",
            "nothing can follow the value of an 'if let' or a 'while let' with 'and': nest an 'if' in the block",
        ),
        (
            "let t = (1, 2); while let (1, x) = t and x > 1 { print(x); }",
            "nothing can follow the value",
        ),
        (
            "let a = true; print(a == not a);",
            "'not' takes in all of a comparison: put parentheses around it, as in 'a == (not b)', or write '!'",
        ),
        (
            "let i = 0; do { i += 1; } while (i < 3);",
            "Mist has no 'do': use 'repeat { … } until c', which stops when 'c' is true",
        ),
        (
            "let a = 4; let b = 2; print(f\"{a // b}\");",
            "'//' starts a comment: to divide and round down, use 'div_floor(a, b)'",
        ),
        ("pub func f() {}", "Mist has no 'pub': write 'export'"),
        (
            "pub struct P { x: number }",
            "Mist has no 'pub': write 'export'",
        ),
        (
            "use lib::shapes;",
            "Mist has no 'use': write 'import lib/shapes;'",
        ),
        (
            "let a = 1; switch a { _ => () }",
            "Mist has no 'switch': use 'match'",
        ),
        (
            "let a = 1; switch (a) { _ => () }",
            "Mist has no 'switch': use 'match'",
        ),
        ("# hello\nprint(1);", "a comment starts with '//', not '#'"),
        (
            "func f(): number { 1 }",
            "the type of a result follows '->', not ':'",
        ),
        (
            "let mut (a, b) = (1, 2);",
            "'mut' goes before each name that changes, as in 'let (mut a, b) = …'",
        ),
        ("export link a = message1;", "found 'link'"),
        (
            "func f() { link a = message1; }",
            "'link' starts a declaration",
        ),
        (
            "func f() { processors { logic: 2 } }",
            "'processors' starts a declaration",
        ),
        ("if return { }", "expected an expression, found 'return'"),
        (
            "let x = 1 + return 2;",
            "expected an expression, found 'return'",
        ),
    ];
    let mut wrong = Vec::new();
    for (source, part) in cases {
        let found = parse(source).map(|_| ()).map_err(|e| e.message);
        if !found.as_ref().is_err_and(|m| m.contains(part)) {
            wrong.push((source, found));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Words that mean something in one place only are still names (D46).
#[test]
fn words_of_other_languages_are_names() {
    for source in [
        "func do(x: number) -> number { x } print(do(1));",
        "let use = 1; let pub = use; let switch = pub; print(switch);",
        "func switch(x: number) {} switch(1); { print(1); }",
    ] {
        assert_eq!(errors(source), Vec::<String>::new(), "{source}");
    }
}

/// Every syntax error of a file is reported, not only the first (SEMANTICS.md S15).
#[test]
fn syntax_errors_are_all_reported() {
    let found = |source: &str| -> Vec<String> {
        let errors = mist::syntax::syntax_errors(source);
        errors.iter().map(ToString::to_string).collect()
    };
    assert_eq!(found("let a = 1; print(a);"), Vec::<String>::new());
    assert_eq!(
        found("let a = ;\nlet b = 1 +;\nprint(a);\nprint(a b);"),
        [
            "1:9: expected an expression, found ';'",
            "2:12: expected an expression, found ';'",
            "4:9: expected ')' to close the argument list, found 'b'",
        ]
    );
    // A missing `;` is one error, and hides nothing after it.
    assert_eq!(
        found("let a = 1\nlet b = 2\nlet c = 3;\nlet d = [];\n"),
        [
            "2:1: expected ';' after the statement, found 'let'",
            "3:1: expected ';' after the statement, found 'let'",
            "4:10: an array literal needs at least one element",
        ]
    );
    assert_eq!(found("func f() { let a = 1;\n").len(), 1);
    assert_eq!(
        found("struct P { x: number; y: number }\nlet p = P { x = 1 };").len(),
        2
    );
    // One for a line: the second often comes of the first.
    assert_eq!(found("let a = ; let b = ;\nlet c = ;\n").len(), 2);
    // What is in the block of something unknown is no error of its own.
    for one in [
        "let a = 1;\nswitch a { 1 => print(1), _ => print(2) }\nprint(a);",
        "do { print(1); } while true;\nprint(2);",
        "class P { x: number, y: number }\nprint(1);",
        "struct { x: number, y: number }\nprint(1);",
        "struct P { x: number } impl P { fn a(&self) -> number { 1 } }\nprint(1);",
        "pub func f() { print(1); }\nf();",
        "func f(): number { return 1; }\nprint(f());",
        "let a: Array<number, 2 +> = [1; 2];\nprint(1);",
        "func f() { let a: Array<number, 2 ** 3> = [1; 8]; }\nf();",
        "let a: Array<, 2> = [1; 2];\nprint(1);",
    ] {
        assert_eq!(found(one).len(), 1, "{one}: {:#?}", found(one));
    }
}

/// One token missing is one mistake, and mostly one error.
#[test]
fn a_missing_token_is_mostly_one_error() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let (mut wrong, mut several) = (0, Vec::new());
    for name in ["01_formation", "05_drone_mining", "08_primes", "09_tour"] {
        let source = std::fs::read_to_string(folder.join(format!("{name}.mist"))).unwrap();
        let chars: Vec<char> = source.chars().collect();
        let tokens = mist::syntax::tokenize(&source).unwrap();
        for t in tokens.iter().filter(|t| t.span.start < t.span.end) {
            let mut text = chars.clone();
            text[t.span.start..t.span.end].fill(' ');
            let errors = mist::syntax::syntax_errors(&text.iter().collect::<String>());
            wrong += usize::from(!errors.is_empty());
            if errors.len() > 1 {
                let all: Vec<String> = errors.iter().map(ToString::to_string).collect();
                several.push(format!("{name} without {t} at {}: {all:#?}", t.span));
            }
        }
    }
    let few = several.len() * 100 < wrong;
    assert!(few, "{} of {wrong}\n{}", several.len(), several.join("\n"));
}
