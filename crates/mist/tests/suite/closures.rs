//! Functions in variables, and as results (SEMANTICS.md S47 and S48).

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
    // Functions that give functions (S48): each call has variables of its own.
    (
        "func adder(n: number) -> func(number) -> number { |x| x + n } let a = adder(3); let b = adder(10); print(a(1), \" \", b(1), \" \", a(2)); \
         func counter() -> func() -> number { let mut n = 0; || { n += 1; n } } let c = counter(); let d = counter(); c(); c(); d(); print(\" \", c(), d()); \
         func map<T, U, const N>(a: &Array<T, N>, f: func(T) -> U) -> Array<U, N> { let mut out = [f(a[0]); N]; for i in 1..N { out[i] = f(a[i]); } out } \
         let m = map(&[1, 2, 3], adder(5)); print(\" \", m[0], m[1], m[2]); let e = map(&map(&[1, 2], adder(1)), adder(2)); print(\" \", e[0], e[1]); \
         for i in 0..3 { let f = adder(i * 10); print(\" \", f(i)); }",
        "4 11 5 32 678 45 0 11 22",
    ),
    // Chains of them, one made of others, and one that uses an array.
    (
        "func adder(n: number) -> func(number) -> number { |x| x + n } func add2() -> func(number) -> number { adder(2) } func more() -> func(number) -> number { let f = add2(); let k = 100; |x| f(x) + k } \
         func compose<A, B, C>(f: func(A) -> B, g: func(B) -> C) -> func(A) -> C { |x| g(f(x)) } let two = add2(); let far = more(); print(two(1), \" \", far(1)); \
         let mut scale = 2; let both = compose(adder(1), |x| x * scale); print(\" \", both(4)); scale = 10; print(\" \", both(4)); let odd = compose(both, |x| x > 45); print(\" \", odd(4)); \
         func table(n: number) -> func(number) -> number { let mut t = [0; 4]; for i in 0..4 { t[i] = i * n; } |i| { t[i] += 1; t[i] } } \
         let t = table(7); let u = table(rand(0)); t(1); print(\" \", t(1), \" \", t(3), \" \", u(2)); func double(x: number) -> number { x * 2 } func pick() -> func(number) -> number { double } let p = pick(); print(\" \", p(21));",
        "3 103 10 50 true 9 22 1 42",
    ),
    // From a method, a generic function, more than one `return`, and in a function.
    (
        "struct P { x: number } impl P { func by(&self) -> func(number) -> number { let own = self.x; |n| n * own } func new(x: number) -> P { P { x } } } let p = P::new(4); let by = p.by(); print(by(3)); \
         func konst<T>(x: T) -> func() -> T { || x } let yes = konst(true); let six = konst(6); print(\" \", yes(), six()); \
         func early(b: bool) -> func(number) { let mut n = 1; let f = |x: number| { n += x; print(\" \", n); }; if b { n = 50; return f; } f } let q = early(true); q(1); q(1); let r = early(false); r(1); \
         func use_it(n: number) -> number { let f = konst(n); let g = konst(n * 2); f() + g() } print(\" \", use_it(1), use_it(2)); let nothing = early; let s = nothing(false); s(7);",
        "12 true6 51 52 2 36 8",
    ),
    // From a trait, given to recursive functions, and with structs, arrays and an `Option`.
    (
        "trait Rule { func test(&self) -> func(number) -> bool; } struct Above { n: number } \
         impl Rule for Above { func test(&self) -> func(number) -> bool { let n = self.n; |x| x > n } } \
         func ok<R: Rule>(r: &R, x: number) -> bool { let t = r.test(); t(x) } print(ok(&Above { n: 3 }, 4), \" \"); \
         func walk(n: number, f: func(number)) { if n > 0 { f(n); walk(n - 1, f); } } \
         func tell(sep: str) -> func(number) { let mut count = 0; |x| { count += 1; print(x, sep, count, \" \"); } } \
         let l = tell(\":\"); walk(3, l); walk(2, l); \
         func depth(n: number) -> number { let g = add(n); if n > 0 { g(depth(n - 1)) } else { 0 } } func add(k: number) -> func(number) -> number { |x| x + k } print(depth(4));",
        "true 3:1 2:2 1:3 2:4 1:5 10",
    ),
    (
        "struct Pt { x: number, y: number } func near(ps: Array<Pt, 3>, r: number) -> func(number, number) -> number { \
         |x, y| { let mut c = 0; for p in ps { if hypot(p.x - x, p.y - y) < r { c += 1; } } c } } \
         let q = near([Pt { x: 1, y: 1 }, Pt { x: 5, y: 5 }, Pt { x: 1, y: 2 }], 2); print(q(1, 1), q(5, 4), q(9, 9)); \
         func each<const N>(a: Array<number, N>) -> func() -> Option<number> { let mut i = 0; || { if i == N { return Option::None; } i += 1; Option::Some(a[i - 1]) } } \
         let next = each([4, 5, 6]); while let Option::Some(v) = next() { print(\" \", v); }",
        "210 4 5 6",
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

#[test]
fn wrong_functions_as_results_are_one_error() {
    const ERRORS: &[(&str, &str)] = &[
        (
            "func f(b: bool) -> func(number) -> number { if b { return |x| x; } |x| x + 1 } let g = f(true); print(g(1));",
            "'f' gives another function elsewhere",
        ),
        (
            "func f(a: &Array<number, 2>) -> func(number) -> number { |i| a[i] } let g = f(&[1, 2]); print(g(1));",
            "uses 'a', a reference that ends with the call",
        ),
        (
            "func f() -> func() { f() } let g = f(); g();",
            "'f' never comes to a function",
        ),
        (
            "func f() -> func() { g() } func g() -> func() { let x = f(); x } f();",
            "'f' never comes to a function",
        ),
        (
            "func f() -> func(number) { || { } } f();",
            "the closure takes 0 argument(s), but is called with 1",
        ),
        ("func f() -> func(number) { 3 } f();", "expected a function"),
        (
            "func f() -> func(number) { } f();",
            "must return a function on every path",
        ),
        (
            "func f() -> func() -> number { || 1 } let mut g = f();",
            "always holds the same one: leave out 'mut'",
        ),
        (
            "func f() -> func() -> number { || 1 } let g = [f()];",
            "a function can only be called",
        ),
        (
            "func f() -> func() -> number { || 1 } let g: number = f();",
            "a function can only be called",
        ),
        (
            "func f() -> func() -> number { || 1 } let g = f(); print(g(3));",
            "takes 0 argument(s), but 1 were given",
        ),
        (
            "func f(g: func()) -> func() { g } func both(n: &mut number, g: func()) { g(); } let mut n = 0; let h = f(|| { n += 1; }); both(&mut n, h);",
            "'n' is borrowed in a call",
        ),
        (
            "func f(u: Unit) -> func() { || u.move(1, 2) } ubind @poly as u { let go = f(u); go(); }",
            "controls its unit 'u'",
        ),
    ];
    for (source, message) in ERRORS {
        let found = errors(source);
        assert!(!found.is_empty(), "{source}");
        assert!(found[0].contains(message), "{source}\n{found:#?}");
        let count = if source.contains("func g()") { 2 } else { 1 };
        assert_eq!(found.len(), count, "{source}\n{found:#?}");
    }
}
