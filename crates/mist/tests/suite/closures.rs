//! Functions in variables (SEMANTICS.md S47).

use crate::{errors, lowered, run};

/// Programs, and what each prints.
pub const PRINTED: &[(&str, &str)] = &[
    (
        "func double(x: number) -> number { x * 2 } func apply(f: func(number) -> number, x: number) -> number { f(x) } \
         let triple = |x: number| x * 3; let d = double; let t = triple; let half: func(number) -> number = |x| x / 2; \
         print(triple(2), d(4), t(5), half(8), apply(triple, 7), apply(d, 9), apply(t, 1));",
        "6815421183",
    ),
    // What it uses is what the variables hold at the call.
    (
        "let mut n = 1; let add = |x: number| { n += x; }; add(2); print(n, \" \"); n = 10; add(5); print(n, \" \"); \
         let show = || { add(1); n }; print(show(), show(), \" \", n); let mut v = [1, 2]; let set = |i: number, x: number| { v[i] = x; }; \
         set(1, 7); print(\" \", v[1]); func twice(f: func()) { f(); f(); } let more = || add(100); twice(more); print(\" \", n);",
        "3 15 1617 17 7 217",
    ),
    (
        "func run(n: number, f: func(number) -> number) -> number { let g = f; let h = |x: number| g(x) + n; let k = h; k(1) + g(2) } \
         let m = 5; print(run(10, |x| x * m)); struct P { x: number } impl P { func new(x: number) -> P { P { x } } func get(&self) -> number { self.x } } \
         let make = P::new; let get = P::get; let p = make(4); print(\" \", get(&p), \" \"); \
         for i in 0..3 { let f = |x: number| x * i; if i == 1 { continue; } print(f(10)); } \
         func pairs<T>(x: T, f: func(T, T) -> bool) -> bool { let g = f; g(x, x) } let same = |a: number, b: number| a == b; print(\" \", pairs(3, same));",
        "25 4 020 true",
    ),
    // With a unit bound, and moved variables that hold a value again.
    (
        "let mut a = [1, 2, 3]; let sum = || { let mut t = 0; for x in a { t += x; } t }; print(sum()); let b = a; a = [b[0], 0, 0]; print(sum()); \
         ubind @poly as u { let go = |x: number| u.move(x, x); go(3); }",
        "61",
    ),
];

#[test]
fn functions_in_variables() {
    for (source, printed) in PRINTED {
        assert_eq!(run(&lowered(source)).printed.concat(), *printed, "{source}");
    }
}

#[test]
fn wrong_functions_in_variables_are_one_error() {
    const ERRORS: &[(&str, &str)] = &[
        (
            "let mut f = |x: number| x; f = |x| x; print(f(1));",
            "always holds the same one: leave out 'mut'",
        ),
        (
            "let f = |x: number| x; f = |x| x;",
            "'f' always holds the same function",
        ),
        (
            "let f: func(number);",
            "always holds the same one: give it here",
        ),
        ("let f: func(number) -> number = 3;", "expected a function"),
        (
            "let f: func(number) -> number = |x| true;",
            "the closure should give a number, not a bool",
        ),
        (
            "func g(b: bool) -> number { 1 } let f: func(number) -> number = g;",
            "'g' takes a bool, not a number",
        ),
        ("let f = |x| x;", "nothing here says what 'x' is"),
        (
            "let f = || 1; let a = [f];",
            "a function can only be called",
        ),
        ("let f = || 1; print(f);", "a function can only be called"),
        (
            "let f = || 1; print(f == 1);",
            "a function can only be called",
        ),
        ("let f = || 1; print(f.x);", "a function has no fields"),
        (
            "func g(x: &number) {} let f = || 1; g(&f);",
            "a function can only be called",
        ),
        (
            "let f = { |x: number| x };",
            "a closure can only be kept with 'let'",
        ),
        (
            "func g<T>(x: &T) {} let f = || 1; g(&f);",
            "a function can only be called",
        ),
        (
            "func g<T>(x: T) {} let f = || 1; g(f);",
            "a function can only be called",
        ),
        (
            "struct S { x: number } func g(f: func()) { let s = S { x: f }; } g(|| {});",
            "a function can only be called",
        ),
        (
            "let f = |x: number| x; print(f(1, 2));",
            "takes 1 argument(s), but 2 were given",
        ),
        (
            "let f = |x: number| x; print(f(true));",
            "expected a number, found a bool",
        ),
        (
            "let a = [1, 2]; let f = || a[0]; let b = a; print(f());",
            "'a' is used after it was moved",
        ),
        (
            "let mut a = [1, 2]; let f = || { a[0] = 3; }; for x in a { f(); }",
            "this function may change 'a', which a 'for' loop iterates over",
        ),
        (
            "func g(n: &mut number, f: func()) { *n += 1; f(); } let mut n = 0; let f = || { n += 1; }; g(&mut n, f);",
            "'n' is borrowed in a call",
        ),
        (
            "let mut n = 0; let f = |x: &mut number| { *x += n; }; f(&mut n);",
            "'n' is borrowed in a call",
        ),
    ];
    for (source, message) in ERRORS {
        let found = errors(source);
        assert_eq!(found.len(), 1, "{source}\n{found:#?}");
        assert!(found[0].contains(message), "{source}\n{found:#?}");
    }
}
