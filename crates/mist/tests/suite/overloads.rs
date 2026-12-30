//! Versions of a type's functions, the symbols of operators, how a value is printed and the
//! library's modules (GRAMMAR.md D48, D49, SEMANTICS.md S52 to S54).

use mist::semantics::check_files;
use mist::source::{Diagnostic, File, Sources};
use mist::syntax::parser::MODULES;
use mist::{CompileError, Options, compile_files};
use mist_vm::{Emulator, check, interpret, interpreter};

use crate::assert_each;

/// A program with the modules that these tests have.
fn sources(main: &str) -> Sources {
    Sources::with(File::new("main.mist", main), |module| {
        let text = match module {
            "point" => {
                "export struct P { x: number, y: number } \
                 impl P { func new(x: number, y: number) -> P { P { x, y } } func side(&self) -> str { \"own\" } operator *(&self, by: number) -> P { P { x: self.x * by, y: self.y * by } } operator +(&self, o: &P) -> P { P { x: self.x + o.x, y: self.y + o.y } } overload operator *(by: number, p: &P) -> P { p * by } } \
                 impl Unit { overload func move(self, to: &P) { self.move(to.x, to.y); } func hop(self) { self.move(9, 9); } } \
                 impl number { func twice(self) -> number { self * 2 } }"
            }
            "first" => {
                "import point; export func made() -> str { point::P::new(1, 1).name(1) } \
                 impl point::P { func name(&self, n: number) -> str { \"first\" } overload func side(&self) -> str { \"first\" } }"
            }
            "second" => {
                "import point; import first; \
                 impl point::P { overload func name(&self, n: number) -> str { \"second\" } overload func name(&self, s: str) -> str { self.name(1) } }"
            }
            "third" => {
                "import point; impl point::P { overload func side(&self) -> str { \"third\" } }"
            }
            "traits" => {
                "import point; export trait Named { func title(&self) -> str; } \
                 impl Named for point::P { func title(&self) -> str { \"a point\" } }"
            }
            "shapes" => "import point; export func corner() -> point::P { point::P::new(3, 4) }",
            "patrol" => "import point; export func go(u: Unit) { u.move(&point::P::new(3, 4)); }",
            _ => return Err(format!("no module '{module}'")),
        };
        Ok(File::new(format!("{module}.mist"), text))
    })
}

/// What a program prints, by the reference interpreter and by its MLOG.
fn printed(main: &str) -> String {
    let (program, analysis) = check_files(&mut sources(main)).unwrap();
    assert!(analysis.is_ok(), "{main}: {:?}", analysis.errors);
    let lowered = mist::ir::lower(&program, &analysis, false);
    let reference = interpret(&lowered, &interpreter::Options::default());
    let reference = reference.printed.concat();
    let compiled = compile_files(&mut sources(main), &Options::default()).unwrap();
    let options = check::options(&compiled.program, &compiled.output);
    let run = Emulator::new(&compiled.output.text, options)
        .unwrap()
        .run(100_000, 1);
    assert_eq!(run.unwrap().printed.concat(), reference, "{main}");
    reference
}

fn mlog(main: &str) -> String {
    let compiled = compile_files(&mut sources(main), &Options::default());
    compiled
        .unwrap_or_else(|e| panic!("{main}: {e}"))
        .output
        .text
}

/// The messages of a program with mistakes, which are all in its own file.
fn errors(main: &str) -> Vec<String> {
    let mut sources = sources(main);
    let errors: Vec<Diagnostic> = match compile_files(&mut sources, &Options::default()) {
        Err(CompileError::Source(errors) | CompileError::Syntax(errors)) => errors,
        Err(e) => panic!("{main}: {e}"),
        Ok(_) => Vec::new(),
    };
    assert!(
        errors.iter().all(|e| e.span.file == 0),
        "{main}: {errors:?}"
    );
    errors.into_iter().map(|e| e.message).collect()
}

#[track_caller]
fn assert_all_errors(cases: &[(&str, &[&str])]) {
    let mut wrong = Vec::new();
    for (source, expected) in cases {
        let found = errors(source);
        if found != *expected {
            wrong.push((source, found));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// S52: a call takes the topmost version that takes its arguments.
#[test]
fn a_call_takes_the_version_that_fits() {
    let cases: &[(&str, &str)] = &[
        (
            "struct S { x: number } impl S { func f(&self, a: number) -> str { \"one\" } \
             overload func f(&self, a: str) -> str { \"text\" } \
             overload func f(&self, a: number, b: number = 2) -> str { \"two\" } \
             overload func f<T>(&self, a: &Array<T, 2>) -> str { \"array\" } \
             overload func f(&self, g: func(number) -> number) -> str { \"function\" } } \
             let s = S { x: 1 }; \
             print(s.f(1), \" \", s.f(\"a\"), \" \", s.f(1, 3), \" \", s.f(&[1, 2]), \" \", s.f(|x| x + 1), \" \", s.f(a: 5), \" \", s.f(a: 5, b: 6));",
            "two text two array function two two",
        ),
        // `null` goes to the topmost that takes one.
        (
            "struct S { x: number } impl S { func f(&self, a: Building) -> str { \"building\" } \
             overload func f(&self, a: number) -> str { \"number\" } overload func f(&self, a: Unit) -> str { \"unit\" } } \
             let s = S { x: 1 }; print(s.f(null), \" \", s.f(3));",
            "unit number",
        ),
        // In a type with parameters, one without `self`, and one for numbers.
        (
            "struct Box<T> { value: T } impl Box<T> { func new(x: T) -> Self { Self { value: x } } \
             overload func new(x: T, y: T) -> Self { Self::new(y) } \
             func put(&mut self, x: T) -> str { self.value = x; \"one\" } \
             overload func put(&mut self, x: T, y: T) -> str { self.value = y; \"two\" } \
             overload func put<U>(&mut self, x: T, y: &Array<U, 2>) -> str { self.value = x; \"array\" } } \
             let mut b = Box::new(1, 7); print(b.value, b.put(2), b.value, b.put(3, 4), b.value, b.put(5, &[true, false]), b.value);",
            "7one2two4array5",
        ),
        // Under its own name, an overload has what is below it.
        (
            "struct S { x: number } impl S { func f(&self) -> number { self.x } \
             overload func f(&self, k: number) -> number { self.f() * k } \
             overload func f(&self) -> number { self.f(10) + 1 } } print(S { x: 3 }.f(), \" \", S { x: 3 }.f(2));",
            "31 6",
        ),
        // In constants as well.
        (
            "struct P { x: number } impl P { operator +(self, o: P) -> P { P { x: self.x + o.x } } overload operator +(self, o: number) -> P { P { x: self.x + o } } operator *(by: number, o: P) -> P { P { x: by * o.x } } } \
             const K: P = P { x: 1 } + P { x: 2 } + 4; const L: P = 2 * (3 * K); print(K.x, \" \", L.x, \" \", 2 * 3);",
            "7 42 6",
        ),
        // An argument whose type only the parameter says.
        (
            "struct S { x: number } impl S { func f(self, a: Option<number>) -> str { \"option\" } \
             overload func f(self, n: number) -> str { \"number\" } } \
             let s = S { x: 1 }; print(copy(&s).f(Option::None), copy(&s).f(1));",
            "optionnumber",
        ),
        // `overload` and `show` are names too.
        (
            "let overload = 3; func show(x: number) { print(x); } show(overload);",
            "3",
        ),
    ];
    assert_each(cases, |(source, expected)| printed(source) == *expected);
}

/// S52: imports stack in their order, and the file's own blocks go on top.
#[test]
fn a_file_has_what_it_imports() {
    let cases: &[(&str, &str)] = &[
        (
            "import point; print(point::P::new(1, 2).side(), 3.twice());",
            "own6",
        ),
        (
            "import point; import first; import third; print(point::P::new(1, 2).side());",
            "third",
        ),
        (
            "import point; import third; import first; print(point::P::new(1, 2).side());",
            "first",
        ),
        (
            "import point; import first; import second; let p = point::P::new(1, 2); print(p.name(1), \" \", p.name(\"x\"), \" \", first::made());",
            "second second first",
        ),
        (
            "import point; import first; impl point::P { overload func name(&self, n: number) -> str { print(\"on \"); self.name(n) } } print(point::P::new(1, 2).name(1), \" \", first::made());",
            "on first first",
        ),
        (
            "import point; let p = 2 * point::P::new(1, 2); print(p.x, p.y, 2 * 3);",
            "246",
        ),
        // What a trait gives is the type's own everywhere.
        (
            "import point; import traits; print(point::P::new(1, 2).title());",
            "a point",
        ),
    ];
    assert_each(cases, |(source, expected)| printed(source) == *expected);
}

/// S52: two functions that no file sees together have nothing to do with each other.
#[test]
fn the_game_has_the_first_version() {
    let text = mlog(
        "import point; ubind @poly as u { u.move(&point::P::new(3, 4)); u.move(5, 6); u.hop(); }",
    );
    let moves: Vec<&str> = text.lines().filter(|l| l.contains("move")).collect();
    let expected = [
        "ucontrol move 3 4",
        "ucontrol move 5 6",
        "ucontrol move 9 9",
    ];
    assert_eq!(
        moves,
        expected
            .map(|m| m.to_owned() + " 0 0 0")
            .map(|m| m.trim_end_matches(" 0").to_owned())
    );
}

#[test]
fn mistakes_with_versions() {
    let cases: &[(&str, &[&str])] = &[
        (
            "struct S { x: number } impl S { func f(self) { } func f(self, k: number) { } }",
            &["'S' has a function 'f' already: write 'overload func' to add a version of it"],
        ),
        (
            "struct S { x: number } impl S { overload func f(self) { } }",
            &["'S' has no function 'f' that this could overload: write 'func' for a new one"],
        ),
        (
            "struct S { x: number } impl S { overload func f(self) { } func f(self, k: number) { } }",
            &["'S::f' is declared after this 'overload', which goes on top of it"],
        ),
        (
            "impl Unit { func move(self, x: number) { } }",
            &["'Unit' has a method 'move' already: write 'overload func' to add a version of it"],
        ),
        (
            "impl number { operator *(self, x: bool) -> number { 1 } }",
            &[
                "numbers have the game's operators: write this one in the 'impl' block of the other type, 'operator *(number: number, value: &Self)'",
            ],
        ),
        (
            "impl Vec<T, CAP> { func push() {} } let mut v: Vec<number, 3> = Vec::new(); v.push(1); print(v.len);",
            &["'Vec' has a function 'push' already: write 'overload func' to add a version of it"],
        ),
        (
            "import std/vector; impl vector::Vector2 { func length(&self) -> number { 1 } }",
            &[
                "'vector::Vector2' has a function 'length' already: write 'overload func' to add a version of it",
            ],
        ),
        (
            "ubind @poly as u { u.hop(); u.move(1); }",
            &[
                "a Unit has no method 'hop'",
                "'move' takes 2 argument(s), but 1 were given",
            ],
        ),
        (
            "import point; ubind @poly as u { u.move(1); u.move(point::P::new(1, 2)); u.move(nope); }",
            &[
                "expected a &point::P; pass a borrow such as '&x'",
                "expected a &point::P; pass a borrow such as '&x'",
                "unknown name 'nope'",
            ],
        ),
        (
            "import patrol; ubind @poly as u { patrol::go(u); u.hop(); }",
            &["a Unit has no method 'hop'; the module 'point' has one: write 'import point;'"],
        ),
        (
            "import patrol; let p = 3.twice();",
            &["a number has no method 'twice'; the module 'point' has one: write 'import point;'"],
        ),
        (
            "ubind @poly as u { u.position(); }",
            &[
                "a Unit has no method 'position'; the module 'std/vector' has one: write 'import std/vector;'",
            ],
        ),
        (
            "import missing; ubind @poly as u { u.hop(); u.move(1); u.move(1, 2); }",
            &["no module 'missing'"],
        ),
        (
            "import std/nothing;",
            &[
                "the library has no module 'std/nothing', only 'std/vector'; a folder of your own needs another name than 'std'",
            ],
        ),
        (
            "let v = vector::Vector2::new(1, 2);",
            &["module 'vector' isn't imported here: write 'import std/vector;'"],
        ),
        (
            "overload func f() { }",
            &[
                "'overload' adds a version to a function of a type: it goes in an 'impl' block, as in 'impl Unit { overload func move(…) { … } }'",
            ],
        ),
        (
            "trait T { func f(self); } struct S { x: number } impl T for S { overload func f(self) { } }",
            &[
                "a trait's functions are the type's own: 'overload' goes in an 'impl' block without 'for'",
            ],
        ),
        (
            "func f(a: number, b: number) -> number { a + b } func f(a: number, c: number) -> number { a + c } print(f(1, 2));",
            &["function 'f' is already declared"],
        ),
    ];
    assert_all_errors(cases);
}

/// S45, D49: an operator by its symbol.
#[test]
fn operators_by_their_symbols() {
    let source = "
struct V { x: number, y: number }
impl V {
    operator +(&self, o: &V) -> V { V { x: self.x + o.x, y: self.y + o.y } }
    operator -(&self, o: &V) -> V { V { x: self.x - o.x, y: self.y - o.y } }
    operator -(&self) -> V { V { x: -self.x, y: -self.y } }
    operator *(&self, k: number) -> V { V { x: self.x * k, y: self.y * k } }
    overload operator *(&self, o: &V) -> number { self.x * o.x + self.y * o.y }
    overload operator *(k: number, v: &Self) -> Self { v * k }
    operator /(&self, k: number) -> V { V { x: self.x / k, y: self.y / k } }
    operator %(&self, k: number) -> V { V { x: self.x % k, y: self.y % k } }
    operator **(&self, k: number) -> V { V { x: self.x ** k, y: self.y ** k } }
    overload operator **(n: number, v: &Self) -> number { n ** v.x }
    operator compare(&self, o: &V) -> number { self.x - o.x }
}
func f(n: number) {
    let v = V { x: n, y: 2 };
    let a = v + 2 * v - v * 3;
    print(f\"{a.x} {a.y} {v * v} {(-v).x} {(v / 2).x} {(v % 2).x} {(v ** 2).y}\\n\");
    print(f\"{2 ** V { x: 3, y: 4 }} {number(v < a)} {number(v >= a)} {2 * 3 ** 2}\\n\");
    let mut w = V { x: 1, y: 1 };
    w += V { x: 1, y: 1 };
    w **= 3;
    w -= &V { x: 1, y: 0 };
    print(f\"{w.x} {w.y}\\n\");
}
const C: V = 3 * V { x: 1, y: 2 } ** 2;
f(3);
print(f\"{C.x} {C.y} {(-C).x}\");
";
    let expected = "0 0 13 -3 1.5 1 4\n8 0 1 18\n7 8\n3 12 -3";
    assert_eq!(printed(source), expected);
}

/// S45: which of two types' operators a symbol calls.
#[test]
fn an_operator_of_the_left_or_the_right_type() {
    let cases: &[(&str, &str)] = &[
        // The left one's, if it takes the right one.
        (
            "struct A { x: number } struct B { x: number } \
             impl A { operator +(&self, b: &B) -> str { \"left\" } } \
             impl B { operator +(a: &A, b: &Self) -> str { \"right\" } } print(A { x: 1 } + B { x: 1 });",
            "left",
        ),
        (
            "struct A { x: number } struct B { x: number } \
             impl A { operator +(&self, a: &A) -> str { \"left\" } } \
             impl B { operator +(a: &A, b: &Self) -> str { \"right\" } } \
             let a = A { x: 1 }; print(a + a, \" \", a + B { x: 1 });",
            "left right",
        ),
        // Left to right, each side once.
        (
            "struct V { x: number } impl V { operator *(by: number, v: V) -> V { V { x: by * v.x } } } \
             func n(x: number) -> number { print(x, \" \"); x } func v(x: number) -> V { print(x, \" \"); V { x } } \
             print((n(2) * v(3)).x, \" \", (n(1) * n(2) * v(4)).x);",
            "2 3 1 2 4 6 8",
        ),
        // Of a generic type, and of a text.
        (
            "struct B<T> { x: T } impl B<T> { operator +(t: T, b: &Self) -> T { t + b.x } } print(1 + B { x: 2 });",
            "3",
        ),
        (
            "struct V { x: number } impl V { operator +(s: str, v: &V) -> str { s } } print(\"a\" + V { x: 1 });",
            "a",
        ),
        // A type has its operators in every file, imported there or not.
        (
            "import shapes; let v = shapes::corner(); let w = 2 * v + v * 2; print(w.x, \" \", w.y);",
            "12 16",
        ),
    ];
    assert_each(cases, |(source, expected)| printed(source) == *expected);
}

#[test]
fn mistakes_with_symbols() {
    // What is in the 'impl' block of a struct `V`, and maybe after it.
    let cases = [
        (
            "operator <(&self, o: &V) -> bool { true }",
            "'<', '<=', '>' and '>=' are one operator: write 'operator compare', which gives a number below, at or above 0",
        ),
        (
            "operator ==(&self, o: &V) -> bool { true }",
            "'==' compares all parts of two values, which no operator changes",
        ),
        (
            "operator +=(&mut self, o: &V) { }",
            "'+=' calls '+': write 'operator +'",
        ),
        (
            "operator &=(&mut self, o: &V) { }",
            "'&=' is only for numbers",
        ),
        (
            "operator =(&mut self, o: &V) { }",
            "'=' stores a value, which no operator changes",
        ),
        (
            "operator and(&self, o: &V) -> bool { true }",
            "'and' is only for bools",
        ),
        (
            "operator !(&self) -> bool { true }",
            "'!' is only for bools",
        ),
        (
            "operator <<(&self, o: number) -> V { V { x: 1 } }",
            "'<<' is only for numbers",
        ),
        (
            "operator mul(&self, o: number) -> V { V { x: 1 } }",
            "expected an operator after 'operator', one of '+', '-', '*', '/', '%', '**', 'compare', found 'mul'",
        ),
        (
            "func +(&self, o: &V) -> V { V { x: 1 } }",
            "'+' is an operator, not a name: write 'operator +'",
        ),
        (
            "func <(&self, o: &V) -> bool { true }",
            "'<', '<=', '>' and '>=' are one operator: write 'operator compare', which gives a number below, at or above 0",
        ),
        (
            "operator *(&self) -> V { V { x: 1 } }",
            "'*' goes between two values: write 'operator *(self, other: …)'",
        ),
        (
            "operator -() -> V { V { x: 1 } }",
            "'-' goes between two values, as in 'operator -(self, other: …)', or before one, as in 'operator -(self)'",
        ),
        (
            "operator +(&mut self, o: &V) -> V { V { x: 1 } }",
            "an operator only reads its values: write '&self' for '&mut'",
        ),
        (
            "operator +(&self, o: &mut V) -> V { V { x: 1 } }",
            "an operator only reads its values: write '&' for '&mut'",
        ),
        (
            "operator +(&self, o: number = 1) -> V { V { x: 1 } }",
            "an operator has both its values: 'o' needs no default",
        ),
        (
            "operator +(&self, o: &V) { }",
            "'operator +' gives a value: write its type, '-> …'",
        ),
        (
            "operator +(a: number, b: number) -> V { V { x: 1 } }",
            "one value of an operator has the type 'V': 'self' on the left, or the second one, 'operator +(other: …, value: &Self)'",
        ),
        (
            "operator +(a: &Self, b: number) -> V { V { x: 1 } }",
            "the value on the left is 'self': write 'operator +(self, other: …)'",
        ),
        (
            "operator +(&self, o: &V) -> V { V { x: 1 } } operator +(&self, o: number) -> V { V { x: 1 } }",
            "'V' has an operator '+' already: write 'overload operator' to add a version of it",
        ),
        (
            "overload operator +(&self, o: &V) -> V { V { x: 1 } }",
            "'V' has no operator '+' that this could overload: write 'operator' for a new one",
        ),
        (
            "operator +(&self, o: &V) -> V { V { x: 1 } } } let v = V { x: 1 }; let w = v + 1; { ",
            "expected a V, found a number",
        ),
        (
            "operator +(&self, o: &V) -> V { V { x: 1 } } } let v = V { x: 1 }; let w = v - v; { ",
            "'-' needs numbers, found a V, which has no 'operator -'",
        ),
        (
            "operator +(&self, o: &V) -> V { V { x: 1 } } } let v = V { x: 1 }; let w = 1 + v; { ",
            "'+' needs numbers, found a V, which has no 'operator +' with a number on its left",
        ),
        (
            "operator +(o: number, v: &V) -> V { V { x: 1 } } } let v = V { x: 1 }; let w = v + 1; { ",
            "'+' needs numbers, found a V, which has no 'operator +' with it on the left",
        ),
        (
            "operator +(o: number, v: &V) -> V { V { x: 1 } } } let v = V { x: 1 }; let mut n = 1; n += v; { ",
            "expected a number, found a V",
        ),
        (
            "func mul(&self, o: number) -> V { V { x: 1 } } } let v = V { x: 1 }; let w = v * 1; { ",
            "'*' needs numbers, found a V, which has no 'operator *': write 'operator *' for its 'func mul'",
        ),
        (
            "func neg(&self) -> V { V { x: 1 } } } let v = V { x: 1 }; let w = -v; { ",
            "'-' needs a number, found a V, which has no 'operator -': write 'operator -' for its 'func neg'",
        ),
    ];
    assert_each(&cases, |(source, expected)| {
        let source = format!("struct V {{ x: number }} impl V {{ {source} }}");
        errors(&source) == [expected.to_string()]
    });
    let outside = "operator +(a: number, b: number) -> number { a }";
    assert_eq!(
        errors(outside),
        [
            "an operator belongs to a type: write it in an 'impl' block, as in 'impl Point { operator +(self, other: Point) -> Point { … } }'"
        ]
    );
}

/// S15, S52: a mistake in an argument leaves open which version is meant, and that is no
/// second error.
#[test]
fn a_mistake_in_an_argument_is_one_error() {
    let nested = format!("{}nope{}", "v.f(".repeat(60), ")".repeat(60));
    let products = format!("{}nope{}", "2 * (".repeat(60), ")".repeat(60));
    let cases = [
        "v * nope",
        "v * number(nope)",
        "v * (3 * nope)",
        "2 * v.f(nope)",
        "2 * nope",
        "nope * v",
        "-nope",
        "nope * 2",
        "v.f(-nope)",
        "v.f([1, 2][nope])",
        "V::f(&v, abs(nope))",
        &nested,
        &products,
    ];
    let declared = "struct V { x: number } impl V { \
         operator *(&self, k: number) -> Self { V { x: 1 } } \
         overload operator *(&self, o: &Self) -> number { 1 } \
         overload operator *(k: number, v: &Self) -> Self { V { x: 2 } } \
         func f(&self, k: number) -> V { V { x: 1 } } \
         overload func f(&self, o: &V) -> number { 1 } } let v = V { x: 1 };";
    assert_each(&cases, |case| {
        let found = errors(&format!("{declared} let a: V = {case};"));
        found == ["unknown name 'nope'"]
    });
}

/// S53: a type says how it is printed.
#[test]
fn a_value_prints_itself() {
    let source = "
struct V { x: number, y: number }
impl V { func show(&self) { print(f\"({self.x}, {self.y})\"); } func bump(&mut self) -> number { self.x += 1; self.x } }
struct Line { from: V, to: V }
impl Line { func show(&self) { print(f\"{self.from} -> {self.to}\"); } }
enum Mode { Idle, Go(V) }
impl Mode { func show(&self) { match copy(self) { Mode::Idle => print(\"idle\"), Mode::Go(v) => print(f\"go to {v}\"), } } }
struct Box<T> { value: T }
impl Box<T> { func show(&self) { print(f\"[{self.value}]\"); } }
func tell(v: &V) { print(v, \"!\\n\"); }
func main() {
    let mut v = V { x: 1, y: 2 };
    print(v, \" \", v.x, \"\\n\");
    print(f\"{v} {v.bump()} {v}\\n\");
    tell(&v);
    print(f\"{Line { from: V { x: 0, y: 0 }, to: V { x: 5, y: 6 } }}\\n\");
    print(f\"{Mode::Idle} {Mode::Go(V { x: 7, y: 8 })}\\n\");
    print(Box { value: 3 }, Box { value: V { x: 1, y: 1 } }, \"\\n\");
    let all = [V { x: 1, y: 1 }, V { x: 2, y: 2 }];
    for w in all { print(w); }
    print(all[1]);
}
main();
";
    let expected = "(1, 2) 1\n(1, 2) 2 (2, 2)\n(2, 2)!\n(0, 0) -> (5, 6)\nidle go to (7, 8)\n\
                    [3][(1, 1)]\n(1, 1)(2, 2)(2, 2)";
    assert_eq!(printed(source), expected);
}

/// S53: every part of a text has its value before the first is printed.
#[test]
fn a_text_has_its_values_as_they_were() {
    let list = "struct L { items: Array<number, 3>, n: number } \
        impl L { func show(&self) { for x in self.items { print(x, \",\"); } print(self.n); } \
        func set(&mut self, k: number) -> number { self.items[k] = 9; self.n += 1; k } } ";
    let cases: &[(&str, &str)] = &[
        (
            "let mut l = L { items: [7, 2, 3], n: 0 }; print(f\"{l} {l.set(1)} {l}\");",
            "7,2,3,0 1 7,9,3,1",
        ),
        (
            "let mut l = L { items: [7, 2, 3], n: 0 }; print(l, { l.n = 5; l.n }, l);",
            "7,2,3,057,2,3,5",
        ),
        (
            "func with(f: func() -> number) -> number { f() } let mut l = L { items: [7, 2, 3], n: 0 }; print(l, \" \", with(|| l.set(0)), \" \", l);",
            "7,2,3,0 0 9,2,3,1",
        ),
    ];
    assert_each(cases, |(source, expected)| {
        printed(&format!("{list}{source}")) == *expected
    });
}

#[test]
fn mistakes_with_show() {
    let cases: &[(&str, &[&str])] = &[
        (
            "struct A { x: number } print(A { x: 1 });",
            &["cannot print an A: give it a 'func show(&self)' that prints its parts"],
        ),
        (
            "struct A { x: number } impl A { func show(&self) -> number { 1 } } print(A { x: 1 });",
            &["cannot print an A: its 'show' isn't 'func show(&self)', which prints it"],
        ),
        (
            "struct A { x: number } impl A { func show(&mut self) { } } let mut a = A { x: 1 }; print(a);",
            &["cannot print an A: its 'show' isn't 'func show(&self)', which prints it"],
        ),
        (
            "struct A { x: number } impl A { func show(&self) { print(self); } } print(A { x: 1 });",
            &["'show' would print 'self' with itself, again and again: print its parts"],
        ),
        (
            "print([1, 2]); print((1, 2));",
            &[
                "cannot print an Array<number, 2>",
                "cannot print a (number, number)",
            ],
        ),
        (
            "struct A { x: number } impl A { func show(&self) { print(self.x); } } link d1 = display1; let a = A { x: 1 }; \
             draw d1 as d { d.print(1, 2, a); d.print(1, 2, f\"{a}\", TextAlign::Center); }",
            &["'d.print' takes the text that it shows: d.print(x, y, text, align)"],
        ),
    ];
    assert_all_errors(cases);
}

/// S54: the library's module of places.
#[test]
fn the_module_vector() {
    let cases: &[(&str, &str)] = &[
        (
            "let a = V::new(3, 4); let b = V::new(1, 2); print(f\"{a} {a + b} {a - b} {a * 2} {2 * a} {a / 2} {-a}\");",
            "(3, 4) (4, 6) (2, 2) (6, 8) (6, 8) (1.5, 2) (-3, -4)",
        ),
        (
            "let a = V::new(3, 4); print(f\"{a.length()} {a.distance(&V::new(0, 0))} {a.dot(&V::new(1, 2))} {a.lerp(&V::new(5, 8), 0.5)}\");",
            "5 5 11 (4, 6)",
        ),
        (
            "print(f\"{(V::new(0, 5)).normalized()} {V::new(0, 0).normalized()} {V::new(0, 2).angle()} {V::new(1, 1).angle()}\");",
            "(0, 1) (0, 0) 90 45",
        ),
        (
            "func near(v: &V) { print(round(v.x), \" \", round(v.y), \" \"); } near(&V::from_angle(0)); near(&V::from_angle(180, 3)); near(&V::new(1, 0).rotated(90));",
            "1 0 -3 0 0 1 ",
        ),
        (
            "const HOME = 2 * V::new(1, 2) + V::new(1, 1); print(HOME);",
            "(3, 5)",
        ),
        (
            "let mut a = V::new(1, 1); a += V::new(1, 2); a *= 3; print(a);",
            "(6, 9)",
        ),
    ];
    assert_each(cases, |(source, expected)| {
        printed(&format!(
            "import std/vector; type V = vector::Vector2; {source}"
        )) == *expected
    });
}

/// S54: with a vector, a unit runs the same instructions as with two numbers.
#[test]
fn a_vector_costs_nothing() {
    let calls = [
        ("u.move(&p);", "u.move(x, y);"),
        ("u.approach(&p, 3);", "u.approach(x, y, 3);"),
        ("u.pathfind(&p);", "u.pathfind(x, y);"),
        ("u.aim(&p, true);", "u.aim(x, y, true);"),
        ("u.mine(&p);", "u.mine(x, y);"),
        ("u.build(&p, @router, 1);", "u.build(x, y, @router, 1);"),
        ("u.deconstruct(&p);", "u.deconstruct(x, y);"),
        ("print(u.within(&p, 5));", "print(u.within(x, y, 5));"),
        ("print(u.get_block(&p));", "print(u.get_block(x, y));"),
        ("print(u.get_building(&p));", "print(u.get_building(x, y));"),
        ("print(u.get_floor(&p));", "print(u.get_floor(x, y));"),
        ("t.aim(&p, true);", "t.aim(x, y, true);"),
    ];
    for (vector, numbers) in calls {
        let start = "import std/vector; link t = turret1; let (x, y) = (@thisx, @thisy);";
        let with = |call| {
            mlog(&format!(
                "{start} let p = vector::Vector2::new(x, y); ubind @poly as u {{ {call} }}"
            ))
        };
        assert_eq!(with(vector), with(numbers), "{vector}");
    }
}

/// S54: the library's modules have no mistake of their own, used or not.
#[test]
fn the_modules_of_the_library_are_right() {
    for (name, ..) in MODULES {
        assert_eq!(errors(&format!("import std/{name};")), [""; 0], "{name}");
    }
}
