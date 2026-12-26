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
    for (source, part) in cases {
        let found = errors(source);
        if found.len() != 1 || !found[0].contains(part) {
            wrong.push((source, found));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
