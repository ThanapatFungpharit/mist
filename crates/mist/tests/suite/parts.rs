//! Constants with parts, and those that functions compute (SEMANTICS.md S21).

use crate::{errors, lowered, run};

/// Programs, and what each prints.
pub const PRINTED: &[(&str, &str)] = &[
    // An array, at indices that are known and that aren't.
    (
        "const COSTS = [5, 7, 11]; func cost(i: number) -> number { COSTS[i] } \
         print(COSTS[2], \" \", COSTS.len); for i in 0..3 { print(\" \", cost(i)); }",
        "11 3 5 7 11",
    ),
    (
        "const GRID = [[1, 2], [3, 4], [5, 6]]; func at(x: number, y: number) -> number { \
         GRID[y][x] } let mut n = 0; for row in GRID { for x in row { n = n * 10 + x; } } \
         print(n, \" \", at(1, 2), \" \", GRID[1][0]);",
        "123456 6 3",
    ),
    // Structs, one in another, with an array inside.
    (
        "struct P { x: number, y: number } struct T { at: P, sizes: Array<number, 2>, name: str } \
         const ORIGIN = P { y: 2, x: 1 }; const T1 = T { name: \"t\", sizes: [8, 9], at: ORIGIN }; \
         func size(i: number) -> number { T1.sizes[i] } \
         let mut p = ORIGIN; p.x += 5; print(p.x, ORIGIN.x, T1.at.y, T1.name, size(1), T1.sizes[0]);",
        "612t98",
    ),
    // Each use of the value is a copy.
    (
        "const A = [1, 2]; let mut a = A; a[0] = 9; let b = A; print(a[0], b[0], A[0]); \
         func f(w: Array<number, 2>) -> number { let mut v = w; v[1] = 0; v[0] + v[1] } print(f(A), f(A), A[1]);",
        "911112",
    ),
    (
        "const T = (1, true, \"x\"); let (a, b, c) = T; if b { print(a, c, T.0); }",
        "1x1",
    ),
    // Enums with values.
    (
        "enum Shape { Circle(number), Box(number, number), None } \
         const SHAPES = [Shape::Box(2, 3), Shape::None, Shape::Circle(4)]; \
         func area(i: number) -> number { match copy(&SHAPES[i]) { Shape::Circle(r) => r, \
         Shape::Box(w, h) => w * h, Shape::None => 0 } } print(area(0), area(1), area(2));",
        "604",
    ),
    (
        "const START: Option<number> = Option::None; const NEXT = Option::Some(3); \
         func get(o: &Option<number>) -> number { if let Option::Some(n) = o { n } else { 7 } } \
         print(get(&START), get(&NEXT));",
        "73",
    ),
    // One in a closure, in a recursive function, and through other functions.
    (
        "const A = [3, 1, 2]; func each(f: func(number)) { for i in 0..3 { f(i); } } \
         func deep(n: number) -> number { if n == 0 { 0 } else { A[n % 3] + deep(n - 1) } } \
         func sum(v: &Array<number, 3>) -> number { v[0] + v[1] + v[2] } func all() -> number { sum(&A) } \
         each(|i| { print(A[i]); }); print(\" \", deep(4), \" \", all());",
        "312 7 6",
    ),
    // Lengths, defaults, other constants.
    (
        "const N = [4, 2]; const M = N[1] + 1; const ZERO = [0; M]; const LAST = N.len; \
         func f(v: Array<number, 2> = N, n: number = N[0]) -> number { v[1] * 10 + n } \
         let a: Array<number, M> = ZERO; print(a.len, LAST, f(), f([5, 6]));",
        "322464",
    ),
    // Functions.
    (
        "func square(n: number) -> number { n * n } const S = square(square(3)); print(S, S + 1);",
        "8182",
    ),
    (
        "const N = 8; func squares() -> Array<number, N> { let mut a = [0; N]; \
         for i in 0..N { a[i] = i * i; } a } const SQUARES = squares(); \
         func at(i: number) -> number { SQUARES[i] } print(SQUARES[7], \" \", at(3));",
        "49 9",
    ),
    (
        "func primes() -> Array<number, 5> { let mut found = [0; 5]; let mut n = 0; let mut x = 2; \
         next: while n < 5 { for i in 0..n { if x % found[i] == 0 { x += 1; continue next; } } \
         found[n] = x; n += 1; x += 1; } found } const P = primes(); \
         for p in P { print(p, \" \"); }",
        "2 3 5 7 11 ",
    ),
    (
        "struct V { x: number, y: number } impl V { func new(x: number) -> V { V { x, y: 0 } } \
         func grow(&mut self, by: number = 2) { self.x *= by; self.y += 1; } \
         func sum(&self) -> number { self.x + self.y } } \
         func make() -> V { let mut v = V::new(3); v.grow(); v.grow(5); v } \
         const A = make(); const B = make().sum(); print(A.x, \" \", A.y, \" \", B);",
        "30 2 32",
    ),
    (
        "func swap(a: &mut number, b: &mut number) { let t = *a; *a = *b; *b = t; } \
         func sort(v: Array<number, 4>) -> Array<number, 4> { let mut v = v; \
         for i in 0..4 { for j in i + 1..4 { if v[j] < v[i] { \
         let t = v[i]; v[i] = v[j]; v[j] = t; } } } v } \
         func pair() -> number { let mut a = 1; let mut b = 2; swap(&mut a, &mut b); a * 10 + b } \
         const V = sort([3, 1, 4, 2]); const P = pair(); print(V[0], V[1], V[2], V[3], \" \", P);",
        "1234 21",
    ),
    (
        "enum K { A, B } func pick(k: K, n: number) -> str { match k { K::A if n > 1 => \"many\", \
         K::A => \"one\", K::B => \"b\" } } const X = pick(K::A, 2); const Y = pick(K::A, 1); \
         const Z = pick(K::B, 0); print(X, Y, Z);",
        "manyoneb",
    ),
    (
        "func fact(n: number) -> number { if n <= 1 { return 1; } n * fact(n - 1) } \
         func f(n: number) -> number { match n { 0 | 1 => 10, 2..5 => 20, x => x } } \
         const F = fact(10); const G = [f(1), f(4), f(5)]; print(F, \" \", G[0], G[1], G[2]);",
        "3628800 10205",
    ),
    // One that uses a constant declared after it, through a function.
    (
        "const A = f(); func f() -> number { B + 1 } const B = 4; print(A);",
        "5",
    ),
    // Its first use is in a default, and its last on a path that a closure takes.
    (
        "const W = [2, 3]; func f(n: number, w: Array<number, 2> = W) -> number { w[n] } \
         func g(n: number) -> number { f(n) } print(g(0), g(1));",
        "23",
    ),
    // A variable or a parameter hides a constant.
    (
        "const A = [1, 2]; func f(A: number) -> number { A } \
         func g() -> number { let A = [7]; A[0] } const B = g(); print(f(5), g(), B, A[0]);",
        "5771",
    ),
    // Strings, content and nested arrays, in a loop over a constant.
    (
        "struct Job { name: str, needs: Array<number, 2> } \
         const JOBS = [Job { name: \"a\", needs: [1, 2] }, Job { name: \"b\", needs: [3, 4] }]; \
         func total(i: number) -> number { let mut n = 0; for x in JOBS[i].needs { n += x; } n } \
         for i in 0..JOBS.len { print(JOBS[i].name, total(i)); }",
        "a3b7",
    ),
    // `[e; N]` copies what it repeats.
    (
        "struct P { x: number } let mut g = [[0; 3]; 2]; g[1][2] = 5; let mut p = [P { x: 1 }; 2]; \
         p[0].x = 4; let row = [7, 8]; let r = [row; 2]; const G = [[1; 2]; 2]; \
         let n = 1; print(g[0][2], g[1][2], p[0].x, p[1].x, r[1][n], G[n][n]);",
        "054181",
    ),
    (
        "let mut v = [Option::Some([1, 2]); 2]; v[0] = Option::None; print(v[1].is_some());",
        "true",
    ),
    // Constants of a type.
    (
        "struct Tank { level: number } impl Tank { const MAX = 100; const SIZES = [1, 2, 3]; \
         const START: Tank = Tank { level: Tank::MAX / 2 }; \
         func fill(&self) -> number { self.level / Tank::MAX } \
         func size(i: number) -> number { Tank::SIZES[i] } } \
         let t = Tank::START; print(t.fill(), \" \", Tank::size(1), Tank::SIZES[2], Tank::SIZES.len); \
         for s in Tank::SIZES { print(s); } \
         func last(v: &Array<number, 3>) -> number { v[2] } print(\" \", last(&Tank::SIZES), Tank::START.level);",
        "0.5 233123 350",
    ),
    (
        "enum Mode { Slow, Fast } impl Mode { const USUAL = Mode::Fast; const LIMIT = 5; } \
         func f(m: Mode) -> str { match m { Mode::USUAL => \"usual\", _ => \"other\" } } \
         func g(n: number) -> str { match n { Mode::LIMIT => \"limit\", _ => \"no\" } } \
         const N = Mode::LIMIT + 1; const F = g(5); let a = [0; Mode::LIMIT]; \
         print(f(Mode::Fast), f(Mode::Slow), g(5), g(4), N, F, a.len);",
        "usualotherlimitno6limit5",
    ),
    (
        "func sum<const N>(v: Array<number, N>) -> number { let mut s = 0; for x in v { s += x; } s } \
         const S = sum([1, 2, 3]); print(S);",
        "6",
    ),
];

#[test]
fn constants_with_parts_print_what_variables_would() {
    let mut wrong = Vec::new();
    for (source, printed) in PRINTED {
        let found = run(&lowered(source)).printed.concat();
        if found != *printed {
            wrong.push((source, found));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn wrong_constants_are_one_error() {
    let cases: &[(&str, &str)] = &[
        (
            "const A = [1, 2]; A[0] = 3;",
            "cannot assign to immutable constant 'A'",
        ),
        (
            "const A = [1, 2]; print(A[2]);",
            "index 2 is out of range for Array<number, 2>",
        ),
        (
            "const A = [1, 2]; const B = A[2]; print(B);",
            "this index is outside of the array",
        ),
        (
            "const A = [1, true]; print(A[0]);",
            "array elements have different types",
        ),
        (
            "const A = [1, 2]; let b: Array<number, A> = [1]; print(b[0]);",
            "found an array",
        ),
        (
            "func f() -> number { print(1); 2 } const A = f(); print(A);",
            "this call isn't constant: what the function does at 1:22 needs the program to run",
        ),
        (
            "func f() -> number { @time } const A = f(); print(A);",
            "what the function does at 1:22 needs the program to run",
        ),
        (
            "func f() -> number { let mut n = 0; while true { n += 1; } n } const A = f(); print(A);",
            "this call doesn't end, or takes too long for a constant",
        ),
        (
            "func f(n: number) -> number { f(n + 1) } const A = f(0); print(A);",
            "this call doesn't end, or takes too long for a constant",
        ),
        (
            "func f() -> number { if true { stop(); } 1 } const A = f(); print(A);",
            "it stops the program",
        ),
        (
            "func f(n: number) -> number { n } const A = f(true); print(A);",
            "expected a number, found a bool",
        ),
        (
            "const A = f(); func f() -> number { A + 1 } print(A);",
            "constant 'A' is defined by itself",
        ),
        (
            "const A = f(); func f() -> number { B } const B = A; print(A);",
            "constants 'A', 'B' are defined by each other",
        ),
        (
            "const A = (1, 2); match 1 { A => {} _ => {} }",
            "a constant with parts isn't a pattern",
        ),
        ("const A = [null]; print(1);", "this isn't constant"),
        (
            "enum E { A } impl E { const A = 1; }",
            "'E::A' is already a variant",
        ),
        (
            "struct S { x: number } impl S { const A = 1; const A = 2; }",
            "'S::A' is already declared",
        ),
        (
            "struct S { x: number } impl S { const A = 1; func A() {} }",
            "'S::A' is already a function",
        ),
        (
            "struct S<T> { x: T } impl S<T> { const A = 1; }",
            "'S' is generic, and a constant has one value for all: declare 'A' outside of 'impl'",
        ),
        (
            "struct S { x: number } impl S { const A = 1; } print(S::B);",
            "'S' is a struct, which has no variants, and no constant 'B'",
        ),
        (
            "struct S { x: number } impl S { const A = 1; } match 1 { S::A(x) => print(x), _ => {} }",
            "'S::A' is a constant: leave out the '(…)'",
        ),
    ];
    let mut wrong = Vec::new();
    for (source, part) in cases {
        let found = errors(source);
        if found.len() != 1 || !found[0].contains(part) {
            wrong.push((source, found));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
