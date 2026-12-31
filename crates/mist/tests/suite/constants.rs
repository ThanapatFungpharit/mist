//! What a function gives a constant is what it gives while the program runs (SEMANTICS.md
//! S21): each has the same names, the same numbers for its parameters, and the same order.

use mist::Options;
use mist::driver::compile_program;
use mist_vm::{Ending, check, emulate};

use crate::{assert_errors, errors, in_time, located_errors};

/// What the program prints, compiled and run.
#[track_caller]
fn printed(source: &str) -> String {
    let made = compile_program(source, &Options::default());
    let made = made.unwrap_or_else(|e| panic!("{source}\n{e}"));
    let done = emulate(
        &made.output.text,
        check::options(&made.program, &made.output),
    )
    .unwrap();
    assert_eq!(done.ending, Ending::End, "{source}");
    done.printed.concat()
}

/// `f()` must give each number both as a constant and while the program runs.
#[track_caller]
fn assert_both(cases: &[(&str, &str)]) {
    let failed: Vec<String> = cases
        .iter()
        .filter_map(|(items, value)| {
            let source = format!("{items}\nconst X = f();\nprint(X, \" \", f());");
            let errors = errors(&source);
            let found = if errors.is_empty() {
                printed(&source)
            } else {
                errors.join("; ")
            };
            let wanted = format!("{value} {value}");
            (found != wanted).then(|| format!("{items}\n  wanted {wanted}, found {found}"))
        })
        .collect();
    assert!(
        failed.is_empty(),
        "{} fail:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

const BUF: &str = "struct Buf<const N> { a: Array<number, N> }";

/// A number parameter hides the program's constant of the same name.
#[test]
fn a_number_parameter_is_its_own() {
    let buf = |rest: &str| format!("{BUF} {rest}");
    let size = "impl Buf<N> { func size(&self) -> number { N } } \
                func f() -> number { Buf { a: [0; 3] }.size() }";
    let of_values = [
        (buf(size), "3"),
        (buf(&format!("const N = 7; {size}")), "3"),
        // Through a function of its own, a tuple, an enum, and a struct of a struct.
        (
            buf("const N = 7; func g<const N>(b: &Buf<N>) -> number { N } \
                 func f() -> number { g(&Buf { a: [0; 3] }) }"),
            "3",
        ),
        (
            "const N = 7; func g<const N>(t: &(number, Array<number, N>)) -> number { N } \
             func f() -> number { g(&(1, [0; 3])) }"
                .to_owned(),
            "3",
        ),
        (
            "const N = 7; func g<const N>(o: &Option<Array<number, N>>) -> number { N } \
             func f() -> number { g(&Option::Some([0; 3])) }"
                .to_owned(),
            "3",
        ),
        (
            buf(
                "const N = 7; const M = 8; struct Two<T, const M> { b: Array<T, M> } \
                 func g<const N, const M>(t: &Two<Buf<N>, M>) -> number { N * 10 + M } \
                 func f() -> number { g(&Two { b: [Buf { a: [0; 3] }, Buf { a: [1; 3] }] }) }",
            ),
            "32",
        ),
        (
            "const N = 5; func g<const N>(a: &Array<number, N>, x: number) -> number { \
             match x { N => 1, _ => 0 } } \
             func f() -> number { g(&[0; 3], 5) * 10 + g(&[0; 3], 3) }"
                .to_owned(),
            "1",
        ),
    ];
    assert_both(
        &of_values
            .each_ref()
            .map(|(items, value)| (&**items, *value)),
    );
}

/// What a call writes counts, for the type and for the function, and stands for what it does
/// where it is written.
#[test]
fn written_sizes_reach_the_call() {
    let of_buf = |rest: &str| format!("{BUF} {rest}");
    let cases = [
        (
            "func g<const N>() -> number { N * 2 } func h<const N>() -> number { g::<N>() + 1 } \
             func f() -> number { h::<3>() }"
                .to_owned(),
            "7",
        ),
        (
            "const N = 7; func g<const N>() -> number { N * 2 } \
             func h<const M>() -> number { g::<M * 2 + 1>() + N } \
             func f() -> number { h::<3>() }"
                .to_owned(),
            "21",
        ),
        // A variable is no constant: in a type, `N` is always the parameter.
        (
            "func g<const N>() -> number { N } \
             func h<const N>() -> number { let N = 9; g::<N>() * 100 + N } \
             func f() -> number { h::<3>() }"
                .to_owned(),
            "309",
        ),
        (
            of_buf(
                "impl Buf<N> { func k<const M>() -> number { N * 100 + M } } \
                 func f() -> number { Buf::<3>::k::<4>() }",
            ),
            "304",
        ),
        (
            of_buf(
                "const N = 7; impl Buf<N> { func new() -> Buf<N> { Buf { a: [N; N] } } } \
                 func f() -> number { let b = Buf::<3>::new(); b.a[2] * 10 + b.a.len }",
            ),
            "33",
        ),
        (
            "const N = 5; func g<const N>(x: number) -> number { match x { N => 1, _ => 0 } } \
             func f() -> number { g::<3>(5) * 10 + g::<3>(3) }"
                .to_owned(),
            "1",
        ),
    ];
    assert_both(&cases.each_ref().map(|(items, value)| (&**items, *value)));
}

/// A default sees the program's constants and the numbers of what it is a default of, and
/// nothing of the function that leaves it out (S27, S37).
#[test]
fn defaults_see_nothing_of_the_caller() {
    assert_both(&[
        (
            "const K = 5; func g(a: number = K) -> number { a } \
             func f() -> number { let K = 9; g() + K * 100 }",
            "905",
        ),
        (
            "const N = 7; func g<const N>(a: &Array<number, N>, n: number = N) -> number { n } \
             func f() -> number { g(&[0; 3]) }",
            "3",
        ),
        (
            "const N = 7; struct S<const N> { a: Array<number, N>, n: number = N } \
             func f() -> number { S { a: [0; 3] }.n }",
            "3",
        ),
        (
            "const K = 5; func twice(n: number) -> number { n * 2 } \
             func g(a: number = twice(K)) -> number { a } \
             func f() -> number { let K = 9; g() + K * 100 }",
            "910",
        ),
    ]);
}

/// What is in a place is worked out once, from left to right.
#[test]
fn a_borrowed_place_is_found_once() {
    let next = "func next(i: &mut number) -> number { *i += 1; *i - 1 }";
    let cases = [
        (
            "func bump(x: &mut number) { *x += 1; } func f() -> number { let mut i = 0; \
             let mut a = [0; 4]; bump(&mut a[next(&mut i)]); \
             a[0] + a[1] * 10 + a[2] * 100 + i * 1000 }",
            "1001",
        ),
        (
            "struct P { n: number } impl P { func add(&mut self) { self.n += 10; } } \
             func f() -> number { let mut i = 0; let mut a = [P { n: 0 }, P { n: 0 }]; \
             a[next(&mut i)].add(); a[0].n + a[1].n * 2 + i * 10000 }",
            "10010",
        ),
        (
            "struct P { b: Array<Q, 2> } struct Q { n: number } \
             impl Q { func add(&mut self, by: number) -> number { self.n += by; self.n } } \
             func f() -> number { let mut i = 0; \
             let mut a = [P { b: [Q { n: 0 }, Q { n: 0 }] }, P { b: [Q { n: 0 }, Q { n: 0 }] }]; \
             let r = a[next(&mut i)].b[next(&mut i)].add(next(&mut i) + 1); \
             a[0].b[1].n + a[1].b[0].n * 10 + r * 100 + i * 1000 }",
            "3303",
        ),
        (
            "func f() -> number { let mut i = 1; let mut a = [[0; 3]; 3]; \
             a[next(&mut i)][next(&mut i)] = 5; a[1][2] * 10 + a[2][1] }",
            "50",
        ),
        (
            "func f() -> number { let mut i = 0; let mut a = [0; 4]; \
             a[next(&mut i)] = next(&mut i) * 10; a[next(&mut i)] += 5; \
             a[0] + a[1] * 10 + a[2] * 100 + i * 1000 }",
            "3500",
        ),
    ];
    let with_next = cases.map(|(items, value)| (format!("{next} {items}"), value));
    assert_both(
        &with_next
            .each_ref()
            .map(|(items, value)| (&**items, *value)),
    );
}

/// What nothing says while compiling is an error, never another thing of the same name.
#[test]
fn what_isnt_known_is_never_another() {
    // `T` stands for `U` here, not for the program's `T`.
    let owner = "struct T { n: number } impl T { func v() -> number { 1 } } \
                 struct U { n: number } impl U { func v() -> number { 2 } } \
                 func g<T>(a: &T) -> number { T::v() } func f() -> number { g(&U { n: 0 }) }";
    // No value has a length that shows `S`.
    let fixed = "struct Fixed<const S> { raw: number } \
                 impl Fixed<S> { func scale(&self) -> number { S } } \
                 func f() -> number { let a: Fixed<100> = Fixed { raw: 1 }; a.scale() }";
    for (items, at) in [
        (owner.to_owned(), "T::v()"),
        (fixed.to_owned(), "S } }"),
        (format!("const S = 4; {fixed}"), "S } }"),
    ] {
        let column = items.rfind(at).unwrap() + 1;
        assert_eq!(
            errors(&format!("{items}\nconst X = f(); print(X);")),
            [format!(
                "this call isn't constant: what the function does at 1:{column} needs the program to run"
            )],
            "{items}"
        );
    }
    let run = printed(&format!("{fixed} print(f());"));
    assert_eq!(run, "100");
}

const TOO_LARGE: &str = "this array is too large: with the elements of the arrays in it, one can \
                         have at most 100000";

/// An array that no processor could hold is an error, not hours of work: one error for each,
/// where it is written, and none for what is made of it.
#[test]
fn arrays_have_a_largest_size() {
    let large = [
        "let a = [0; 100001]; let b = [a; 2]; print(b[0][0]);",
        "let a = [0; 99999999999999999999999]; print(a[0]);",
        "let a = [[0; 1000]; 1000]; print(a[0][0]);",
        "func f(a: &Array<Array<number, 1000>, 1000>) -> number { a[0][0] } print(1);",
        "struct S { a: Array<number, 1000>, n: number } \
         let s = S { a: [0; 1000], n: 1 }; let a = [s; 1000]; print(a[0].n);",
        "struct S { a: Array<number, 60000>, b: Array<number, 60000> } \
         func f(s: &Array<S, 1>) { } print(1);",
        "func f(o: &Array<Option<Array<number, 1000>>, 1000>) { } print(1);",
        // Also where what it holds is declared later.
        "struct A { b: Array<B, 1000> } struct B { a: Array<number, 1000> } \
         func f(a: &Array<A, 2>) { } print(1);",
        "struct A { b: Array<Array<B, 100>, 10> } struct B { a: Array<number, 1000> } print(1);",
        "const A = [0; 100001]; print(A[0]);",
        "const A = [[0; 1000]; 1000]; print(A[0][0]);",
    ];
    for source in large {
        assert_eq!(errors(source), [TOO_LARGE], "{source}");
    }
    // One in a `Vec` is reported where the program asks for it.
    for (source, at) in [
        ("let v: Vec<number, 200000> = Vec::new(); print(1);", 8),
        (
            "struct A { v: Vec<B, 1000> } struct B { a: Array<number, 1000> } print(1);",
            15,
        ),
    ] {
        let name = &source[at - 1..source.find("> ").unwrap() + 1];
        assert_eq!(
            located_errors(source),
            [format!("1:{at}: {TOO_LARGE} (in '{name}')")]
        );
    }
    // A function that a constant calls: where it makes it, and where that is needed.
    let source = "func f() -> number { let a = [0; 100001]; a[0] } const X = f(); print(X);";
    assert_eq!(errors(source), [TOO_LARGE; 2]);
    for source in [
        "let a = [0; 100000]; print(a[0]);",
        "let a = [[0; 1000]; 100]; print(a[0][0]);",
        "func f() -> number { let a = [0; 100000]; a[0] } const X = f(); print(X);",
        "struct S { a: Array<number, 60000>, b: Array<number, 60000> } func f(s: &S) { } print(1);",
        "struct A { b: Array<B, 100> } struct B { a: Array<number, 1000> } print(1);",
        "struct A { b: Option<Array<B, 100>> } struct B { x: number, y: number } print(1);",
    ] {
        assert_eq!(errors(source), [""; 0], "{source}");
    }
}

/// Copying an array while compiling takes time too, so it counts.
#[test]
fn copies_count_as_steps() {
    let loops = |change: &str| {
        format!(
            "func f() -> number {{ let mut a = [0; 100000]; let mut n = 0; \
             loop {{ let b = {change}; a[0] = n; n += 1 + b[1]; }} }} \
             const X = f(); print(X);"
        )
    };
    for change in ["copy(&a)", "[n; 100000]", "a[1..99999]"] {
        let source = loops(change);
        assert_eq!(
            in_time(60, move || errors(&source)),
            ["this call doesn't end, or takes too long for a constant"],
            "{change}"
        );
    }
    let source = "func f() -> number { let mut a = [0; 1000]; let mut n = 0; \
                  for i in 0..1000 { let b = copy(&a); a[i] = 1; n += b[i] + 1; } n } \
                  const X = f(); print(X);";
    assert_eq!(printed(source), "1000");
}

/// A number that no literal gives, as one past the integers of the game or with digits after
/// the 18th place, takes no longer than another: each took 4 milliseconds, so a constant of
/// a few steps took minutes (S21).
#[test]
fn numbers_without_a_literal_are_found_soon() {
    let laps = |start: &str, change: &str| {
        format!(
            "func f() -> number {{ let mut x = {start}; let mut n = 0; \
             while n < 20000 {{ x = {change}; n += 1; }} n }} \
             const X = f(); print(X);"
        )
    };
    for (start, change) in [
        ("1e200", "x * 1"),
        ("-1e19", "x * 1"),
        ("0.00000123456789", "x * 1.0000001"),
        ("0.000000001", "x * -1.0000001"),
    ] {
        let source = laps(start, change);
        assert_eq!(in_time(10, move || printed(&source)), "20000", "{change}");
    }
    // It ends where the number isn't finite any more.
    let doubled =
        "func f() -> number { let mut x = 1; loop { x = x * 2; } } const X = f(); print(X);";
    let at = doubled.find("x * 2").unwrap() + 1;
    assert_eq!(
        in_time(10, move || errors(doubled)),
        [format!(
            "this call isn't constant: what the function does at 1:{at} needs the program to run"
        )]
    );
}

/// The constants of `number` (SEMANTICS.md S51), and numbers past those that the game
/// reads in digits (CODEGEN.md §2.1).
#[test]
fn huge_numbers_are_numbers() {
    for (source, wanted) in [
        (
            "print(number::HUGE, \" \", number::MAX_INT);",
            "1.0E300 9007199254740992",
        ),
        // The cell holds zeros, which the compiler can't know.
        (
            "link c = cell1; let mut low = number::HUGE; let mut high = -number::HUGE;
             for i in 0..3 { let x = c.read(i) + i * 2; low = min(low, x); high = max(high, x); }
             print(low, \" \", high);",
            "0 4",
        ),
        (
            "link c = cell1; let x = c.read(0) + number::HUGE;
             print(x > 1e18, x == number::HUGE, x * 10 > x, -x < -1e18, x - 1 == x);",
            "11111",
        ),
        (
            "link c = cell1; print(c.read(0) + 1e30, \" \", c.read(0) - 2.5e19);",
            "1.0E30 -2.5E19",
        ),
        (
            "link c = cell1; print(c.read(0) + 9223372036854775808);",
            "9223372036854775807",
        ),
        // Wherever a constant can be.
        (
            "const FAR = -number::HUGE; const FARS = [number::HUGE, 1];
             func f(x: number = number::HUGE) -> number { x }
             print(FAR, \" \", FARS[0] == f(), \" \", match f() { number::HUGE => 1, _ => 2 });",
            "-1.0E300 1 1",
        ),
        (
            "type Meters = number; print(Meters::MAX_INT);",
            "9007199254740992",
        ),
        // The program's own come first, one by one.
        (
            "impl number { const HUGE = 5; } print(number::HUGE, \" \", number::MAX_INT);",
            "5 9007199254740992",
        ),
        (
            "impl number { func rad(self) -> number { self * math::DEG_TO_RAD } }
             print(180.rad() == math::PI, \" \", floor(math::E * math::RAD_TO_DEG));",
            "1 155",
        ),
        (
            "impl number { func top(self) -> number { Self::MAX_INT - self } } print(1.top());",
            "9007199254740991",
        ),
        ("const TURN = 2 * math::PI; print(TURN > 6.28);", "1"),
        // A name of the program's own is the program's.
        ("enum math { PI, E } print(math::E == math::PI);", "0"),
        ("let math = 3; print(math, \" \", floor(math::PI));", "3 3"),
        ("enum Mode { PI, E } print(Mode::E == Mode::PI);", "0"),
        (
            "struct A { x: number } impl A { const HUGE = 7; } print(A::HUGE);",
            "7",
        ),
    ] {
        assert_eq!(printed(source), wanted, "{source}");
    }
}

#[test]
fn a_huge_number_costs_nothing() {
    let text = |source: &str| mist::compile(source, &Options::default()).unwrap().text;
    let source = "link c = cell1; let x = c.read(0); print(max(x, -number::HUGE));";
    assert_eq!(
        text(source).trim_end(),
        "read _v0 cell1 0\nop max _v0 _v0 -1e300\nprint _v0"
    );
}

#[test]
fn numbers_that_are_too_large_or_unknown() {
    for literal in ["1e400", "2e308", &"9".repeat(400)] {
        let error = mist::compile(&format!("let x = {literal};"), &Options::default());
        assert_eq!(
            error.unwrap_err().to_string(),
            "1:9: this number is too large: the largest is about 1.8e308"
        );
    }
    assert_errors(&[
        (
            "print(number::Huge);",
            "'number' has no constant 'Huge': write 'number::HUGE'",
        ),
        (
            "print(number::pi);",
            "'number' has no constant 'pi': write 'math::PI'",
        ),
        (
            "print(math::pi);",
            "'math' has no constant 'pi': write 'math::PI'",
        ),
        (
            "print(math::TAU);",
            "'math' has no constant 'TAU': it has 'PI', 'E', 'DEG_TO_RAD', 'RAD_TO_DEG'",
        ),
        (
            "print(number::MIN);",
            "'number' has no constant 'MIN': it has 'HUGE', 'MAX_INT'",
        ),
        (
            "print(math::sin(90));",
            "unknown function 'math::sin': write 'sin'",
        ),
        ("print(math::nope(90));", "unknown function 'math::nope'"),
        ("print(bool::MAX);", "'bool' has no constant 'MAX'"),
        (
            "print(Math::Huge);",
            "unknown enum 'Math': write 'number::HUGE'",
        ),
        ("print(Math::PI);", "unknown enum 'Math': write 'math::PI'"),
    ]);
}
