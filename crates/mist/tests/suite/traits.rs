//! Traits, functions of built-in types, operators and `for` over a program's types
//! (GRAMMAR.md D44, SEMANTICS.md S43 to S46).

use crate::{errors, lowered, run};

/// Programs, and what each prints.
pub const PRINTED: &[(&str, &str)] = &[
    (
        "trait Shape { func area(&self) -> number; func twice(&self) -> number { self.area() * 2 } } \
         struct Square { side: number } struct Rect { w: number, h: number } \
         impl Shape for Square { func area(&self) -> number { self.side ** 2 } } \
         impl Shape for Rect { func area(&self) -> number { self.w * self.h } func twice(&self) -> number { 1 } } \
         func larger<A: Shape, B: Shape>(a: &A, b: &B) -> number { max(a.area(), b.area()) } \
         let s = Square { side: 3 }; let r = Rect { w: 2, h: 5 }; \
         print(s.area(), \" \", s.twice(), \" \", r.twice(), \" \", larger(&s, &r), \" \", Square::twice(&s));",
        "9 18 1 10 18",
    ),
    // `Self`, functions without `self`, and types that take others.
    (
        "trait Zero { func zero() -> Self; func is_zero(&self) -> bool; func pair() -> (Self, Self) { (Self::zero(), Self::zero()) } } \
         struct V { x: number } impl Zero for V { func zero() -> Self { Self { x: 0 } } func is_zero(&self) -> bool { self.x == 0 } } \
         enum Side { Left, Right } impl Zero for Side { func zero() -> Side { Self::Left } \
         func is_zero(&self) -> bool { match *self { Self::Left => true, Self::Right => false } } } \
         func make<T: Zero>() -> T { T::zero() } let v: V = make(); let s = Side::Right; let (a, b) = V::pair(); \
         print(v.x, v.is_zero(), s.is_zero(), a.x + b.x);",
        "0truefalse0",
    ),
    (
        "trait Sized2 { func size(&self) -> number; func half(&self) -> number { self.size() / 2 } } trait Mark { } \
         struct Stack<T, const N> { items: Array<T, N>, len: number } \
         impl Sized2 for Stack<T, N> { func size(&self) -> number { self.len + N } } impl Mark for Stack<T, N> { } \
         impl Stack<T, N> { func new(x: T) -> Self { Self { items: [x; N], len: 1 } } func again(x: T) -> Self { Self::new(x) } } \
         func show<S: Sized2 + Mark>(s: &S) -> number { s.half() } \
         struct Box2<T: Mark> { inner: T } let s: Stack<bool, 3> = Stack::again(true); print(show(&s)); \
         let b = Box2 { inner: s }; print(b.inner.size());",
        "24",
    ),
    // The words are still names.
    (
        "let trait = 2; let Self = 3; struct T { trait: number } let t = T { trait: trait }; print(t.trait + Self);",
        "5",
    ),
    (
        "trait Scale { func by(&mut self, n: number); func map(&self, f: func(number) -> number) -> number; \
         func put<U>(&self, u: U) -> U { u } } struct P { x: number } \
         impl Scale for P { func by(&mut self, n: number) { self.x *= n; } func map(&self, f: func(number) -> number) -> number { f(self.x) } } \
         let mut p = P { x: 2 }; p.by(5); print(p.x, p.map(|x| x + 1), p.put(true));",
        "1011true",
    ),
    // Functions of built-in types (S44).
    (
        "impl number { const TEN = 10; func half(self) -> number { self / 2 } func add_to(&mut self, n: number) { *self += n; } func of(b: bool) -> number { if b { 1 } else { 0 } } } \
         impl bool { func word(self) -> str { if self { \"yes\" } else { \"no\" } } } \
         let mut x = 6; x.add_to(x.half()); print(x, \" \", 5.half(), \" \", (x + 1).half().half(), \" \", (x > 3).word(), \" \", number::of(true), number::half(8), number::TEN);",
        "9 2.5 2.5 yes 1410",
    ),
    (
        "impl Array<T, N> { func first(&self) -> T { self[0] } func fill(&mut self, x: T) { for i in 0..N { self[i] = x; } } func size() -> number { N } } \
         impl Vec<T, CAP> { func top(&self) -> T { self[self.len - 1] } } \
         struct P { a: Array<number, 3> } let mut p = P { a: [4, 5, 6] }; print(p.a.first()); p.a.fill(2); print(p.a[2], [true].first(), Array::<str, 7>::size()); \
         let mut v: Vec<number, 4> = Vec::new(); v.push(3); v.push(8); print(v.top()); \
         func f(a: &Array<number, 3>) -> number { a.first() } print(f(&p.a));",
        "42true782",
    ),
    (
        "trait Show { func show(&self) -> number; func shown(&self) { print(\"<\", self.show(), \">\"); } } \
         impl Show for number { func show(&self) -> number { *self } } impl Show for Item { func show(&self) -> number { if *self == @copper { 1 } else { 2 } } } \
         impl Show for Array<T, N> { func show(&self) -> number { N } } struct S<T> { x: T } impl Show for S<T> { func show(&self) -> number { 9 } } \
         func all<T: Show>(x: &T) { x.shown(); } all(&3); all(&@lead); all(&[1, 2, 3, 4]); S::shown(&S { x: 1 }); let i = @copper; i.shown();",
        "<3><2><4><9><1>",
    ),
    // In constants.
    (
        "impl number { func double(self) -> number { self * 2 } } impl Array<T, N> { func second(&self) -> T { self[1] } } \
         trait A { func a(&self) -> number; func b(&self) -> number { self.a() + 1 } } struct S { x: number } impl A for S { func a(&self) -> number { self.x } } \
         const D = 4.double(); const E = [5, 6].second().double(); const F = (S { x: 1 }).b(); let xs = [0; D]; print(xs.len, \" \", E, \" \", F);",
        "8 12 2",
    ),
];

#[test]
fn traits_do_what_they_say() {
    let mut wrong = Vec::new();
    for (source, printed) in PRINTED {
        let found = run(&lowered(source)).printed.concat();
        if found != *printed {
            wrong.push((source, found));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

const SHAPE: &str =
    "trait Shape { func area(&self) -> number; func name() -> str; } struct S { x: number } ";

#[test]
fn wrong_traits_are_one_error() {
    let cases: &[(&str, &str)] = &[
        (
            "impl Shape for S { } print(1);",
            "'S' has no 'area', 'name', which the trait 'Shape' asks for",
        ),
        (
            "impl Shape for S { func area(&self) -> bool { true } func name() -> str { \"s\" } }",
            "'S::area' isn't as the trait 'Shape' has it: 'func area(&self) -> number'",
        ),
        (
            "impl Shape for S { func area(&mut self) -> number { 1 } func name() -> str { \"s\" } }",
            "'S::area' isn't as the trait",
        ),
        (
            "impl Shape for S { func area(&self) -> number { 1 } func name() -> str { \"s\" } func more() { } }",
            "the trait 'Shape' has no function 'more': put it in an 'impl S' block",
        ),
        (
            "trait M { } impl M for S { } impl M for S { }",
            "'S' has 'impl M' already",
        ),
        (
            "trait A { func f() { } } trait B { func f() { } } impl A for S { } impl B for S { }",
            "'S' already has a function 'f', and the trait 'B' gives it another",
        ),
        (
            "trait A { func f() { } } impl A for S { } impl S { func f() { } }",
            "'S' already has a function 'f', and the trait 'A' gives it another",
        ),
        (
            "trait A { func f() { } } impl A for S { } impl A for S { }",
            "'S' has 'impl A' already",
        ),
        (
            "trait A { func f(&self) { } } struct G<T> { x: T } impl A for G<T> { } G::f(&1);",
            "'A::f' is for types with 'impl A', not a number",
        ),
        (
            "impl Array<T, N> { const A = 1; }",
            "'Array' is generic, and a constant has one value for all",
        ),
        (
            "let x = 3; x.nothing();",
            "a number has no method 'nothing'",
        ),
        (
            "impl number { func inc(&mut self) { *self += 1; } } let x = 3; x.inc();",
            "'x'",
        ),
        ("impl Shap for S { }", "unknown trait 'Shap'"),
        ("impl S for S { }", "'S' is a type, not a trait"),
        ("func f<T: Shap>(x: T) { }", "unknown trait 'Shap'"),
        (
            "func f<T: Shape>(x: &T) -> number { x.area() } print(f(&S { x: 1 }));",
            "'f' needs a type with the trait 'Shape' for 'T', and a S has no 'impl Shape'",
        ),
        (
            "struct B<T: Shape> { x: T } let b = B { x: 1 }; print(1);",
            "'B' needs a type with the trait 'Shape' for 'T', and a number has no",
        ),
        ("func f(x: Shape) { }", "'Shape' is a trait, not a type"),
        ("print(Shape::name());", "'Shape' is a trait: call 'name'"),
        ("trait Shape { }", "type 'Shape' is already declared"),
        ("impl Shape for Nope { }", "unknown type 'Nope'"),
        (
            "trait D { func a(); func a(); }",
            "function 'D::a' is already declared",
        ),
    ];
    let mut wrong = Vec::new();
    for (source, expected) in cases {
        let found = errors(&format!("{SHAPE}{source}"));
        if found.len() != 1 || !found[0].contains(expected) {
            wrong.push((source, found));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
