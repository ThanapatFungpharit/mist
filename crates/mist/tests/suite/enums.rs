//! Enums whose variants hold values, patterns, `if let` and the library's `Option` and
//! `Result` (GRAMMAR.md D32-D34, SEMANTICS.md S33-S35).

use mist::syntax::parse;

use crate::{assert_errors, assert_rejected, errors, lowered, run};

const SHAPE: &str = "enum Shape { Circle(number), Rect(number, number), Empty } ";
const LIST: &str = "enum List<T> { One(T), Two(T, T), Zero } ";

/// Programs, and what each prints. Every stage must keep that (`behavior`).
pub const PRINTED: &[(&str, &[&str])] = &[
    // Values of variants.
    (
        "enum Shape { Circle(number), Rect(number, number), Empty }
        func area(s: Shape) -> number {
            match s { Shape::Circle(r) => 3 * r * r, Shape::Rect(w, h) => w * h, Shape::Empty => 0 }
        }
        print(area(Shape::Circle(2))); print(area(Shape::Rect(3, 4))); print(area(Shape::Empty));",
        &["12", "12", "0"],
    ),
    // One that isn't known when the program is compiled.
    (
        "enum Shape { Circle(number), Rect(number, number), Empty }
        for i in 0..4 {
            let s = if i == 0 { Shape::Empty } else if i < 3 { Shape::Circle(i) } else { Shape::Rect(i, 5) };
            print(match s { Shape::Rect(w, h) => w * h, Shape::Circle(r) => r, _ => -1 });
        }",
        &["-1", "1", "2", "15"],
    ),
    // Assigned, in an array, and in a struct.
    (
        "enum Cell { Wall, Path(number) } struct Board { cells: Array<Cell, 3>, last: Cell }
        let mut b = Board { cells: [Cell::Wall, Cell::Path(1), Cell::Wall], last: Cell::Path(9) };
        b.cells[2] = Cell::Path(7); b.cells[1] = Cell::Wall;
        for c in b.cells { match c { Cell::Wall => { print(0); } Cell::Path(n) => { print(n); } } }
        if let Cell::Path(n) = b.last { print(n); }",
        &["0", "0", "7", "9"],
    ),
    // An array in a variant.
    (
        "enum Data { Many(Array<number, 3>), One(number) }
        func total(d: Data) -> number { match d { Data::Many(a) => a[0] + a[1] + a[2], Data::One(n) => n } }
        print(total(Data::Many([1, 2, 3]))); print(total(Data::One(4)));",
        &["6", "4"],
    ),
    // The first of several settles the type of the rest.
    (
        "let list = [Option::Some(1), Option::None, Option::Some(5)]; let mut total = 0;
        for x in list { if let Option::Some(n) = x { total += n; } } print(total);
        let o = if total > 5 { Option::Some(total) } else { Option::None }; print(o.unwrap_or(0));
        let p = match total { 6 => Option::Some(2), _ => Option::None }; print(p.unwrap_or(0));",
        &["6", "6", "2"],
    ),
    // What a name stands for is a copy, and each lap sees the new value.
    (
        "enum S { Many(Array<number, 2>), One(number), End } let mut s = S::Many([1, 2]);
        while true {
            match copy(&s) {
                S::Many(a) => { s = S::One(5); print(a[1]); }
                S::One(n) => { s = S::End; print(n); }
                S::End => { break; }
            }
        }",
        &["2", "5"],
    ),
    // `null` for a value.
    (
        "enum Found { Yes(Building), No } let f = Found::Yes(null);
        print(match f { Found::Yes(b) => if b == null { 1 } else { 2 }, Found::No => 3 });",
        &["1"],
    ),
    // The values are evaluated in order, and one used before it changes keeps its value.
    (
        "enum P { Two(number, number) } let mut n = 1;
        let P::Two(a, b) = P::Two(n, { n = 5; n }); print(a, \" \", b);",
        &["1 5"],
    ),
    // Methods, by reference and by value.
    (
        "enum Door { Open(number), Shut }
        impl Door {
            func width(&self) -> number { match self { Door::Open(w) => w, Door::Shut => 0 } }
            func shut(&mut self) { *self = Door::Shut; }
        }
        let mut d = Door::Open(4); print(d.width()); d.shut(); print(d.width());",
        &["4", "0"],
    ),
    // Generic, with the type from the value, the annotation, and the path.
    (
        "enum List<T> { One(T), Two(T, T), Zero }
        func size<T>(l: &List<T>) -> number { match l { List::One(_) => 1, List::Two(_, _) => 2, List::Zero => 0 } }
        let a = List::Two(1, 2); let b: List<str> = List::Zero; let c = List::<bool>::Zero; let d = List::<number>::One(1);
        print(size(&a), size(&b), size(&c), size(&d));",
        &["2001"],
    ),
    // Patterns in patterns.
    (
        "enum Op { Add(number, number), Neg(number) }
        func f(p: (Op, bool)) -> number {
            match p {
                (Op::Add(0, x), true) => x,
                (Op::Add(1..5, x), _) => 10 + x,
                (Op::Add(a, b), _) => a * b,
                (Op::Neg(x), false) => x,
                (Op::Neg(x), true) => -x,
            }
        }
        print(f((Op::Add(0, 7), true))); print(f((Op::Add(0, 7), false))); print(f((Op::Add(4, 7), false)));
        print(f((Op::Add(5, 7), true))); print(f((Op::Neg(3), true))); print(f((Op::Neg(3), false)));",
        &["7", "0", "17", "35", "-3", "3"],
    ),
    (
        "struct P { x: number, y: number } struct L { from: P, to: P }
        func f(l: L) -> number {
            match l { L { from: P { x: 0, .. }, to: P { y, .. } } => y, L { from: P { x, y: 0 }, .. } => 100 + x, L { to, .. } => to.x }
        }
        print(f(L { from: P { x: 0, y: 1 }, to: P { x: 2, y: 3 } }));
        print(f(L { from: P { x: 1, y: 0 }, to: P { x: 2, y: 3 } }));
        print(f(L { from: P { x: 1, y: 1 }, to: P { x: 2, y: 3 } }));",
        &["3", "101", "2"],
    ),
    // A name for a plain value, a constant beside it, and a guard that fails.
    (
        "const BIG = 100;
        func f(n: number) -> number { match n { BIG => 1, x if x > 10 => x * 2, x if x < 0 => -x, x => x } }
        print(f(100)); print(f(20)); print(f(-3)); print(f(5));",
        &["1", "40", "3", "5"],
    ),
    // What a name stands for doesn't change with the variable that was matched.
    (
        "let mut n = 3; let r = match n { x if { n = 8; x > 5 } => x, x => x * 10 }; print(r, \" \", n);",
        &["30 8"],
    ),
    (
        "let r = match (1, 2) { (mut a, b) => { a += b; a } }; print(r);",
        &["3"],
    ),
    // `let`.
    (
        "struct P { x: number, y: number } let P { x, y: mut z } = P { x: 1, y: 2 }; z += x; print(z);
        let ((a, b), c) = ((4, 5), 6); print(a, b, c);",
        &["3", "456"],
    ),
    (
        "func half(n: number) -> Option<number> { if n % 2 == 0 { Option::Some(n / 2) } else { Option::None } }
        func f(n: number) -> number { let Option::Some(h) = half(n) else { return -1; }; h }
        print(f(8)); print(f(3));",
        &["4", "-1"],
    ),
    // `if let` and `while let`.
    (
        "func next(n: number) -> Option<number> { if n < 3 { Option::Some(n + 1) } else { Option::None } }
        let mut n = 0;
        while let Option::Some(m) = next(n) { if m == 2 { print(\"two\"); } n = m; }
        print(n);
        let r = if let Option::Some(m) = next(n) { m } else if let Option::Some(m) = next(0) { m + 10 } else { 0 };
        print(r);
        if let 1 | 2 | 3 = n { print(\"small\"); }",
        &["two", "3", "11", "small"],
    ),
    (
        "func next(n: number) -> Option<number> { if n < 9 { Option::Some(n + 1) } else { Option::None } }
        let mut n = 0;
        outer: while let Option::Some(m) = next(n) { n = m; if m == 2 { continue; } if m == 4 { break outer; } print(m); }
        print(n);",
        &["1", "3", "4"],
    ),
    // The library.
    (
        "let a = Option::Some(4); let b: Option<number> = Option::None;
        print(a.is_some(), a.is_none(), b.is_some(), b.is_none()); print(a.unwrap_or(1)); print(b.unwrap_or(1));
        let c = Option::Some(6); print(c.unwrap());
        func parse(n: number) -> Result<number, str> { if n > 0 { Result::Ok(n) } else { Result::Err(\"low\") } }
        print(parse(2).is_ok(), parse(-2).is_err()); print(parse(-2).unwrap_or(9));
        match parse(0) { Result::Ok(n) => { print(n); } Result::Err(why) => { print(why); } }",
        &["truefalsefalsetrue", "4", "1", "6", "truetrue", "9", "low"],
    ),
    (
        "let a: Option<number> = Option::None; print(1); print(a.unwrap()); print(2);",
        &["1"],
    ),
    // A program may have its own.
    (
        "enum Option { A, B } print(match Option::B { Option::A => 1, Option::B => 2 });",
        &["2"],
    ),
    (
        "let mut v: Vec<Option<number>, 4> = Vec::new(); v.push(Option::Some(1)); v.push(Option::None);
        for o in v { print(copy(o).unwrap_or(0)); }",
        &["1", "0"],
    ),
];

#[test]
fn values_and_patterns_print_what_they_should() {
    let mut wrong = Vec::new();
    for (source, printed) in PRINTED {
        // `print` gives each of its values apart.
        let found = run(&lowered(source)).printed;
        if found.concat() != printed.concat() {
            wrong.push((source, found));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The exact errors of a program that starts with `SHAPE` and `LIST`.
#[track_caller]
fn assert_exact(source: &str, expected: &[&str]) {
    assert_eq!(
        errors(&format!("{SHAPE}{LIST}{source}")),
        expected,
        "{source}"
    );
}

#[test]
fn a_match_names_what_is_missing() {
    let s = "let s = Shape::Empty; ";
    assert_exact(
        &format!("{s}match s {{ Shape::Empty => (), Shape::Rect(0, _) => () }}"),
        &["'match' is not exhaustive: missing Shape::Circle(_), Shape::Rect(_, _)"],
    );
    assert_exact(
        "match (true, false) { (true, _) => (), (_, true) => () }",
        &["'match' is not exhaustive: missing (false, false)"],
    );
    assert_exact(
        "let l = List::One(true); match l { List::One(true) | List::Zero => (), List::Two(_, true) => () }",
        &["'match' is not exhaustive: missing List::One(false), List::Two(_, false)"],
    );
    assert_exact("match (1, 2) { (..0, _) => (), (0.., _) => () }", &[]);
    assert_exact(
        "match (1, 2) { (a, b) if a > b => () }",
        &["'match' is not exhaustive: missing _"],
    );
}

#[test]
fn an_arm_that_nothing_reaches_is_an_error() {
    let again = "unreachable arm: this pattern is already matched";
    assert_exact(
        "match (1, true) { (_, true) => (), (_, false) => (), (1, _) => () }",
        &[again],
    );
    assert_exact(
        "match (1, 2) { x => (), (1, _) => () }",
        &["unreachable arm: an earlier 'x' matches everything"],
    );
    assert_exact(
        "match 5 { x => (), 1 => () }",
        &["unreachable arm: an earlier 'x' matches everything"],
    );
}

#[test]
fn errors_in_values_and_patterns_do_not_cascade() {
    let circle = "'Shape::Circle' holds 1 value(s)";
    for (source, expected) in [
        (
            "let s = Shape::Circle; let t: Shape = s;",
            format!("{circle}: write 'Shape::Circle(…)'"),
        ),
        (
            "let s: Shape = Shape::Circle(1, 2);",
            format!("{circle}, but 2 were given"),
        ),
        (
            "let s = Shape::Empty();",
            "'Shape::Empty' holds no values: leave out the '()'".into(),
        ),
        (
            "let s = Shape::Square(1); print(s);",
            "enum 'Shape' has no function 'Square'".into(),
        ),
        (
            "match Shape::Empty { Shape::Circle => (), Shape::Rect(a, b) => print(a + b), Shape::Empty => () }",
            format!("{circle}: write 'Shape::Circle(_)'"),
        ),
        (
            "match Shape::Empty { Shape::Circle(a, b) => print(a + b), Shape::Rect(_, _) => (), Shape::Empty => () }",
            format!("{circle}, but 2 are named"),
        ),
        (
            "match Shape::Empty { Shape::Empty(a) => print(a), _ => () }",
            "'Shape::Empty' holds no values: leave out the '(…)'".into(),
        ),
        (
            "let (a, b, c) = (1, 2); print(a + b + c);",
            "a (number, number) has 2 parts, but 3 are named".into(),
        ),
    ] {
        assert_exact(source, &[&expected]);
    }
}

#[test]
fn wrong_values_and_patterns_are_errors() {
    let cases = [
        ("print(Shape::Empty);", "print"),
        ("let s = Shape::Empty; let b = s == Shape::Empty;", "Shape"),
        ("let n = number(Shape::Empty);", "Shape"),
        ("let s = Shape::Circle(1); print(s.is);", "has no fields"),
        ("let s = Shape { r: 1 };", "Shape"),
        ("const S = Shape::Circle;", "holds 1 value(s)"),
        (
            "let s = Shape::Circle(true);",
            "expected a number, found a bool",
        ),
        ("let l = List::Zero;", "T"),
        ("let l = List::Two(1, true);", "bool"),
        (
            "enum Loop { More(Loop), End }",
            "enum 'Loop' contains itself",
        ),
        (
            "enum Tree<T> { Node(Tree<T>), Leaf(T) } let t = Tree::Leaf(1);",
            "enum 'Tree",
        ),
        ("enum E { A(number), A(bool) }", "A"),
        ("enum E { New(number) } impl E { func New() { } }", "New"),
        // It moves.
        ("let s = Shape::Circle(1); let t = s; let u = s;", "moved"),
        (
            "let o = List::One([1, 2]); match o { List::One(a) => print(a[0]), _ => () } let p = o;",
            "moved",
        ),
        (
            "func f(o: &List<Array<number, 2>>) { match o { List::One(a) => print(a[0]), _ => () } }",
            "out of a reference",
        ),
        // Patterns.
        ("match 1 { a | 2 => (), _ => () }", "next to a '|'"),
        ("match (1, 2) { (a, a) => () }", "'a' names two parts"),
        ("match 1 { A => (), _ => () }", "'A' is not a pattern"),
        (
            "match (1, 2) { (true, _) => (), _ => () }",
            "this pattern is a bool, but",
        ),
        (
            "match 1 { Shape::Empty => (), _ => () }",
            "this pattern is a Shape, but",
        ),
        ("match 1 { x => { } } print(x);", "x"),
        (
            "struct P { x: number, y: number } let P { x } = P { x: 1, y: 2 };",
            "missing field(s) 'y'",
        ),
        (
            "struct P { x: number } let P { z } = P { x: 1 };",
            "has no field 'z'",
        ),
        (
            "struct P { x: number } let P { x, x: y } = P { x: 1 };",
            "named twice",
        ),
        ("let Q { x } = 1;", "unknown struct 'Q'"),
        (
            "let v: Vec<number, 2> = Vec::new(); let Vec { len, .. } = v;",
            "elements of a Vec",
        ),
        // `let`, `if let` and `while let`.
        (
            "let Shape::Circle(r) = Shape::Empty;",
            "doesn't match every value, such as Shape::Rect(_, _)",
        ),
        (
            "let Shape::Circle(r) = Shape::Empty else { print(1); };",
            "can't go on",
        ),
        (
            "let (a, b) = (1, 2) else { stop() };",
            "leave out the 'else'",
        ),
        ("if let x = 1 { print(x); }", "matches every value"),
        ("while let (a, b) = (1, 2) { }", "matches every value"),
        (
            "if let 1 = 1 { 5 }",
            "an 'if' without 'else' must have type ()",
        ),
        (
            "let Shape::Circle(r) = Shape::Empty else { print(r); stop() };",
            "r",
        ),
    ];
    let sources: Vec<(String, &str)> = cases
        .iter()
        .map(|(source, text)| (format!("{SHAPE}{LIST}{source}"), *text))
        .collect();
    let cases: Vec<(&str, &str)> = sources.iter().map(|(s, text)| (&**s, *text)).collect();
    assert_errors(&cases);
}

#[test]
fn wrong_syntax_of_enums_and_patterns_is_rejected() {
    assert_rejected(
        &[
            ("enum E { A() }", "holds none has no '()'"),
            ("enum E { A(number) = 1 }", "have no numbers"),
            ("enum E { A(number), B = 1 }", "have no numbers"),
            ("enum E<T> { A, B }", "only if its variants hold values"),
            ("match x { (a) => 1 }", "two parts"),
            ("let x = 1 else { stop() };", "a name matches every value"),
            ("if let x { }", "'='"),
        ],
        parse,
    );
}
