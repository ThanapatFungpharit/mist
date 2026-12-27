//! What a function gives a constant is what it gives while the program runs (SEMANTICS.md
//! S21): each has the same names, the same numbers for its parameters, and the same order.

use mist::Options;
use mist::driver::compile_program;
use mist_vm::{Ending, check, emulate};

use crate::errors;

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
