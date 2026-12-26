//! Comparing and updating values with parts (GRAMMAR.md D37, SEMANTICS.md S5, S37).

use crate::{errors, lowered, run};

/// Programs, and what each prints.
pub const PRINTED: &[(&str, &str)] = &[
    // `==` goes part by part.
    (
        "struct P { x: number, y: number } struct L { a: P, b: P, name: str } \
         let p = P { x: 1, y: 2 }; let q = P { x: 1, y: 3 }; \
         let l = L { a: p, b: q, name: \"l\" }; \
         func same(a: &L, b: &L) -> bool { *a == *b } \
         let m = L { a: P { x: 1, y: 2 }, b: P { x: 1, y: 3 }, name: \"l\" }; \
         print(l.a == l.b, l.a != l.b, l.a == P { x: 1, y: 2 }, same(&l, &m), l == m);",
        "falsetruetruetruetrue",
    ),
    (
        "let a = [1, 2, 3]; let b = [1, 2, 4]; let n = 2; let mut c = copy(&b); c[n] = 3; \
         let g = [[1, 2], [3, 4]]; print(a == b, a == c, a != b, g[0] == [1, 2], g == [[1, 2], [3, 5]]); \
         if a == c and a != b { print(\"!\"); } print((1, true) == (1, true), (a == c) == true);",
        "falsetruetruetruefalse!truetrue",
    ),
    (
        "struct P { x: number, y: number } let mut v: Vec<P, 2> = Vec::new(); v.push(P { x: 1, y: 2 }); \
         print(v.contains(P { x: 1, y: 2 }), v.contains(P { x: 1, y: 3 }));",
        "truefalse",
    ),
    // Only the values of the same variant count.
    (
        "enum S { C(number), R(number, number), E } func is(a: &S, b: &S) -> bool { *a == *b } \
         print(is(&S::C(1), &S::C(1)), is(&S::C(1), &S::C(2)), is(&S::C(1), &S::R(1, 1)), \
         is(&S::R(1, 2), &S::R(1, 2)), is(&S::R(1, 2), &S::R(1, 3)), is(&S::E, &S::E)); \
         let o = Option::Some(3); print(o == Option::None, o == Option::Some(3), o != Option::None);",
        "truefalsefalsetruefalsetruefalsetruetrue",
    ),
    // The left side is what it was before the right side ran.
    (
        "func f(v: &mut Array<number, 2>) -> number { v[0] = 9; 1 } let mut v = [1, 2]; \
         print(v == [f(&mut v), 2], v[0]);",
        "true9",
    ),
    // Defaults of fields.
    (
        "const WIDE = 8; struct Style { size: number = WIDE, bold: bool = false, name: str, \
         at: Array<number, 2> = [1, 2], unit: Unit = null } \
         let mut s = Style { name: \"a\" }; s.at[0] = 5; let t = Style { name: \"b\", bold: true }; \
         print(s.size, s.bold, s.at[0], t.at[0], t.bold, t.unit == null, Style { size: 1, name: \"c\" }.size);",
        "8false51truetrue1",
    ),
    (
        "struct Box<T> { item: T, count: number = 2, more: Option<T> = Option::None } \
         let b = Box { item: true }; let c: Box<number> = Box { item: 4, more: Option::Some(1) }; \
         print(b.item, b.count, b.more.is_some(), c.more.is_some());",
        "true2falsetrue",
    ),
    // `..p` gives the rest.
    (
        "struct P { x: number, y: number, z: number = 7 } let p = P { x: 1, y: 2 }; \
         let q = P { y: 5, ..p }; print(p.x, q.x, q.y, q.z, P { x: 0, ..P { x: 3, y: 4 } }.y);",
        "11574",
    ),
    (
        "struct T { name: str, sizes: Array<number, 2> } let t = T { name: \"t\", sizes: [1, 2] }; \
         let u = T { sizes: [3, 4], ..t }; let v = T { name: \"v\", ..t }; print(u.name, u.sizes[1], v.name, v.sizes[1]);",
        "t4v2",
    ),
    (
        "struct P { x: number, y: number } func bump(p: &mut P) -> number { p.y += 1; p.x } \
         let mut p = P { x: 1, y: 2 }; let q = P { x: bump(&mut p), ..p }; print(q.x, q.y);",
        "13",
    ),
    (
        "struct Pair<T> { a: T, b: T } let p = Pair { a: 1, b: 2 }; let q = Pair { a: 3, ..p }; print(q.a, q.b);",
        "32",
    ),
    // Several places at once: the values come first, and the places in order.
    (
        "let mut a = 1; let mut b = 2; (a, b) = (b, a); print(a, b); let mut v = [5, 6, 7]; \
         let mut i = 0; (v[0], v[2]) = (v[2], v[0]); print(v[0], v[2]); (i, v[i]) = (1, 9); print(i, v[0], v[1]); \
         let mut ok = false; (_, (v[2], ok)) = ([1, 2], (3, true)); print(v[2], ok);",
        "21751793true",
    ),
    (
        "let mut a = [1, 2]; let mut b = [3, 4]; (a, b) = (b, a); print(a[0], a[1], b[0], b[1]); \
         func two() -> (number, bool) { (7, true) } let x: number; let y: bool; (x, y) = two(); print(x, y); \
         struct P { x: number, y: number } let mut p = P { x: 1, y: 2 }; (p.x, p.y) = (p.y, p.x); print(p.x, p.y);",
        "34127true21",
    ),
    // `loop`, which is still a name.
    (
        "let mut n = 1; loop { n *= 2; if n > 50 { break; } } print(n); \
         let first = loop { n -= 1; if n == 60 { continue; } if n % 7 == 0 { break n; } }; print(first); \
         let loop = 3; print(loop + 1); if loop == 3 { print(loop); }",
        "646343",
    ),
    (
        "func search(v: &Array<number, 3>) -> Option<number> { let mut i = 0; loop { if i == v.len { break Option::None; } \
         if v[i] > 4 { break Option::Some(i); } i += 1; } } \
         print(search(&[1, 5, 2]).unwrap_or(9), search(&[1, 2, 3]).unwrap_or(9));",
        "19",
    ),
    (
        "let r = outer: loop { let mut k = 0; loop { k += 1; for j in 0..5 { if j * k == 12 { let found = (j, [k, 1]); break outer found; } } } }; \
         print(r.0, r.1[0]); let mut c = 0; let end = 5; let e = loop { c += 1; if c > end { break end; } }; print(e); \
         w: while true { loop { break w; } } let mut z: number; loop { z = 4; break; } print(z);",
        "4354",
    ),
    (
        "func forever() -> number { let mut n = 0; loop { n += 1; if n == 9 { return n; } } } print(forever()); \
         let mut v = [1, 2]; let mut n = 0; let w = loop { n += 1; v[0] = n; if n == 3 { break copy(&v); } }; v[0] = 0; print(w[0]);",
        "93",
    ),
    (
        "func bits(n: number) -> number { let mut k = 0; let mut m = 1; loop { if m >= n { break k; } (k, m) = (k + 1, m * 2); } } \
         const L = bits(100); print(L);",
        "7",
    ),
    // Arguments with names: evaluated as they are written.
    (
        "func aim(x: number, y: number = 2, fire: bool = false, power: number = 9) { print(x, y, fire, power, \" \"); } \
         aim(1); aim(1, fire: true); aim(1, power: 3, y: 4); aim(power: 0, x: 5); \
         func say(n: number) -> number { print(n, \"!\"); n } aim(fire: say(1) == 1, x: say(2));",
        "12false9 12true9 14false3 52false0 1!2!22true9 ",
    ),
    (
        "struct P { x: number } impl P { func new(x: number = 1, twice: bool = false) -> P { P { x: if twice { x * 2 } else { x } } } \
         func add(&mut self, by: number, times: number = 1) { self.x += by * times; } } \
         let mut p = P::new(twice: true); p.add(times: 3, by: 2); print(p.x);",
        "8",
    ),
    (
        "func fill(v: &mut Array<number, 3>, from: number, step: number = 1) { for i in 0..3 { v[i] = from + i * step; } } \
         let mut v = [0; 3]; fill(from: 5, v: &mut v); print(v[2]); fill(step: 2, v: &mut v, from: v[2]); print(v[2]); \
         func each<T, const N>(v: &Array<T, N>, f: func(T) -> number, from: number = 0) -> number { let mut t = from; for x in v { t += f(x); } t } \
         print(each(from: 100, f: |x| x * 2, v: &v));",
        "711154",
    ),
    (
        "func area(w: number, h: number = 2) -> number { w * h } const A = area(h: 5, w: 3); const B = area(w: 4); print(A, B);",
        "158",
    ),
    // Functions in functions.
    (
        "func total(v: &Array<number, 3>) -> number { let mut t = 0; for x in v { t += half(square(x)); } \
         func square(x: number) -> number { x * x } inline func half(x: number) -> number { x / 2 } t } \
         func half(x: number) -> number { x / 20 } print(total(&[2, 4, 6]), half(20));",
        "281",
    ),
    (
        "func f(n: number) -> number { func g(n: number) -> number { func h(n: number) -> number { n + 1 } if n > 3 { h(n) } else { g(n + 1) } } \
         if n > 0 { func k() -> number { 100 } return g(n) + k(); } 0 } print(f(1), f(0));",
        "1050",
    ),
    (
        "func sum<T, const N>(v: &Array<T, N>, f: func(T) -> number) -> number { func add<A>(a: A, b: A) -> A { a + b } \
         func one(x: number) -> number { x } let mut t = 0; for x in v { t = add(t, one(f(x))); } t } \
         print(sum(&[1, 2], |x| x * 2), sum(&[true], |x| 5));",
        "65",
    ),
    (
        "struct P { x: number } impl P { func far(&self) -> number { func twice(x: number) -> number { x * 2 } apply(self.x, twice) } } \
         func apply(x: number, f: func(number) -> number) -> number { f(x) } print(P { x: 4 }.far()); \
         func c() -> number { func d() -> number { 6 } d() } const C = c(); print(C);",
        "86",
    ),
    // Names for types.
    (
        "struct Position { x: number, y: number } type Cell = Position; type Grid = Array<Array<Cell, W>, 2>; const W = 2; type Pair<T> = (T, T); \
         struct Position2 { x: number } type P = Position2; func far(p: P, by: Pair<number>) -> number { p.x + by.0 * by.1 } \
         let c: Cell = Position { x: 1, y: 2 }; let mut g: Grid = [[c; W]; 2]; g[1][0].x = 7; \
         let type = P { x: g[1][0].x }; print(type.x, far(type, (2, 3)), g[0][1].y);",
        "7132",
    ),
    (
        "enum Side { Left, Right } type S = Side; struct Two<T, const N> { a: Array<T, N>, n: number } \
         impl Two<T, N> { func new(x: T) -> Two<T, N> { Two { a: [x; N], n: N } } func size(&self) -> number { self.n } } \
         type Four<T> = Two<T, 4>; type Bits = Four<bool>; func of<T>(v: &Four<T>) -> T { v.a[3] } \
         print(Bits::new(true).size(), Four::<number>::new(9).a[3], of(&Bits::new(true))); \
         match S::Right { S::Left => print(0), S::Right => print(2) } let s = Two { a: [5], n: 1 }; print(s.a[0]);",
        "49true25",
    ),
    (
        "struct V { x: number, y: number } type W = V; type Maybe = Option<W>; let m: Maybe = Option::Some(W { x: 3, y: 4 }); \
         if let Option::Some(W { x, y }) = m { print(x * y); } type T = bool; \
         func same<T>(x: T) -> T { let y: T = x; y } print(same(5));",
        "125",
    ),
    // Ranges and parts of arrays.
    (
        "func sum(r: &Range) -> number { let mut t = 0; for i in r { t += i; } t } func f(n: number) -> Range { 1..n } \
         let mut r = 0..4; for i in r { r.end = 2; print(i); } print(\" \", sum(&r), sum(&f(5)), (2..7).end); \
         print(\" \", r.contains(1), r.contains(2), (0..0).is_empty(), r == (0..2)); for i in r step 0.5 { print(\" \", i); }",
        "0123 1107 truefalsetruetrue 0 0.5 1 1.5",
    ),
    (
        "struct P { x: number, y: Array<number, 2> } let mut a = [1, 2, 3, 4, 5]; const N = 2; let b = a[1..4]; a[2] = 9; \
         let c = a[N..=3]; print(b[0], b[1], b[2], b.len, c[0], c[1], c.len, a[..N][1], a[3..][1]); \
         let ps = [P { x: 1, y: [2, 3] }, P { x: 4, y: [5, 6] }, P { x: 7, y: [8, 9] }]; let q = ps[1..]; \
         print(\" \", q[1].y[0], ps[1..][..1][0].x, ps[0].y[1..][0]); for p in ps[..2] { print(p.x); }",
        "234394225 84314",
    ),
    (
        "func ends<const N>(v: &Array<number, N>) -> number { let h = v[N - 2..]; h[0] * h[1] } \
         func total(v: &Array<number, 2>) -> number { v[0] + v[1] } let v = [3, 4, 5, 6]; print(ends(&v), total(&v[1..3]));",
        "309",
    ),
    (
        "const R = 1..4; const V = [5, 6, 7, 8]; const W = V[1..3]; func t() -> number { let mut n = 0; for i in R { n += i; } n } \
         const T = t(); let mut i = R.start; print(R.end, W[0], W[1], T, i); for x in W { print(x); }",
        "4676167",
    ),
    // All of it in constants.
    (
        "struct P { x: number, y: number = 3 } const A = P { x: 1 }; const B = P { x: 2, ..A }; \
         const SAME = A == P { y: 3, x: 1 }; const OTHER = A != B; print(A.y, B.x, B.y, SAME, OTHER);",
        "323truetrue",
    ),
    (
        "struct P { x: number = 4 } const P1 = P {}; const N = P1.x; let a = [0; N]; print(a.len, P {}.x);",
        "44",
    ),
];

#[test]
fn conveniences_print_what_they_stand_for() {
    let mut wrong = Vec::new();
    for (source, printed) in PRINTED {
        let found = run(&lowered(source)).printed.concat();
        if found != *printed {
            wrong.push((source, found));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

const WRONG_LOOPS: &[(&str, &str)] = &[
    (
        "let mut a = 1; let mut b = true; (a, b) = (2, 3); print(a, b);",
        "expected a bool, found a number",
    ),
    (
        "let mut a = 1; let mut b = 2; (a, b) = (2, 3, 4); print(a, b);",
        "expected a tuple of 2 parts, found a (number, number, number)",
    ),
    (
        "let a = 1; let mut b = 2; (a, b) = (2, 3); print(a, b);",
        "'a'",
    ),
    (
        "let x = while true { break 3; };",
        "only a 'loop' has a value",
    ),
    (
        "let x = loop { if @time > 3 { break 3; } break true; }; print(x);",
        "the values of a 'loop' have different types: a number and a bool",
    ),
    (
        "let x = loop { if @time > 3 { break 3; } break; }; print(x);",
        "different types: a number and '()'",
    ),
    ("loop { break x; }", "'x'"),
    (
        "while true { break x; }",
        "no loop around this has the label 'x'",
    ),
    ("break 4;", "'break' outside of a loop"),
    (
        "let v = [1]; loop { let w = v; print(w[0]); }",
        "moved in a loop",
    ),
    (
        "func f(a: number, b: number = 1) { print(a, b); } f(1, c: 2);",
        "'f' has no parameter 'c'",
    ),
    (
        "func f(a: number, b: number = 1) { print(a, b); } f(1, a: 2);",
        "'a' is given twice",
    ),
    (
        "func f(a: number, b: number = 1) { print(a, b); } f(b: 2);",
        "'f' also needs 'a'",
    ),
    (
        "func f(a: number, b: number = 1) { print(a, b); } f(1, b: true);",
        "expected a number, found a bool",
    ),
    (
        "func f<T>(a: T, b: T) { print(1); } f(b: 1);",
        "'f' also needs 'a'",
    ),
    (
        "func f(a: number) { print(a); } f(1, 2, a: 3);",
        "'f' takes 1 argument(s), but 3 were given",
    ),
    ("print(max(1, b: 2));", "'b:' names a parameter"),
    (
        "enum E { V(number) } let e = E::V(a: 1);",
        "'a:' names a parameter",
    ),
    (
        "func f(g: func(number)) { g(x: 1); } f(|x| { print(x); });",
        "'x:' names a parameter",
    ),
    (
        "type A = Foo; let x: A = 1; let y: A = 2; print(x, y);",
        "unknown type 'Foo'",
    ),
    (
        "type A = &number; func f(x: A) { print(*x); } f(&1);",
        "reference types are only allowed",
    ),
    (
        "struct S { x: number } type S = number; let x = S { x: 1 }; print(x.x);",
        "type 'S' is already declared",
    ),
    (
        "type number = bool; print(1);",
        "'number' is a built-in type",
    ),
    (
        "struct S { x: number } type A = S; impl A { func f() { } } print(1);",
        "'A' stands for another type",
    ),
    (
        "let r = 0..=3; print(1);",
        "a range that is a value leaves out its end",
    ),
    (
        "let r = true..3; print(1);",
        "a range needs numbers, found a bool",
    ),
    (
        "struct Range { a: number } let r = 0..3; print(1);",
        "has its own type of that name",
    ),
    (
        "for x, i in (0..3) { print(x, i); }",
        "a range has no index",
    ),
    (
        "let r = 0..3; for x, i in r { print(x, i); }",
        "a range has no index",
    ),
    ("let a = [1, 2, 3]; let r = 0..2; print(a[r]);", "Range"),
    (
        "let a = [1, 2, 3]; let b = a[1..4]; print(b[0]);",
        "this goes up to 4, but the array has 3 element(s)",
    ),
    (
        "let a = [1, 2, 3]; let b = a[2..2]; print(b[0]);",
        "there is no element from 2 up to 2",
    ),
    (
        "let a = [1, 2, 3]; let n = 2; let b = a[..n]; print(b[0]);",
        "must be known when the program is compiled",
    ),
    (
        "let a = [1, 2, 3]; let b = a[0.5..2]; print(b[0]);",
        "whole numbers of at least 0",
    ),
    (
        "let a = 5; let b = a[0..2]; print(b[0]);",
        "only an array has parts",
    ),
    (
        "func f() { let x = 1; func g() -> number { x } print(g(), x); } f();",
        "unknown name 'x'; a function in another sees nothing",
    ),
    (
        "func f() { func g() { print(1); } g(); } f(); g();",
        "unknown function 'g'",
    ),
    (
        "func f() { { func g() { print(1); } g(); } g(); } f();",
        "unknown function 'g'",
    ),
    (
        "func f() { func g() { print(1); } g(); func g() { print(2); } } f();",
        "'f::g'",
    ),
    (
        "func f() { func sqrt(x: number) -> number { x } print(sqrt(1)); } f();",
        "'sqrt' is a built-in function",
    ),
    (
        "func f<T>(x: T) { func g(y: T) { print(1); } g(x); } f(1);",
        "'T'",
    ),
];

#[test]
fn wrong_uses_are_one_error() {
    let cases: &[(&str, &str)] = &[
        (
            "struct P { b: bool, u: number } let p = P { b: true, u: 1 }; print(p == 1);",
            "cannot compare a P with a number",
        ),
        (
            "struct P { u: () } let p = P { u: () }; print(p == p);",
            "values of type P cannot be compared with '==': it holds '()'",
        ),
        (
            "let v: Vec<number, 2> = Vec::new(); print(v == v);",
            "values of type Vec<number, 2> cannot be compared with '=='",
        ),
        (
            "struct P { x: number = true }",
            "expected a number, found a bool",
        ),
        ("struct P { x: number = @time }", "this isn't constant"),
        (
            "struct P { x: number = 1, y: number } let p = P {}; print(p.x);",
            "missing field(s) 'y' in 'P'",
        ),
        (
            "struct P { x: number } let p = P { ..3 }; print(p.x);",
            "'..' takes the other fields from a P, found a number",
        ),
        (
            "struct T { s: Array<number, 2>, n: number } let t = T { s: [1, 2], n: 1 }; let u = T { n: 2, ..t }; print(u.n, t.n);",
            "'t' is used after it was moved",
        ),
        (
            "struct T { s: Array<number, 2>, n: number } func f(t: &T) -> T { T { n: 2, ..*t } } print(f(&T { s: [1, 2], n: 1 }).n);",
            "cannot move a value out of a reference",
        ),
    ];
    let mut wrong = Vec::new();
    for (source, part) in cases.iter().chain(WRONG_LOOPS) {
        let found = errors(source);
        if found.len() != 1 || !found[0].contains(part) {
            wrong.push((source, found));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
