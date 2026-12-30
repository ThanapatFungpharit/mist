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
    // Operators (S45).
    (
        "struct V { x: number, y: number } impl V { operator +(&self, o: &V) -> V { V { x: self.x + o.x, y: self.y + o.y } } \
         operator -(&self, o: &V) -> V { V { x: self.x - o.x, y: self.y - o.y } } operator *(&self, n: number) -> V { V { x: self.x * n, y: self.y * n } } \
         operator /(&self, n: number) -> V { *self * (1 / n) } operator %(&self, n: number) -> number { self.x % n } operator -(&self) -> V { *self * -1 } \
         operator compare(&self, o: &V) -> number { self.x - o.x } func show(&self) { print(self.x, \",\", self.y, \" \"); } } \
         let a = V { x: 1, y: 2 }; let b = V { x: 10, y: 20 }; (a + b).show(); (b - a * 2 + V { x: 0, y: 1 }).show(); (-a).show(); (b / 2).show(); print(b % 4, \" \"); \
         print(a < b, a >= b, a + b == V { x: 11, y: 22 }, a + b != b, a + a + a < b); if a + b > b and not (a > b) { print(\"!\"); } a.show(); \
         func total(p: &V, q: &V) -> V { p + q + *p } total(&a, &b).show();",
        "11,22 8,17 -1,-2 5,10 2 truefalsetruetruetrue!1,2 12,24 ",
    ),
    (
        "struct V { x: number } impl V { operator +(&self, o: &V) -> V { V { x: self.x + o.x } } operator *(self, n: number) -> V { V { x: self.x * n } } } \
         let mut vs = [V { x: 1 }, V { x: 2 }, V { x: 3 }]; let mut i = 0; let mut n = 0; \
         vs[{ n += 1; i }] += V { x: 10 }; vs[{ n += 1; 2 }] += vs[1]; let mut v = V { x: 4 }; v *= 5; v += { i = 1; V { x: i } }; vs[i] += v; vs[i] += vs[i]; \
         func grow(v: &mut V) { *v += V { x: 100 }; } grow(&mut v); print(vs[0].x, \" \", vs[1].x, \" \", vs[2].x, \" \", v.x, \" \", n);",
        "11 46 5 121 2",
    ),
    // Taken by value, of arrays, and generic.
    (
        "struct B<const N> { a: Array<number, N> } impl B<N> { operator +(self, o: B<N>) -> B<N> { let mut r = self; for i in 0..N { r.a[i] += o.a[i]; } r } } \
         impl Array<T, N> { operator *(&self, k: T) -> Array<T, N> { let mut r = copy(self); for i in 0..N { r[i] = r[i] * k; } r } } \
         func twice<T>(x: T, y: T) -> T { x + y } \
         let mut p = B { a: [1, 2] }; let q = B { a: [10, 20] }; p = p + q; p += B { a: [100, 200] }; print(p.a[0], \" \", p.a[1]); \
         let t = twice(B { a: [1] }, B { a: [2] }); let m = p.a * 2 * 2; print(\" \", t.a[0], \" \", m[1], \" \", p.a[1], \" \", twice(3, 4));",
        "111 222 3 888 222 7",
    ),
    (
        "trait Ord { operator compare(&self, o: &Self) -> number; func least(&self, o: &Self) -> bool { *self <= *o } } \
         struct D { d: number } impl Ord for D { operator compare(&self, o: &D) -> number { self.d - o.d } } enum Rank { Low, High } \
         impl Rank { operator compare(self, o: Rank) -> number { number(self) - number(o) } operator -(self) -> Rank { match self { Rank::Low => Rank::High, _ => Rank::Low } } } \
         func top<T: Ord>(a: T, b: T) -> T { if a > b { a } else { b } } print(top(D { d: 3 }, D { d: 7 }).d, D { d: 1 }.least(&D { d: 1 })); \
         let r = Rank::Low; print(r < Rank::High, -r == Rank::High, -(-r) < r); let mut n = 0; while (D { d: n } < D { d: 4 }) { n += 1; } print(n);",
        "7truetruetruefalse4",
    ),
    // Numbers have the operators that a trait asks for.
    (
        "trait Sum { operator +(&self, o: &Self) -> Self; operator -(&self) -> Self; func none() -> Self; } struct V { x: number } \
         impl Sum for V { operator +(&self, o: &V) -> V { V { x: self.x + o.x } } operator -(&self) -> V { V { x: -self.x } } func none() -> V { V { x: 0 } } } \
         impl Sum for number { func none() -> number { 0 } } \
         func total<T: Sum, const N>(xs: &Array<T, N>) -> T { let mut t = T::none(); for x in xs { t += x; } -t } \
         print(total(&[1, 2, 3]), \" \", total(&[V { x: 4 }, V { x: 5 }]).x);",
        "-6 -9",
    ),
    (
        "struct V { x: number } impl V { operator +(&self, o: &V) -> V { V { x: self.x + o.x } } operator -(&self) -> V { V { x: -self.x } } operator compare(&self, o: &V) -> number { self.x - o.x } \
         func sum(n: number) -> V { let mut s = V { x: 0 }; for i in 0..n { s += V { x: i }; } s } } \
         const A = V { x: 1 } + V { x: 2 } + V { x: 3 }; const B = -A; const C = A > B; const D = V::sum(5); print(A.x, \" \", B.x, \" \", C, \" \", D.x, \" \", (A + D).x);",
        "6 -6 true 10 16",
    ),
    // `for` over a program's types (S46).
    (
        "struct Evens { at: number, end: number } impl Evens { func to(end: number) -> Evens { Evens { at: 0, end } } \
         func next(&mut self) -> Option<number> { if self.at >= self.end { return Option::None; } self.at += 2; Option::Some(self.at - 2) } } \
         for x in Evens::to(8) { if x == 2 { continue; } print(x, \" \"); } for x in Evens::to(100) { if x > 5 { break; } print(x); } \
         func first(from: number) -> number { for x in Evens::to(50) { if x > from { return x; } } -1 } print(\" \", first(9), first(70)); \
         let mut n = 0; outer: for a in Evens::to(6) { for b in Evens::to(6) { if b > a { continue outer; } n += 1; if a == 4 { break outer; } } } print(\" \", n); for x in Evens::to(0) { print(\"!\"); }",
        "0 4 6 024 10-1 4",
    ),
    // Values with parts, a generic type, one that a trait gives, and an iterator with an array.
    (
        "struct Pairs<T, const N> { a: Array<T, N>, at: number } impl Pairs<T, N> { func next(&mut self) -> Option<(number, T)> { \
         if self.at == N { return Option::None; } self.at += 1; Option::Some((self.at - 1, self.a[self.at - 1])) } } \
         func each<T, const N>(a: &Array<T, N>) -> Pairs<T, N> { Pairs { a: copy(a), at: 0 } } \
         for p in each(&[7, 8]) { print(p.0, p.1, \" \"); } for p in each(&[\"a\", \"b\"]) { print(p.0, p.1, \" \"); } \
         trait Down { func left(&mut self) -> number; func next(&mut self) -> Option<number> { let n = self.left(); if n < 0 { Option::None } else { Option::Some(n) } } } \
         struct C { n: number } impl Down for C { func left(&mut self) -> number { self.n -= 1; self.n } } let c = C { n: 3 }; for x in c { print(x); } \
         func total<I: Down>(it: I) -> number { let mut t = 0; for x in it { t += x; } t } print(\" \", total(C { n: 5 })); \
         struct Row { cells: Array<number, 2> } struct Rows { n: number } impl Rows { func next(&mut self) -> Option<Row> { self.n += 1; if self.n > 2 { Option::None } else { Option::Some(Row { cells: [self.n, 9] }) } } } \
         let mut keep = Row { cells: [0, 0] }; for row in (Rows { n: 0 }) { print(\" \", row.cells[0], row.cells[1]); keep = row; } print(\" \", keep.cells[0]);",
        "07 18 0a 1b 210 10 19 29 2",
    ),
    (
        "struct Up { n: number } impl Up { func next(&mut self) -> Option<number> { self.n += 1; if self.n > 4 { Option::None } else { Option::Some(self.n) } } } \
         func sum() -> number { let mut t = 0; for x in (Up { n: 0 }) { if x == 3 { continue; } t += x; } t } const S = sum(); print(S);",
        "7",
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
            "print((S { x: 1 } + S { x: 2 }).x);",
            "'+' needs numbers, found a S, which has no 'operator +'",
        ),
        (
            "print((-S { x: 1 }).x);",
            "'-' needs a number, found a S, which has no 'operator -'",
        ),
        (
            "impl S { operator +(&self, o: &S) -> S { S { x: 1 } } } print((S { x: 1 } + 2).x);",
            "expected a S, found a number",
        ),
        (
            "impl S { operator compare(&self, o: &S) -> bool { true } } let s = S { x: 1 }; print(s < s);",
            "'S::compare' must give a number, below, at or above 0, to compare with: it gives a bool",
        ),
        (
            "impl S { operator *(&self, o: &S) -> number { 1 } } let mut s = S { x: 1 }; s *= S { x: 1 };",
            "expected a S, found a number",
        ),
        (
            "impl S { operator +(self, o: S) -> S { o } } let s = S { x: 1 }; let t = s + S { x: 1 }; print(s.x, t.x);",
            "'s' is used after it was moved",
        ),
        (
            "impl S { operator +(&self, o: S) -> S { o } } let s = S { x: 1 }; let t = s + s; print(s.x, t.x);",
            "'s'",
        ),
        (
            "for x in (S { x: 1 }) { print(x); }",
            "'for' iterates over a range 'a..b' or an array, found a S",
        ),
        (
            "impl S { func next(&mut self) -> number { 1 } } for x in (S { x: 1 }) { print(x); }",
            "'for' goes over a type whose method 'next' is 'func next(&mut self) -> Option<…>', and 'S::next' isn't",
        ),
        (
            "impl S { func next(&mut self) -> Option<number> { Option::None } } for i, x in (S { x: 1 }) { print(x); }",
            "only an array gives the index",
        ),
        (
            "impl S { func next(&mut self) -> Option<number> { Option::None } } let s = S { x: 1 }; for x in s { print(x); } print(s.x);",
            "'s' is used after it was moved",
        ),
        (
            "impl S { func next(&mut self) -> Option<number> { Option::None } } func f(s: &mut S) { for x in s { print(x); } } let mut s = S { x: 1 }; f(&mut s);",
            "'for' takes what it goes over",
        ),
        (
            "let x = 3; x.nothing();",
            "a number has no method 'nothing'",
        ),
        (
            "impl number { func inc(&mut self) { *self += 1; } } let x = 3; x.inc();",
            "'x'",
        ),
        (
            "trait Sum { operator +(&self, o: &Self) -> Self; } impl Sum for number { operator +(self, o: number) -> number { 1 } }",
            "numbers have the game's operators: leave out 'operator +'",
        ),
        (
            "trait Sum { operator +(&self, o: &Self) -> Self; } impl Sum for S { }",
            "'S' has no 'operator +', which the trait 'Sum' asks for",
        ),
        (
            "trait Not { operator *(&self, o: bool) -> Self; } impl Not for number { operator *(&self, o: bool) -> number { 1 } } print(1 * 2);",
            "numbers have no other operators than the game's, so no '*' of the trait 'Not'",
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

/// A chain of operators is one level deep however long it is (GRAMMAR.md D16).
#[test]
fn long_chains_of_operators() {
    let chain = " + v".repeat(5000);
    let source = format!(
        "struct V {{ x: number }} impl V {{ operator +(&self, o: &V) -> V {{ V {{ x: self.x + o.x }} }} }} \
         const v = V {{ x: 1 }}; const S = v{chain}; let w = v{chain}; print(S.x, \" \", w.x, \" \", v{chain} == w);"
    );
    assert_eq!(run(&lowered(&source)).printed.concat(), "5001 5001 true");
}
