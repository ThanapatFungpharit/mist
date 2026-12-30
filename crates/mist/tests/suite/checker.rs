//! The checker (SEMANTICS.md).

use mist::semantics::{Resolved, Type, check_source};
use mist::source::Diagnostic;
use mist::syntax::ast::{BinaryOp, ExprKind, StmtKind};

use crate::{assert_each, assert_errors, docs, errors};

// Programs that must check cleanly.

#[test]
fn the_grammar_example_checks() {
    let text = docs::read("GRAMMAR.md");
    let (_, rest) = text
        .split_once("## 8. A complete example\n\n```mist\n")
        .unwrap();
    assert_eq!(errors(rest.split_once("```").unwrap().0), [""; 0]);
}

pub const VALID: &[&str] = &[
    // Functions, returns and diverging branches.
    "func add(a: number, b: number) -> number { a + b }",
    "func f(x: number) -> number { if x < 0 { return 0; } x * 2 }",
    "func f(c: bool) -> number { if c { return 1; } else { 2 } }",
    "func f() -> number { return 1; }",
    "func f() { return; }",
    "func f() { }",
    "func f() -> number { while true { } return 0; }",
    // Mutual recursion and use before declaration.
    "func a(n: number) -> number { b(n) } func b(n: number) -> number { a(n) }",
    // Shadowing and scopes.
    "let x = 1; let x = x + 1; print(x);",
    "let x = 1; { let x = true; print(x); } print(x + 1);",
    // Types and operators.
    "let a = 1 + 2 * 3 ** 2 % 4; let b = a & 1 == 0; let c = not b or b and true;",
    r#"let s = "hi"; let same = s == "hi";"#,
    "let i = @copper; let same = i == @lead; let w = @water; let t = @sharded;",
    "let n = @time + @tick; let u = @unit; let me = @this;",
    "let n = div_floor(7, 2) + 1;",
    // Structs, enums, arrays.
    "struct P { x: number, y: number } let p = P { y: 2, x: 1 }; print(p.x + p.y);",
    "enum S { A, B } let s = S::A; let b = s == S::B;",
    "let mut v = [0; 4]; v[0] = 1; v[3] += v[0];",
    "let a = [@copper, @lead]; for i in a { print(i); }",
    "let a: Array<number, 2> = [1, 2];",
    "struct P { x: number } let ps = [P { x: 1 }, P { x: 2 }]; print(ps[1].x);",
    "let g: Array<Array<number, 2>, 3> = [[0; 2], [0; 2], [0; 2]]; print(g[2][1]);",
    // Loops.
    "for i in 0..10 { if i == 5 { break; } continue; }",
    "let mut n = 0; repeat { n += 1; } until n >= 3;",
    "let mut n = 0; while n < 3 { n = n + 1; }",
    // Mutability through references.
    "func inc(v: &mut number) { *v = *v + 1; } let mut x = 1; inc(&mut x);",
    "func read(v: &number) -> number { *v } let x = 1; print(read(&x));",
    "func set(r: &mut number) { *r = 42; } let mut y = 0; set(&mut y);",
    // Auto-deref through reference parameters (S7).
    "struct P { x: number } func f(p: &mut P) { p.x = p.x + 1; }",
    "func f(a: &mut Array<number, 3>) { a[0] = a[1]; for x in a { print(x); } }",
    // Re-borrowing reference parameters (S11).
    "func g(r: &number) -> number { *r } func f(r: &mut number) -> number { g(r) }",
    "func g(r: &mut number) { } func f(r: &mut number) { g(r); g(&mut *r); }",
    // `!` is `not` (GRAMMAR.md D9).
    "func f(b: bool) -> bool { !b } let a = false; if !a and !(1 > 2) and !f(true) == a { print(1); } if !f(!a) { print(2); }",
    // Borrowing a temporary value (S11).
    "func f(a: &number, b: &number) -> number { *a + *b } print(f(&1, &(2 + 3)));",
    "func f(u: &Unit, b: &Building) { print(*u == null); } f(&null, &null);",
    "func f(b: Building) { print(b == null); } f(null);",
    "func sum(a: &Array<number, 3>) -> number { let mut s = 0; for x in a { s += x; } s } for i in 0..3 { print(sum(&[i, i + 1, 2]) + sum(&[i; 3])); }",
    // Borrows that don't overlap (S11 §7.2).
    "struct P { x: number, y: number } func f(a: &mut number, b: &mut number) { } let mut p = P { x: 1, y: 2 }; f(&mut p.x, &mut p.y);",
    "func f(a: &mut number, b: &mut number) { } let mut v = [0; 2]; f(&mut v[0], &mut v[1]);",
    "func f(a: &number, b: &number) { } let x = 1; f(&x, &x);",
    "func f(a: &mut number, b: number) { } let mut x = 1; f(&mut x, x);",
    // match.
    "enum S { A, B } let s = S::A; let n = match s { S::A => 1, S::B => 2 };",
    "let b = true; match b { true => print(1), false => print(2) }",
    "let n = 3; match n { 0 => print(0), -1 => print(1), _ => print(2) }",
    r#"let s = "a"; match s { "a" => print(1), _ => print(2) }"#,
    "let i = @copper; match i { @copper => print(1), _ => print(2) }",
    // `copy` leaves what it copies as it is (S24).
    "struct P { x: number, v: Array<number, 2> } func take(p: P) { } func f(r: &P, m: &mut P) -> P { take(copy(r)); take(copy(m)); let v = copy(&r.v); copy(r) } let mut p = P { x: 1, v: [1, 2] }; take(copy(&p)); let q = copy(&p); let w = copy(&p.v); let n = copy(&p.x) + copy(&(1 + 2)); let g = f(&q, &mut p); print(p.x, q.x, n, w[0]);",
    // Alternatives, ranges and conditions; the ranges cover every number (S14).
    "enum S { A, B, C } let s = S::A; print(match s { S::A | S::C => 1, S::B => 2 }); match s { S::A if 1 < 2 => { } S::A | S::B => { } S::C => { } }",
    "const N = 5; let x = 3; print(match x { ..0 => 1, 0 => 2, 0..N => 3, N..=N | 6.. => 4, 5..6 => 5 });",
    "let b = true; print(match b { true if b => 1, true | false => 2 });",
    "let x = 1; print(match x { 1 | 2 if x > 1 => 1, 1..=2 => 2, _ if x == 3 => 3, _ => 4 });",
    // Declaration without a value (definite assignment: flow.rs).
    "let x: bool; x = true;",
    // Block-like statements without ';' of type ().
    "if true { print(1); } while false { } let y = 1;",
    // Constants (S21): seen by functions, in any order, and by array types.
    "const LIMIT = 50; func f(x: number) -> bool { x < LIMIT } print(f(LIMIT - 1));",
    "const B = A * 2; const A = 3; const C: number = -B + min(A, 1) + div_floor(7, 2); print(C);",
    "const N = 2; const M = N + 1; struct G { cells: Array<Array<number, N>, M> } func f(g: &G) -> number { g.cells[M - 1][N - 1] } let g = G { cells: [[1; N], [2; N], [3; N * 1]] }; print(f(&g));",
    r#"enum S { A, B } const START = S::B; const NAME = "mist"; const ORE = @copper; const ON = not false and 1 < 2; print(START == S::B); print(NAME); print(ORE); print(ON);"#,
    "const A = 1; const B = A + 1; func f(x: number) -> number { match x { A => 10, B => 20, _ => 30 } } print(f(1)); print(f(2)); print(f(3));",
    "const A = 1; func f(x: &number) -> number { *x } print(f(&A)); { let A = true; print(A); }",
    "const N = 2; func f(a: &mut number, b: &mut number) { *a += 1; *b += 2; } let mut v = [0; N]; f(&mut v[N - 1], &mut v[N - 2]); print(v[0]); print(v[1]);",
    // Loops: the last number, steps, indices, elements in place and labels.
    "for i in 3..3 { } for i in 0..=0 { } let n = 0; for i in 3..n { } const D = -2; for i in 9..0 step D { print(i); }",
    "struct P { x: number } func f(p: &P) -> number { p.x } let ps = [P { x: 1 }, P { x: 2 }]; for i, p in ps { print(i + f(p) + p.x + ps[i].x); } for p in [P { x: 3 }] { print(f(p)); } let q = ps; print(q[0].x);",
    "let mut x: number; a: repeat { repeat { x = 1; break a; } until x > 1; } until false; print(x);",
    // `step` is a name everywhere else.
    "let step = 2; for i in 0..step { print(step); }",
    // The length of an array (S22), also as a constant.
    "func last(a: &Array<number, 3>) -> number { a[a.len - 1] } let v = [1, 2, 3]; let g = [[0; v.len], [1; v.len]]; print(last(&v)); print(g.len * g[0].len); for i in 0..v.len { print(v[i]); }",
    "struct S { items: Array<bool, 4>, len: number } func f(s: &S) -> number { s.items.len + s.len } print(f(&S { items: [true; 4], len: 9 })); print([1, 2].len);",
    // A field from a variable of its name (GRAMMAR.md D21).
    "struct P { x: number, y: number } func p(x: number, y: number) -> P { P { x, y } } let y = 5; let q = P { y, x: 1 }; print(p(3, 4).y + q.y);",
    // Methods (S26).
    "struct P { x: number, y: number } impl P { func new(x: number) -> P { P { x, y: 0 } } func get(&self) -> number { self.x } func add(&mut self, n: number) { self.x += n; } func take(self) -> P { self } func swap(&mut self, other: &mut P) { let t = self.x; self.x = other.x; other.x = t; } } let mut p = P::new(1); p.add(p.get()); let mut q = p.take(); let mut o = P::new(5); q.swap(&mut o); print(q.get()); print(P::get(&q)); print(P::new(3).take().get());",
    "struct P { x: number, y: number } impl P { func new(x: number) -> P { P { x, y: 0 } } func get(&self) -> number { self.x } func add(&mut self, n: number) { self.x += n; } func take(self) -> P { self } func swap(&mut self, other: &mut P) { let t = self.x; self.x = other.x; other.x = t; } } func f(p: &mut P, o: &P) -> number { p.add(o.get()); p.get() + copy(o).take().x } let mut p = P::new(1); print(f(&mut p, &P::new(2)));",
    "struct P { x: number, y: number } impl P { func new(x: number) -> P { P { x, y: 0 } } func get(&self) -> number { self.x } func add(&mut self, n: number) { self.x += n; } func take(self) -> P { self } func swap(&mut self, other: &mut P) { let t = self.x; self.x = other.x; other.x = t; } } let mut ps = [P::new(1), P::new(2)]; for i in 0..2 { ps[i].add(i); } for p in ps { print(p.get()); }",
    "enum E { A, B } impl E { func next(self) -> E { match self { E::A => E::B, E::B => E::A } } func first() -> E { E::A } } let mut e = E::first(); e = e.next().next().next(); func f(e: &E) -> E { e.next() } print(f(&e) == E::A); print(E::A.next() == E::next(E::A));",
    "impl P { func x(&self) -> number { self.x } } struct P { x: number } impl P { func f(&self) -> number { self.x() } } func f() -> number { 2 } print(P { x: 1 }.f() + f());",
    "let self = 1; print(self);",
    // Defaults (S27).
    "enum E { A, B } const N = 3; func f(a: number, b: number = N * 2, c: bool = false, s: str = \"x\", e: E = E::B, i: Item = @lead, u: Unit = null) -> number { if c { a } else { a + b + number(e) } } print(f(1)); print(f(1, 2)); print(f(1, 2, true, \"y\", E::A, @copper, @unit));",
    "struct P { x: number } impl P { func new(x: number = 1) -> P { P { x } } func add(&mut self, n: number = 1) { self.x += n; } } let mut p = P::new(); p.add(); p.add(2); print(p.x);",
    // Tuples (S28).
    "struct P { x: number } func f(p: P, u: (Unit, number)) -> (P, bool) { (p, u.0 == null) } let t = f(P { x: 1 }, (null, 2)); print(t.0.x, t.1); let (p, mut b) = t; b = !b; print(p.x, b);",
    "let mut t: ((number, number), Array<number, 2>) = ((1, 2), [3, 4]); t.0.1 = 5; t.1[0] += t.0.0; let (_, a) = t; print(a[0]);",
    "func g(t: &mut (number, number)) { let (a, b) = copy(t); t.0 = b; t.1 = a; } let mut t = (1, 2); g(&mut t); print(t.0); let ts = [(1, \"a\"), (2, \"b\")]; for t in ts { print(t.0, t.1); } let u: (Building, Item) = if t.0 > 1 { (null, null) } else { (@this, @copper) }; print(u.1);",
    // Outside a world processor, its functions leave their names free (MINDUSTRY.md W10).
    "func ban(n: number) { print(n); } ban(3);",
    "processors { main: world } ban(@router); let mut s: StatusEffect = null; s = @status-wet; if s == @status-wet { apply_status(@unit, s, 1); }",
    // Generics (S29).
    "func same<T>(x: T) -> T { x } let a: number = same(1); let b: str = same(\"a\"); let c = same::<bool>(true);",
    "func pick() -> Item { null } func parts() -> (Item, number) { (null, 1) } let a = pick();",
    "func pick<T>() -> T { null } let a: Item = pick();",
    "struct S<T, const N> { items: Array<T, N> } let s: S<number, 2> = S { items: [1, 2] }; let t = S { items: [true] }; let u: S<bool, 1> = t;",
    "struct S<T> { x: T } impl S<T> { func new(x: T) -> S<T> { S { x } } func with<U>(&self, y: U) -> (T, U) { (self.x, y) } } let p: (number, bool) = S::new(1).with(true); let s = S::<Item>::new(null);",
    "struct A { x: number } impl A { func new() -> A { A { x: 1 } } } func make<T>() -> T { T::new() } let a: A = make(); let b = make::<A>();",
    "const K = 2; func f<const N>(x: number) -> Array<number, N> { match x { N => [x; N], _ => [0; N] } } let a = f::<K>(1); let b: Array<number, 3> = f(2);",
    "func f<T>(n: number, x: T) { if n > 0 { g(n - 1, x); } } func g<T>(n: number, x: T) { f(n, x); } f(3, 1);",
    "struct Node<T> { value: T, others: Array<Leaf<T>, 2> } struct Leaf<T> { value: T } let n: Node<number> = Node { value: 1, others: [Leaf { value: 2 }, Leaf { value: 3 }] };",
    "func unused<T>(x: T) { nope(); }",
    // `Vec` (S31).
    "let mut v: Vec<number, 4> = Vec::new(); v.push(1); v[0] += v.pop(); print(v[0], v.len); for i, x in v { print(i, x); }",
    "struct P { x: number, y: number } let mut v: Vec<P, 4> = Vec::from(&[P { x: 1, y: 2 }]); v[0].x = 3; let p = v.pop(); print(p.x);",
    "func f<const N>(v: &mut Vec<number, N>) { v.push(1); } let mut v: Vec<number, 4> = Vec::new(); f(&mut v); f(&mut v);",
    "let a: Array<Vec<bool, 2>, 2> = [Vec::new(), Vec::new()]; print(a[1].len);",
    "let v = Vec::<number, 4>::new(); print(v.len);",
    "let Vec = 1; print(Vec);",
    // Closures (S32).
    "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } let k = 3; print(apply(|x| x * k, 2)); print(apply(sqrt, 4));",
    "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } let mut n = 0; go(|| { n += 1; }); go(|| print(n)); both(&mut n, || {});",
    "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } print(gen(1, |x| x > 0), gen(true, |b| !b), gen(2, |x: number| -> bool { return x > 1; }));",
    "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } func deep(f: func()) { go(f); go(|| f()); } deep(|| print(1));",
    "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } let mut v: Vec<number, 4> = Vec::new(); go(|| { v.push(1); }); for x in v { go(|| print(x)); }",
    "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } ubind @poly as u { go(|| { u.move(1, 2); }); }",
    "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } func with(u: Unit, f: func(Unit)) { f(u); } ubind @poly as u { with(u, |w| w.move(1, 1)); }",
    "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } func call(sqrt: func(number) -> number) -> number { sqrt(4) } print(call(|x| x));",
    "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } struct P { x: number } impl P { func on(&mut self, f: func(&mut P)) { f(self); } func inc(&mut self) { self.x += 1; } } let mut p = P { x: 1 }; p.on(|q| { q.x = 2; }); p.on(P::inc); p.on(|q| q.inc());",
    // A function and a variable may share a name (S1).
    "func f() -> number { 1 } let f = f();",
];

#[test]
fn valid_programs() {
    assert_each(VALID, |source| errors(source).is_empty());
}

// Programs that must be rejected, with a fragment of the expected message.

const ERRORS: &[(&str, &str)] = &[
    // Names and namespaces (§1).
    ("print(x);", "unknown name 'x'"),
    ("{ let x = 1; } print(x);", "unknown name 'x'"),
    ("g();", "unknown function 'g'"),
    ("func f() { } let x = [f];", "'f' is a function"),
    ("let f = 1; f();", "'f' is a variable, not a function"),
    (
        "func f() -> number { top } let top = 1;",
        "unknown name 'top'",
    ),
    (
        "let top = 1; func f() -> number { top }",
        "unknown name 'top'",
    ),
    (
        "func f() { } func f() { }",
        "function 'f' is already declared",
    ),
    ("func print() { }", "'print' is a built-in function"),
    ("struct S { } enum S { A }", "type 'S' is already declared"),
    ("struct number { }", "'number' is a built-in type"),
    (
        "func f(a: number, a: number) { }",
        "parameter 'a' is declared twice",
    ),
    (
        "struct S { a: number, a: bool }",
        "field 'a' is declared twice",
    ),
    ("enum E { A, A }", "variant 'A' is declared twice"),
    // The length of an array (S22).
    (
        "let mut a = [1]; a.len = 2;",
        "an array's length can't change",
    ),
    (
        "let a = [1]; print(a.size);",
        "has no field 'size', only 'len'",
    ),
    (
        "let a = [1, 2]; print(a[a.len]);",
        "index 2 is out of range",
    ),
    (
        "struct P { x: number } print(P { x }.x);",
        "unknown name 'x'",
    ),
    (
        "let mut b = true; b |= true;",
        "expected a number, found a bool",
    ),
    // Constants (S21).
    ("const A = 1; const A = 2;", "'A' is already declared"),
    ("link a = cell1; const a = 2;", "'a' is already declared"),
    ("const A = A + 1;", "constant 'A' is defined by itself"),
    (
        "const A = B; const B = A; const C = A;",
        "constants 'A', 'B' are defined by each other",
    ),
    ("const A = @time;", "this isn't constant"),
    ("const A = rand(3);", "this isn't constant"),
    (
        "func f() -> number { rand(3) } const A = f();",
        "this call isn't constant",
    ),
    ("const A = [1, rand(2)];", "this isn't constant"),
    ("const A = null;", "this isn't constant"),
    ("let x = 1; const A = x;", "unknown name 'x'"),
    (
        "const A = 1 / 0; print(A);",
        "this calculation has no result",
    ),
    ("const A = 1 + true; print(A);", "'+' needs numbers"),
    (
        "const A: bool = 1; print(A + 1);",
        "expected a bool, found a number",
    ),
    (
        "const A = 1; A = 2;",
        "cannot assign to immutable constant 'A'",
    ),
    (
        "const A = 1; func f(x: &mut number) { } f(&mut A);",
        "cannot assign to immutable constant 'A'",
    ),
    (
        "const N = 2; let a = [0; N]; print(a[N]);",
        "index 2 is out of range",
    ),
    (
        "let n = 3; let a = [0; n];",
        "an array length must be known",
    ),
    (
        "let n = 3; let a: Array<number, n>;",
        "'n' isn't a constant",
    ),
    (
        "const N = 1.5; let a = [0; N];",
        "whole number of at least 1",
    ),
    (
        "const N = 0; let a: Array<number, N>;",
        "whole number of at least 1",
    ),
    ("let a = [0; true];", "an array length must be a number"),
    ("let a = [0; 0];", "whole number of at least 1"),
    ("match 1 { A => 1, _ => 2 };", "'A' is not a pattern"),
    (
        "const A = 1; match 1 { A => 1, 1 => 2, _ => 3 };",
        "already matched",
    ),
    // Types (§2).
    ("let x: Foo = 1;", "unknown type 'Foo'"),
    ("let x: number<2> = 1;", "does not take type arguments"),
    ("let x: Queue<number, 2> = 1;", "unknown type 'Queue'"),
    ("let x: Array<number> = [1];", "Array<T, N>"),
    ("struct S { s: S }", "struct 'S' contains itself"),
    (
        "struct A { b: B } struct B { a: Array<A, 2> }",
        "contains itself",
    ),
    ("let x: number = true;", "expected a number, found a bool"),
    ("let c = @nope;", "unknown constant '@nope'"),
    (
        "let c = @links-1;",
        "to subtract, put a space before the '-': '@links - 1'",
    ),
    ("let n = 1; let c = @links-n-1;", "'@links - n-1'"),
    (
        "let c = { if true { 5 } else { 6 } - 1 };",
        "with the '-' after it, put parentheses around the 'if'",
    ),
    (
        "enum H { A } impl H { func f(&self) -> number { match self { H::A => 1 } } }",
        "to read its value, write '*self'",
    ),
    // Operators (§3.1).
    ("let x = 1 + true;", "'+' needs numbers, found a bool"),
    ("let x = not 1;", "'not' needs a bool, found a number"),
    ("let x = -true;", "'-' needs a number"),
    ("let x = 1 and true;", "'and' needs bools"),
    ("let x = 1 == true;", "cannot compare a number with a bool"),
    (r#"let x = "a" < "b";"#, "'<' needs numbers"),
    (
        "struct P { x: number } let a = P { x: 1 }; let b = a < a;",
        "needs numbers",
    ),
    ("let a = [()] == [()];", "cannot be compared"),
    ("if 1 { }", "a condition must be a bool"),
    ("while 0 { }", "a condition must be a bool"),
    ("repeat { } until 1;", "a condition must be a bool"),
    // Blocks and branches (§3.3).
    ("let x = if true { 1 } else { false };", "different types"),
    ("if true { 1 }", "an 'if' without 'else' must have type ()"),
    ("if true { 1 } else { 2 } let y = 1;", "add ';' to discard"),
    (
        "func f() -> number { return 1; print(2); }",
        "unreachable code",
    ),
    ("func f() -> number { return 1; 2 }", "unreachable code"),
    ("while true { 1 }", "a loop body must have type ()"),
    // Context rules (S6).
    ("break;", "'break' outside of a loop"),
    ("continue;", "'continue' outside of a loop"),
    ("for i in 0..1 { } break;", "'break' outside of a loop"),
    ("while true { func_call(); } ", "unknown function"),
    ("return;", "'return' outside of a function"),
    ("let x = 1; x(2);", "'x' is a variable"),
    (
        "struct P { f: number } let p = P { f: 1 }; p.f();",
        "'f' is a field of a P, not a method",
    ),
    (
        "let x = 1; let r = &x;",
        "'&' and '&mut' can only be used on a call argument",
    ),
    // Functions (§4).
    (
        "func f() -> number { }",
        "must return a number on every path",
    ),
    (
        "func f(c: bool) -> number { if c { return 1; } }",
        "on every path",
    ),
    (
        "func f() -> number { true }",
        "returns a number, but its body has type bool",
    ),
    (
        "func f() -> number { return true; }",
        "expected a number, found a bool",
    ),
    ("func f() -> number { return; }", "'return;' needs a value"),
    ("func f() { 1 }", "returns '()'"),
    (
        "func f(a: number) { } f();",
        "takes 1 argument(s), but 0 were given",
    ),
    (
        "func f(a: number) { } f(true);",
        "expected a number, found a bool",
    ),
    ("print();", "'print' takes at least 1 argument"),
    ("print(1, [2], 3);", "cannot print an Array<number, 1>"),
    // The numbers of variants (S25).
    ("enum E { A, B = 0 }", "'B' has the number of 'A', 0"),
    ("enum E { A = 2, B = 1, C }", "'C' has the number of 'A', 2"),
    (
        "enum E { A = 1.5 }",
        "a variant's number must be a whole number up to 2^53, found 1.5",
    ),
    (
        "let x = number(1);",
        "'number' takes a bool or an enum that the program declares, not a number",
    ),
    ("let x = number(BlockGroup::Core);", "BlockGroup"),
    (
        "enum E { A } let x: E = number(E::A);",
        "expected an E, found a number",
    ),
    // copy (S24).
    (
        "let a = [1]; copy(a);",
        "'copy' takes a reference, such as '&x', not an Array<number, 1>",
    ),
    (
        "let mut a = [1]; let b = copy(&mut a);",
        "'copy' only reads",
    ),
    (
        "let a = [1]; let b = copy(&a, &a);",
        "takes 1 argument(s), but 2 were given",
    ),
    (
        "let a = [1]; let b: number = copy(&a);",
        "expected a number, found an Array<number, 1>",
    ),
    ("func f(r: &Array<number, 1>) { r = copy(r); }", "'r'"),
    ("print(());", "cannot print '()'"),
    ("struct P { } print(P { });", "cannot print a P"),
    ("print([1]);", "cannot print an Array<number, 1>"),
    // Structs, fields, indexing (§3.6).
    (
        "struct P { x: number } let p = P { };",
        "missing field(s) 'x'",
    ),
    (
        "struct P { x: number } let p = P { x: 1, y: 2 };",
        "has no field 'y'",
    ),
    (
        "struct P { x: number } let p = P { x: 1, x: 2 };",
        "given twice",
    ),
    ("let p = Q { };", "unknown struct 'Q'"),
    (
        "enum E { A } let e = E { };",
        "'E' is an enum, not a struct",
    ),
    (
        "struct P { x: number } let p = P { x: 1 }; print(p.y);",
        "has no field 'y'",
    ),
    ("let x = 1; print(x.y);", "a number has no fields"),
    ("let x = 1; print(x[0]);", "cannot index a number"),
    ("let v = [1, 2]; print(v[2]);", "index 2 is out of range"),
    ("let v = [1, 2]; print(v[-1]);", "index -1 is out of range"),
    (
        "let v = [1, 2]; print(v[0.5]);",
        "index 0.5 is out of range",
    ),
    (
        "let v = [1, 2]; print(v[true]);",
        "an index must be a number",
    ),
    ("enum E { A } let e = E::B;", "enum 'E' has no variant 'B'"),
    ("let e = F::A;", "unknown enum 'F'"),
    // Arrays (S8).
    ("let a = [1, true];", "array elements have different types"),
    (
        "let a: Array<number, 3> = [0; 2];",
        "expected an Array<number, 3>",
    ),
    (
        "let mut g = [[1], [2]]; for r in g { g[0][0] = r[0]; }",
        "cannot assign to 'g' or its elements while a 'for' loop iterates over it",
    ),
    (
        "let g = [[1], [2]]; for r in g { let h = g; print(h[0][0] + r[0]); break; }",
        "cannot move 'g' while a 'for' loop iterates over it",
    ),
    (
        "struct S { g: Array<Array<number, 1>, 2> } func f(s: &mut S, r: &Array<number, 1>) { } func h(s: &mut S) { for r in s.g { f(s, r); } }",
        "cannot pass '&mut' 's' or its elements while a 'for' loop iterates over it",
    ),
    (
        "let g = [[1], [2]]; for r in g { let h = r; }",
        "a reference can only be",
    ),
    (
        "let g = [[1], [2]]; for r in g { r[0] = 1; }",
        "cannot change 'r', an element of the array the 'for' loop iterates over",
    ),
    ("let a = [1]; for x, x in a { }", "both named 'x'"),
    ("for i, x in 0..3 { }", "a range has no index"),
    // Steps and directions (S23).
    ("for i in 0..3 step 0 { }", "a step can't be 0"),
    (
        "let n = 2; for i in 0..3 step n { }",
        "a step must be known",
    ),
    ("for i in 0..3 step true { }", "a step must be a number"),
    ("let a = [1]; for x in a step 2 { }", "'step' needs a range"),
    (
        "for i in 3..0 { }",
        "it counts up from 3 to 0; to count down, add 'step -1'",
    ),
    (
        "const N = 3; for i in 0..=N step -1 { }",
        "it counts down from 0 to 3",
    ),
    // Labels (GRAMMAR.md D22).
    (
        "a: while true { break b; }",
        "no loop around this has the label 'b'",
    ),
    (
        "a: while true { } while true { break a; }",
        "has the label 'a'",
    ),
    (
        "a: while true { a: while true { break a; } }",
        "a loop around this has the label 'a' too",
    ),
    (
        "struct P { x: number } let p = P { x: 1 }; func f(p: P) { } a: while true { while true { f(p); continue a; } }",
        "moved",
    ),
    ("let x = 1; for i in x { }", "'for' iterates over a range"),
    // Mutability (S9).
    (
        "let x = 1; x = 2;",
        "cannot assign to immutable variable 'x'",
    ),
    (
        "let x = 1; x += 2;",
        "cannot assign to immutable variable 'x'",
    ),
    (
        "func f(a: number) { a = 1; }",
        "cannot assign to immutable parameter 'a'",
    ),
    (
        "for i in 0..2 { i = 1; }",
        "cannot assign to immutable loop variable 'i'",
    ),
    (
        "let v = [0; 2]; v[0] = 1;",
        "cannot assign to immutable variable 'v'",
    ),
    (
        "struct P { x: number } let p = P { x: 1 }; p.x = 2;",
        "immutable variable 'p'",
    ),
    (
        "func f(r: &number) { *r = 1; }",
        "cannot write through a shared reference",
    ),
    (
        "struct P { x: number } func f(p: &P) { p.x = 1; }",
        "cannot write through a shared",
    ),
    (
        "func f(r: &mut number) { r = 1; }",
        "cannot assign to reference parameter 'r'",
    ),
    (
        "func f(a: &mut number) { } let x = 1; f(&mut x);",
        "cannot assign to immutable",
    ),
    // A binding declared without a value allows only a direct `x = …` (S9).
    (
        "struct P { x: number } let p: P; p = P { x: 1 }; p.x = 2;",
        "cannot assign to immutable variable 'p'",
    ),
    (
        "let v: Array<number, 2>; v = [0; 2]; v[0] = 1;",
        "cannot assign to immutable variable 'v'",
    ),
    (
        "func f(a: &mut number) { } let x: number; x = 1; f(&mut x);",
        "cannot assign to immutable variable 'x'",
    ),
    (
        "let x: number; x += 1;",
        "cannot assign to immutable variable 'x'",
    ),
    (
        "let x = 1; print(&x);",
        "'print' takes a value, not a borrow",
    ),
    (
        "let mut b = true; b += 1;",
        "expected a number, found a bool",
    ),
    (
        "let mut x = 1; x = true;",
        "expected a number, found a bool",
    ),
    (
        "let x = 1; print(!x == 1);",
        "'not' needs a bool, found a number",
    ),
    // References (S11).
    (
        "let x: &number = 1;",
        "reference types are only allowed as parameter types",
    ),
    (
        "func f() -> &number { }",
        "reference types are only allowed as parameter types",
    ),
    (
        "struct S { r: &number }",
        "reference types are only allowed as parameter types",
    ),
    ("func f(r: &&number) { }", "references to references"),
    (
        "func f(r: &number) -> number { r }",
        "a reference can only be dereferenced",
    ),
    (
        "func f(r: &number) { let s = r; }",
        "a reference can only be dereferenced",
    ),
    (
        "func f(r: &number) -> bool { r == r }",
        "a reference can only be dereferenced",
    ),
    (
        "func f(r: &number) { } f(1);",
        "expected a &number; pass a borrow",
    ),
    (
        "func f(r: &mut number) { } let x = 1; f(&x);",
        "borrow with '&mut'",
    ),
    (
        "func f(r: &number) { } let x = true; f(&x);",
        "expected &number, found &bool",
    ),
    (
        "func f(r: &mut number) { } f(&mut 1);",
        "cannot borrow a temporary value with '&mut'",
    ),
    (
        "func f(r: &mut number) { } f(&1);",
        "expected &mut number, found &number; borrow with '&mut'",
    ),
    (
        "func f(r: &number) { } f(&true);",
        "expected &number, found &bool",
    ),
    (
        "func f(r: &number) { } f(&null);",
        "expected &number, found &null",
    ),
    (
        "func f(r: &number) { } func g(r: &number) { f(&{ r }); }",
        "a reference can only be dereferenced",
    ),
    ("let x = &1;", "can only be used on a call argument"),
    (
        "func g(r: &number) { } func f(r: &number) { g(&r); }",
        "cannot borrow a reference",
    ),
    (
        "func g(r: &mut number) { } func f(r: &number) { g(r); }",
        "borrow with '&mut'",
    ),
    (
        "func f(n: number) { } func g(r: &number) { f(r); }",
        "found a reference &number",
    ),
    ("let x = 1; print(*x);", "cannot dereference a number"),
    // Call-local borrow checking (§7.2).
    (
        "func f(a: &mut number, b: &number) { } let mut x = 1; f(&mut x, &x);",
        "borrowed twice",
    ),
    (
        "func f(a: &mut number, b: &mut number) { } let mut x = 1; f(&mut x, &mut x);",
        "mutably borrowed twice",
    ),
    (
        "struct P { x: number } func f(a: &mut number, b: &mut P) { } let mut p = P { x: 1 }; f(&mut p.x, &mut p);",
        "borrowed twice",
    ),
    (
        "func f(a: &mut number, b: &Array<number, 2>) { } let mut v = [0; 2]; f(&mut v[0], &v);",
        "borrowed twice",
    ),
    (
        "func f(a: &mut number, b: &mut number) { } func g(v: &mut Array<number, 2>, i: number) { f(&mut v[i], &mut v[0]); }",
        "borrowed twice",
    ),
    (
        "func f(a: &mut number, b: &number) { } func g(r: &mut number) { f(r, r); }",
        "borrowed twice",
    ),
    // match (S14).
    (
        "enum E { A, B } let n = match E::A { E::A => 1 };",
        "missing E::B",
    ),
    ("let n = match true { true => 1 };", "missing false"),
    ("let n = match 1 { 0 => 1 };", "missing _"),
    (
        "let n = match 1 { _ => 1, 0 => 2 };",
        "unreachable arm: an earlier '_'",
    ),
    (
        "let n = match 1 { 0 => 1, 0 => 2, _ => 3 };",
        "already matched",
    ),
    (
        "enum E { A } let n = match E::A { E::A => 1, E::A => 2 };",
        "already matched",
    ),
    (
        "let n = match 1 { true => 1, _ => 2 };",
        "this pattern is a bool",
    ),
    (
        "enum E { A } enum G { A } let n = match E::A { G::A => 1, _ => 2 };",
        "this pattern is a G",
    ),
    (
        "enum E { A } let n = match E::A { E::B => 1, _ => 2 };",
        "has no variant 'B'",
    ),
    (
        "let n = match [1] { _ => 1 };",
        "cannot match on an Array<number, 1>",
    ),
    (
        "let n = match 1 { 0 => 1, _ => true };",
        "'match' arms have different types",
    ),
    ("let n = match 1 { ..0 => 1, 1.. => 2 };", "missing _"),
    (
        "let n = match 1 { ..0 => 1, 0..1 | 1..=2 => 2, 3.. => 3 };",
        "missing _",
    ),
    (
        "let n = match 1 { ..5 => 1, 0..3 => 2, _ => 3 };",
        "already matched",
    ),
    (
        "let n = match 1 { ..5 => 1, 5.. => 2, 7 => 3 };",
        "already matched",
    ),
    (
        "let n = match 1 { 0..3 | 3..=5 => 1, 1..=5 => 2, _ => 3 };",
        "already matched",
    ),
    ("let n = match 1 { 1 | 1 => 1, _ => 2 };", "already matched"),
    ("let n = match 1 { 5..5 => 1, _ => 2 };", "no numbers in it"),
    (
        "let n = match 1 { 5..=4 => 1, _ => 2 };",
        "no numbers in it",
    ),
    (
        "let n = match 1 { 0..true => 1, _ => 2 };",
        "a range pattern goes between numbers, found a bool",
    ),
    (
        "let n = match @copper { 0..1 => 1, _ => 2 };",
        "this pattern is a number, but",
    ),
    (
        "let n = match 1 { 0..n => 1, _ => 2 };",
        "'n' is not a pattern",
    ),
    (
        "enum E { A, B } let n = match E::A { E::A => 1, E::B if true => 2 };",
        "missing E::B",
    ),
    ("let n = match 1 { _ if true => 1 };", "missing _"),
    (
        "let n = match 1 { _ if 2 => 1, _ => 2 };",
        "a condition must be a bool",
    ),
    // `impl` and methods (S26).
    (
        "impl Q { func f(&self) -> number { self.x } }",
        "unknown type 'Q'",
    ),
    (
        "impl Array { }",
        "'Array' has type parameters: write 'impl Array<T, N>'",
    ),
    (
        "impl Building { func sensor(&self) { } }",
        "'Building' has a method 'sensor' already",
    ),
    (
        "enum E { A } impl E { func A() { } }",
        "'E::A' is already a variant",
    ),
    (
        "struct P { x: number } impl P { func f() { } } impl P { func f(&self) { } }",
        "'P' has a function 'f' already: write 'overload func' to add a version of it",
    ),
    (
        "struct P { x: number, y: number } impl P { func new(x: number) -> P { P { x, y: 0 } } func get(&self) -> number { self.x } func add(&mut self, n: number) { self.x += n; } func take(self) -> P { self } func swap(&mut self, other: &mut P) { let t = self.x; self.x = other.x; other.x = t; } } let p = P::new(1); p.add(1);",
        "cannot assign to immutable variable 'p' (declare it with 'let mut')",
    ),
    (
        "struct P { x: number, y: number } impl P { func new(x: number) -> P { P { x, y: 0 } } func get(&self) -> number { self.x } func add(&mut self, n: number) { self.x += n; } func take(self) -> P { self } func swap(&mut self, other: &mut P) { let t = self.x; self.x = other.x; other.x = t; } } func f(p: &P) { p.add(1); }",
        "cannot write through a shared reference",
    ),
    (
        "struct P { x: number, y: number } impl P { func new(x: number) -> P { P { x, y: 0 } } func get(&self) -> number { self.x } func add(&mut self, n: number) { self.x += n; } func take(self) -> P { self } func swap(&mut self, other: &mut P) { let t = self.x; self.x = other.x; other.x = t; } } func f(p: &mut P) { p.take(); }",
        "'P::take' takes 'self' by value, which can't be moved out of a reference",
    ),
    (
        "struct P { x: number, y: number } impl P { func new(x: number) -> P { P { x, y: 0 } } func get(&self) -> number { self.x } func add(&mut self, n: number) { self.x += n; } func take(self) -> P { self } func swap(&mut self, other: &mut P) { let t = self.x; self.x = other.x; other.x = t; } } func f(p: P) { p.add(1); }",
        "cannot assign to immutable parameter 'p'",
    ),
    (
        "struct P { x: number, y: number } impl P { func new(x: number) -> P { P { x, y: 0 } } func get(&self) -> number { self.x } func add(&mut self, n: number) { self.x += n; } func take(self) -> P { self } func swap(&mut self, other: &mut P) { let t = self.x; self.x = other.x; other.x = t; } } P::new(1).add(2);",
        "'P::add' changes what it is called on, which is a temporary value here",
    ),
    (
        "struct P { x: number, y: number } impl P { func new(x: number) -> P { P { x, y: 0 } } func get(&self) -> number { self.x } func add(&mut self, n: number) { self.x += n; } func take(self) -> P { self } func swap(&mut self, other: &mut P) { let t = self.x; self.x = other.x; other.x = t; } } let p = P::new(1); p.new(2);",
        "'P::new' takes no 'self': call it as 'P::new(…)'",
    ),
    (
        "struct P { x: number, y: number } impl P { func new(x: number) -> P { P { x, y: 0 } } func get(&self) -> number { self.x } func add(&mut self, n: number) { self.x += n; } func take(self) -> P { self } func swap(&mut self, other: &mut P) { let t = self.x; self.x = other.x; other.x = t; } } let p = P::new(1); p.nope(2);",
        "a P has no method 'nope'",
    ),
    (
        "struct P { x: number, y: number } impl P { func new(x: number) -> P { P { x, y: 0 } } func get(&self) -> number { self.x } func add(&mut self, n: number) { self.x += n; } func take(self) -> P { self } func swap(&mut self, other: &mut P) { let t = self.x; self.x = other.x; other.x = t; } } let p = P::new(1); p.x();",
        "'x' is a field of a P, not a method",
    ),
    (
        "struct P { x: number, y: number } impl P { func new(x: number) -> P { P { x, y: 0 } } func get(&self) -> number { self.x } func add(&mut self, n: number) { self.x += n; } func take(self) -> P { self } func swap(&mut self, other: &mut P) { let t = self.x; self.x = other.x; other.x = t; } } let p = P::new(1); print(p.get);",
        "'P::get' is a function; functions can only be called",
    ),
    (
        "struct P { x: number, y: number } impl P { func new(x: number) -> P { P { x, y: 0 } } func get(&self) -> number { self.x } func add(&mut self, n: number) { self.x += n; } func take(self) -> P { self } func swap(&mut self, other: &mut P) { let t = self.x; self.x = other.x; other.x = t; } } let f = [P::new];",
        "'P::new' is a function; functions can only be called",
    ),
    (
        "struct P { x: number, y: number } impl P { func new(x: number) -> P { P { x, y: 0 } } func get(&self) -> number { self.x } func add(&mut self, n: number) { self.x += n; } func take(self) -> P { self } func swap(&mut self, other: &mut P) { let t = self.x; self.x = other.x; other.x = t; } } let f = P::nope;",
        "'P' is a struct, which has no variants",
    ),
    (
        "struct P { x: number, y: number } impl P { func new(x: number) -> P { P { x, y: 0 } } func get(&self) -> number { self.x } func add(&mut self, n: number) { self.x += n; } func take(self) -> P { self } func swap(&mut self, other: &mut P) { let t = self.x; self.x = other.x; other.x = t; } } P::nope(1);",
        "struct 'P' has no function 'nope'",
    ),
    (
        "struct P { x: number, y: number } impl P { func new(x: number) -> P { P { x, y: 0 } } func get(&self) -> number { self.x } func add(&mut self, n: number) { self.x += n; } func take(self) -> P { self } func swap(&mut self, other: &mut P) { let t = self.x; self.x = other.x; other.x = t; } } let p = P::new(1); print(p.get(1));",
        "'P::get' takes 0 argument(s), but 1 were given",
    ),
    (
        "struct P { x: number, y: number } impl P { func new(x: number) -> P { P { x, y: 0 } } func get(&self) -> number { self.x } func add(&mut self, n: number) { self.x += n; } func take(self) -> P { self } func swap(&mut self, other: &mut P) { let t = self.x; self.x = other.x; other.x = t; } } let p = P::new(true);",
        "expected a number, found a bool",
    ),
    (
        "struct P { x: number, y: number } impl P { func new(x: number) -> P { P { x, y: 0 } } func get(&self) -> number { self.x } func add(&mut self, n: number) { self.x += n; } func take(self) -> P { self } func swap(&mut self, other: &mut P) { let t = self.x; self.x = other.x; other.x = t; } } print(P::get(P::new(1)));",
        "&",
    ),
    (
        "struct P { x: number, y: number } impl P { func new(x: number) -> P { P { x, y: 0 } } func get(&self) -> number { self.x } func add(&mut self, n: number) { self.x += n; } func take(self) -> P { self } func swap(&mut self, other: &mut P) { let t = self.x; self.x = other.x; other.x = t; } } let mut p = P::new(1); p.swap(&mut p);",
        "'p' is mutably borrowed twice in one call while one borrow is '&mut'",
    ),
    (
        "struct P { x: number, y: number } impl P { func new(x: number) -> P { P { x, y: 0 } } func get(&self) -> number { self.x } func add(&mut self, n: number) { self.x += n; } func take(self) -> P { self } func swap(&mut self, other: &mut P) { let t = self.x; self.x = other.x; other.x = t; } } let p = P::new(1); let q = p.take(); print(p.x);",
        "'p' is used after it was moved",
    ),
    (
        "struct P { x: number, y: number } impl P { func new(x: number) -> P { P { x, y: 0 } } func get(&self) -> number { self.x } func add(&mut self, n: number) { self.x += n; } func take(self) -> P { self } func swap(&mut self, other: &mut P) { let t = self.x; self.x = other.x; other.x = t; } } let p: P; print(p.get());",
        "variable 'p' is used before it is assigned",
    ),
    (
        "struct P { x: number, y: number } impl P { func new(x: number) -> P { P { x, y: 0 } } func get(&self) -> number { self.x } func add(&mut self, n: number) { self.x += n; } func take(self) -> P { self } func swap(&mut self, other: &mut P) { let t = self.x; self.x = other.x; other.x = t; } } struct Q { p: P } let q = Q { p: P::new(1) }; let p = q.p.take();",
        "cannot move a field out of a struct",
    ),
    (
        "struct S { v: Array<number, 2> } impl S { func set(&mut self, n: number) { self.v[0] = n; } } let mut s = S { v: [1, 2] }; for x in s.v { s.set(x); }",
        "while a 'for' loop iterates over it",
    ),
    (
        "enum E { A, B } impl E { func next(self) -> E { match self { E::A => E::B, E::B => E::A } } func first() -> E { E::A } } E::B();",
        "'E::B' is a variant, not a function",
    ),
    (
        "enum E { A, B } impl E { func next(self) -> E { match self { E::A => E::B, E::B => E::A } } func first() -> E { E::A } } E::nope();",
        "enum 'E' has no function 'nope'",
    ),
    (
        "enum E { A, B } impl E { func next(self) -> E { match self { E::A => E::B, E::B => E::A } } func first() -> E { E::A } } E::A.nope();",
        "has no method 'nope'",
    ),
    ("Nope::f();", "unknown type 'Nope'"),
    ("Unit::f();", "'Unit' has no function 'f'"),
    ("let x = 1; x.f();", "a number has no method 'f'"),
    (
        "struct J { x: number } impl J { func go(&self, u: Unit) { u.move(self.x, 0); } } J { x: 1 }.go(@unit);",
        "'J::go' controls its unit 'u'",
    ),
    // Defaults (S27).
    (
        "enum E { A, B } const N = 3; func f(a: number, b: number = N * 2, c: bool = false, s: str = \"x\", e: E = E::B, i: Item = @lead, u: Unit = null) -> number { if c { a } else { a + b + number(e) } } f();",
        "'f' takes 1 to 7 argument(s), but 0 were given",
    ),
    (
        "func f(a: number = 1, b: number) { }",
        "parameter 'b' needs a default too",
    ),
    (
        "func f(a: number = true) { }",
        "expected a number, found a bool",
    ),
    ("func f(a: number = null) { }", "expected a number"),
    (
        "func f(a: number = @time) { }",
        "this isn't constant: a default is",
    ),
    ("func f(a: number, b: number = a) { }", "unknown name 'a'"),
    ("func f(a: number = 1 / 0) { }", "no result"),
    (
        "func f(a: &number = 1) { }",
        "a reference parameter can't have a default",
    ),
    (
        "func f(a: number = 1) { } f(2, 3);",
        "'f' takes 0 to 1 argument(s), but 2 were given",
    ),
    // Tuples (S28).
    (
        "let (a, b) = 1;",
        "expected a tuple of 2 parts, found a number",
    ),
    (
        "let (a, b) = (1, 2, 3);",
        "a (number, number, number) has 3 parts, but 2 are named",
    ),
    ("let (a, a) = (1, 2);", "'a' names two parts"),
    (
        "let (a, b) = (1, 2); a = 3;",
        "cannot assign to immutable variable 'a'",
    ),
    (
        "let t = (1, 2); print(t.2);",
        "a (number, number) has no part '2'",
    ),
    (
        "let t = (1, 2); print(t);",
        "cannot print a (number, number)",
    ),
    (
        "let t: (number, bool) = (1, 2);",
        "expected a (number, bool), found a (number, number)",
    ),
    ("let t = (null, 1);", "the type of this 'null' isn't known"),
    (
        "let t = (1, 2); let u = t; print(t.0);",
        "'t' is used after it was moved",
    ),
    (
        "let t = (1, [2]); let a = t.1;",
        "cannot move a field out of a struct",
    ),
    ("let x = 1; print(x.0);", "a number has no fields"),
    (
        "struct P { t: (P, number) }",
        "struct 'P' contains itself (P -> (P, number) -> P)",
    ),
    // What only a world processor has (MINDUSTRY.md W10).
    (
        "explode(@crux, 1, 2, 3, 4, true, true, true, true);",
        "only a world processor has 'explode': write 'processors { main: world }'",
    ),
    (
        "@this.set_prop(@health, 1);",
        "only a world processor has 'set_prop'",
    ),
    ("print(@server);", "only a world processor has '@server'"),
    (
        "processors { main: world } func ban(n: number) { print(n); } ",
        "'ban' is a built-in function",
    ),
    (
        "processors { main: world } @this.set_prop(@efficiency, 1);",
        "'@efficiency' of a Building can't be changed, only @health, @team, @totalPower",
    ),
    (
        "processors { main: world } @unit.set_prop(@team, 1);",
        "expected a Team, found a number",
    ),
    (
        "processors { main: world } @unit.set_prop(@water, 1);",
        "'set_prop' takes a property, such as @health, or an item or liquid, not a Liquid",
    ),
    (
        "processors { main: world } let x = 1; sync(x);",
        "'sync' takes the name of an exposed variable",
    ),
    (
        "processors { main: world } let r = WorldRule::Wave; set_rule(r, 1);",
        "expected a constant WorldRule::… variant",
    ),
    (
        "processors { main: world } apply_status(@unit, @rain, 1);",
        "expected a StatusEffect, found a Weather",
    ),
    // Generics (S29).
    (
        "func f<T>(x: T) -> number { x + 1 } f(1); f(true);",
        "'+' needs numbers, found a bool (in 'f<bool>')",
    ),
    // What doesn't depend on the instance is wrong in each.
    (
        "func f<const N>(a: &Array<number, N>) { for i in 3..0 { } } f(&[1]);",
        "it counts up from 3 to 0; to count down, add 'step -1' after it (in 'f<1>')",
    ),
    (
        "func f<const N>(a: &Array<number, N>) -> number { a[1] } f(&[1]);",
        "index 1 is out of range for Array<number, 1> (valid: 0 to 0) (in 'f<1>')",
    ),
    (
        "func f<const N>(a: &Array<number, N>) -> number { if N > 1 { 0 } else { a[1] } } f(&[1]);",
        "index 1 is out of range for Array<number, 1> (valid: 0 to 0) (in 'f<1>')",
    ),
    (
        "func f<const N>(a: &Array<number, N>) { if N > 1 { a[1] = true; } } f(&[1]);",
        "expected a number, found a bool",
    ),
    (
        "const N = 1; let a = [1]; if N > 1 { print(a[1]); }",
        "index 1 is out of range",
    ),
    (
        "func f<T>() {} f();",
        "nothing here says what 'T' of 'f' stands for: write it, as in 'f::<…>'",
    ),
    (
        "func f<T>(x: T) {} f(null);",
        "nothing here says what 'T' of 'f' stands for",
    ),
    (
        "struct S<T> { x: T } let s = S { x: null };",
        "nothing here says what 'T' of 'S' stands for: give the type, as in 'let x: S<…> = …'",
    ),
    (
        "struct S<T> { x: T } let s: S = 1;",
        "'S<T>' takes 1 type argument(s), but 0 were given",
    ),
    (
        "struct S<T> { x: T } impl S { }",
        "'S' has type parameters: write 'impl S<T>'",
    ),
    (
        "struct S { x: number } impl S<T> { }",
        "'S' has no type parameters",
    ),
    (
        "func f<T>(a: T, b: T) {} f(1, true);",
        "expected a number, found a bool",
    ),
    (
        "struct S<T> { x: S<T> } func f(s: &S<number>) {}",
        "struct 'S<number>' contains itself",
    ),
    (
        "func f<T>(x: &T) { f(&(1, copy(x))); } f(&1);",
        "'f' is used with ever larger types",
    ),
    (
        "func f<T, T>(x: T) {}",
        "type parameter 'T' is declared twice",
    ),
    ("func f<number>() {}", "'number' is a built-in type"),
    (
        "func f<const N>() {} f::<number>();",
        "'N' stands for a whole number or a constant",
    ),
    (
        "func f<const N>() {} let n = 2; f::<n>();",
        "'N' stands for a whole number or a constant",
    ),
    (
        "func f<T>() {} f::<3>();",
        "'T' is a type, not a number: found 3",
    ),
    (
        "func f<T>(x: T) {} f::<number, bool>(1);",
        "'f<T>' takes 1 type argument(s), but 2 were given",
    ),
    (
        "func f(x: number) {} f::<number>(1);",
        "'f' does not take type arguments",
    ),
    ("f::<number>(1);", "unknown function 'f'"),
    (
        "func f<T>(x: T) {} let g = f::<number>;",
        "'f' is a function; functions can only be called",
    ),
    (
        "func f<const N>(x: N) {} f::<1>(1);",
        "'N' stands for a number, 1, not a type",
    ),
    (
        "func f<T>(x: T) -> T { let y: T; y } f(1); f(true);",
        "variable 'y' is used before it is assigned (in 'f<number>')",
    ),
    (
        "func f<T>(x: T, y: number) {} f(1);",
        "'f' takes 2 argument(s), but 1 were given",
    ),
    // `Vec` (S31).
    (
        "let mut v: Vec<number, 4> = Vec::new(); v.len = 1;",
        "the length of a Vec changes with 'push'",
    ),
    (
        "let mut v: Vec<number, 4> = Vec::new(); v.items[0] = 1;",
        "the elements of a Vec are reached with 'v[i]'",
    ),
    (
        "let mut v: Vec<number, 4> = Vec::new(); v.push(true);",
        "expected a number, found a bool",
    ),
    (
        "let mut v: Vec<number, 4> = Vec::new(); print(v[4]);",
        "index 4 is out of range for Vec<number, 4>",
    ),
    (
        "let mut v: Vec<number, 4> = Vec::new(); for x in v { v.push(x); }",
        "while a 'for' loop iterates over it",
    ),
    (
        "let mut v: Vec<number, 4> = Vec::new(); let w = v; v.push(1);",
        "'v' is used after it was moved",
    ),
    (
        "let v: Vec<number, 4> = Vec::new(); v.push(1);",
        "cannot assign to immutable variable 'v'",
    ),
    (
        "let v = Vec { items: [1], len: 1 };",
        "a Vec is made with 'Vec::new()'",
    ),
    (
        "let v = Vec::new();",
        "nothing here says what 'T', 'CAP' of 'Vec::new' stands for",
    ),
    (
        "let v: Vec<number, 0> = Vec::new();",
        "an array length must be a whole number of at least 1 (in 'Vec<number, 0>')",
    ),
    (
        "struct P { x: number, y: () } let v: Vec<P, 2> = Vec::new(); print(v.contains(P { x: 1, y: () }));",
        "values of type P cannot be compared with '=='",
    ),
    (
        "struct P { x: number, y: number } let v: Vec<P, 2> = Vec::new(); let p = v[0];",
        "cannot move an element out of an array",
    ),
    ("struct Vec { x: number }", "'Vec' is a type of the library"),
    (
        "impl Vec<T, CAP> { func push() {} }",
        "'Vec' has a function 'push' already: write 'overload func' to add a version of it",
    ),
    ("func f<Vec>(x: Vec) {}", "'Vec' is a built-in type"),
    ("import Vec;", "'Vec' is a type of the library"),
    // Closures (S32).
    (
        "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } print(apply(|x| true, 1));",
        "the closure should give a number, not a bool",
    ),
    (
        "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } go(|| rand(1));",
        "not a number; to drop it, write '{ …; }'",
    ),
    (
        "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } print(apply(|x, y| x, 1));",
        "the closure takes 2 argument(s), but is called with 1",
    ),
    (
        "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } print(apply(3, 1));",
        "expected a function, such as the closure '|x| …'",
    ),
    (
        "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } print(apply(zz, 1));",
        "unknown name 'zz'",
    ),
    (
        "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } print(apply(go, 1));",
        "'go' is no function of one type",
    ),
    (
        "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } func three() -> number { 3 } print(apply(three, 1));",
        "'three' takes 0 argument(s), but is called with 1",
    ),
    (
        "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } func not_it(b: bool) -> number { 3 } print(apply(not_it, 1));",
        "'not_it' takes a bool, not a number",
    ),
    (
        "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } let mut n = 0; both(&mut n, || { n += 1; });",
        "'n' is borrowed in a call that is also given a closure which uses it",
    ),
    (
        "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } let mut v: Vec<number, 2> = Vec::new(); func each(v: &Vec<number, 2>, f: func()) { f(); } each(&v, || v.clear());",
        "'v' is borrowed in a call that is also given a closure",
    ),
    (
        "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } let f = |x| x; print(f(1));",
        "nothing here says what 'x' is: write its type",
    ),
    (
        "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } let n = 0; go(|| { n += 1; });",
        "cannot assign to immutable variable 'n'",
    ),
    (
        "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } let n: number; go(|| { n = 1; });",
        "variable 'n' is used before it is assigned",
    ),
    (
        "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } let a = [1, 2]; go(|| { let b = a; });",
        "cannot move 'a' in a closure, which may run again",
    ),
    (
        "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } for i in 0..3 { go(|| { break; }); }",
        "'break' outside of a loop",
    ),
    (
        "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } func un<T, U>(f: func(T) -> U) -> U { f(1) } print(un(|x| x));",
        "nothing here says what 'x' is",
    ),
    (
        "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } func un<T>(f: func() -> T) -> T { f() } print(un(|| { return 1; }));",
        "a closure with a 'return' says what it gives",
    ),
    (
        "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } func hold(f: func()) { let g = (f, 1); } hold(|| {});",
        "a function can only be called, kept with 'let', or given to another",
    ),
    (
        "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } func bad(f: func()) { f(1); } bad(|| {});",
        "takes 0 argument(s), but 1 were given",
    ),
    (
        "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } ubind @poly as u { go(|| { ubind @mono as w { w.move(1, 2); } }); }",
        "binds a unit, which would replace 'u'",
    ),
    (
        "func apply(f: func(number) -> number, x: number) -> number { f(x) } func go(f: func()) { f(); } func both(x: &mut number, f: func()) { *x += 1; f(); } func gen<T>(x: T, f: func(T) -> bool) -> bool { f(x) } func rec(n: number, f: func()) { if n > 0 { rec(n - 1, || f()); } } rec(3, || {});",
        "'rec' is used with ever larger types",
    ),
    // What is given to an unknown function is only checked (S15, S32).
    ("nothing(|x| x + 1);", "unknown function 'nothing'"),
];

#[test]
fn invalid_programs() {
    assert_errors(ERRORS);
}

#[test]
fn a_struct_literal_is_no_match_scrutinee() {
    assert!(check_source("struct P { } let n = match P { } { _ => 1 };").is_err());
}

#[test]
fn type_arguments_without_colons_are_one_error() {
    const DECLARED: &str = "func big<T, const N>(a: T) -> T { a } func one(a: number) -> number { a } \
         struct S { x: number } impl S { func f<T, const N>(a: T) -> T { a } } ";
    for (source, name) in [
        ("print(big<number, 2>(1));", "big"),
        ("print(big<number, 2>(1), 5);", "big"),
        ("print(big<str, 2>(\"a\"));", "big"),
        // Not that `one` is called with two arguments.
        ("let x = one(big<number, 2>(1));", "big"),
        ("let x = [big<number, 2>(1)];", "big"),
        ("print(S::f<number, 2>(1));", "S::f"),
        // In an instance.
        (
            "func g<T>(a: T) { print(big<T, 2>(a)); } g(1); g(true);",
            "big",
        ),
    ] {
        let hint =
            format!("type arguments in an expression need '::' before the '<': '{name}::<…>'");
        assert_eq!(errors(&format!("{DECLARED}{source}")), [hint], "{source}");
    }
    // What is wrong elsewhere is still reported.
    let two = errors(&format!("{DECLARED}print(big<number, 2>(1)); print(oops);"));
    assert_eq!(two.len(), 2, "{two:?}");
    // A variable may have the name of a function.
    let source = "let big = 1; let c = 5; let n = 2; print(big<n, c>(1));";
    assert!(errors(&format!("{DECLARED}{source}")).is_empty());
    // An unknown name isn't a function.
    assert_eq!(
        errors("let n = 1; print(oops<n, n>(1));"),
        ["unknown name 'oops'"]
    );
    assert_eq!(
        errors(&format!("{DECLARED}let f = big;")),
        ["'big' is no function of one type: give a closure that calls it, such as '|x| big(x)'"]
    );
}

#[test]
fn hints_are_only_given_where_they_fit() {
    for (source, message) in [
        // Content can't be subtracted from.
        (
            "let c = @titanium-conveyr;",
            "unknown constant '@titanium-conveyr'",
        ),
        // `*p` would move the struct out of the reference.
        (
            "struct P { x: number } func f(p: &P) { let q = p; }",
            "a reference can only be dereferenced or passed to a call; to copy its value, \
             write 'copy(p)'",
        ),
        (
            "func g(n: number) { } func f(c: &number) { g(c); }",
            "expected a number, found a reference &number; to read its value, write '*c'",
        ),
        // Nothing about `* 2` as a statement.
        (
            "print({ if true { 5 } else { 6 } * 2 });",
            "this statement ends at its '}'; to use its value with the '*' after it, put \
             parentheses around the 'if'",
        ),
        (
            "struct S { x: number } impl S { func f<T, const N>(&self, a: T) -> T { a } } \
             let s = S { x: 1 }; print(s.f<number, 2>(1));",
            "a method called with '.' takes no type arguments: leave them out if they follow \
             from the call, or call it by its type, as in 'Type::f::<…>(…)'",
        ),
        // The next line is a statement of its own.
        (
            "func f(n: &mut number) { if true { 5 } else { 6 }\n*n = 1; }",
            "this expression has type number; add ';' to discard its value, or use it as the \
             block's final expression",
        ),
    ] {
        assert_eq!(errors(source), [message]);
    }
    // Fields, functions and variables that may have these names.
    assert!(
        errors(
            "struct P { f: number } let p = P { f: 1 }; let n = 2; let then = 3; let do = 4; \
             func g(a: bool, b: bool) { } g(p.f<n, then>(do)); \
             func elif(a: bool) { } if p.f < n { } elif(true);"
        )
        .is_empty()
    );
    // Two comparisons, not type arguments.
    assert!(errors("func f(a: bool, b: bool) { } let x = 1; f(x < x, x > (2));").is_empty());
}

#[test]
fn errors_are_collected_and_sorted() {
    let (_, result) = check_source("let a = x; let b = y; let c: number = true;").unwrap();
    let texts: Vec<String> = result.errors.iter().map(|e| e.to_string()).collect();
    assert_eq!(
        texts,
        [
            "1:9: unknown name 'x'",
            "1:20: unknown name 'y'",
            "1:39: expected a number, found a bool",
        ]
    );
}

#[test]
fn errors_do_not_cascade() {
    // One unknown name yields one error, not one per use of the result.
    assert_eq!(
        errors("let a = x + 1; let b = a * 2 == a; print(b);"),
        ["unknown name 'x'"]
    );
}

const REFERENCE_ERRORS: &[(&str, &str)] = &[
    (
        "func f(a: &mut number) { a = 3; }",
        "cannot assign to reference parameter 'a'; write through it with '*a = …'",
    ),
    (
        "func f(a: &number) -> &number { a }",
        "reference types are only allowed as parameter types",
    ),
    (
        "func f(a: &number) -> &number { return a; }",
        "reference types are only allowed as parameter types",
    ),
    (
        "func g(a: &number) -> number { *a } func f(a: &number) -> number { g({ a }) }",
        "a reference can only be dereferenced or passed to a call; to read its value, write '*a'",
    ),
];

#[test]
fn reference_errors_do_not_cascade() {
    assert_each(REFERENCE_ERRORS, |(source, message)| {
        errors(source) == [message]
    });
}

#[test]
fn a_reference_value_is_still_reported_without_a_reference_return() {
    // Only a rejected `-> &T` silences the reference it returns.
    assert_eq!(
        errors("func f(a: &number) -> number { a }"),
        ["a reference can only be dereferenced or passed to a call; to read its value, write '*a'"]
    );
}

#[test]
fn unreachable_code_is_reported_once() {
    assert_eq!(
        errors("func f() { return; print(1); print(2); }"),
        ["unreachable code"]
    );
}

// The tables the checker produces.

#[test]
fn expression_types_are_recorded() {
    let (program, result) = check_source(
        "struct P { x: number } enum E { A } let p = P { x: 1 }; let e = E::A; \
         let s = \"a\"; let b = 1 < 2; let i = @copper; let a = [1, 2];",
    )
    .unwrap();
    assert!(result.is_ok());
    let types: Vec<Type> = program
        .statements()
        .map(|stmt| match &stmt.kind {
            StmtKind::Let(l) => result.types[&l.value.as_ref().unwrap().id].clone(),
            _ => panic!("only lets"),
        })
        .collect();
    assert_eq!(
        types,
        [
            Type::Struct("P".into()),
            Type::Enum("E".into()),
            Type::Str,
            Type::Bool,
            Type::Item,
            Type::Array(Type::Number.into(), 2),
        ]
    );
}

#[test]
fn names_resolve_to_the_binding_in_scope() {
    let (program, result) = check_source("let x = 1; let x = x + 1; print(x);").unwrap();
    let statements: Vec<_> = program.statements().collect();
    let [first, second, call] = &statements[..] else {
        panic!("three statements");
    };
    let StmtKind::Let(l) = &second.kind else {
        panic!("a let");
    };
    let value = l.value.as_ref().unwrap();
    let ExprKind::Binary {
        op: BinaryOp::Add,
        left,
        ..
    } = &value.kind
    else {
        panic!("a sum");
    };
    let StmtKind::Expr { expr, .. } = &call.kind else {
        panic!("a call");
    };
    let ExprKind::Call { args, .. } = &expr.kind else {
        panic!("a call");
    };
    let names = [left.id, args[0].id].map(|n| result.names[&n].clone());
    let declared = [first.id, second.id].map(|n| Resolved::Binding(result.declared[&n]));
    assert_eq!(names, declared);
    assert_ne!(names[0], names[1]);
}

#[test]
fn recursive_functions_are_recorded() {
    let (_, result) =
        check_source("func a() { b(); } func b() { a(); } func c() { c(); } func d() { a(); }")
            .unwrap();
    assert!(result.is_ok());
    assert_eq!(result.recursive.len(), 3);
    assert!(
        ["a", "b", "c"]
            .iter()
            .all(|&f| result.recursive.contains(f))
    );
}

// S17: an array can't change while a `for` loop iterates over it.

const ITERATED_READ: &[&str] = &[
    "let a = [1, 2]; for x in a { print(a[0] + x); }",
    "struct S { items: Array<number, 2>, count: number } let mut s = S { items: [1, 2], count: 0 }; for x in s.items { s.count += x; }",
    "let mut g = [[1, 2], [3, 4]]; for x in g[0] { g[1][0] = x; }",
    "func f(r: &number) { } let a = [1, 2]; for x in a { f(&a[0]); }",
    "let mut a = [1, 2]; for x in a { print(x); } a[0] = 3;",
    "let mut b = [1, 2]; for x in [1, 2] { b[0] = x; }",
    "let mut a = [1, 2]; for i in 0..2 { a[i] = i; }",
];

const ITERATED_CHANGED: &[&str] = &[
    "let mut a = [1, 2]; for x in a { a[0] = x; }",
    "let mut a = [1, 2]; for x in a { a[0] += 1; }",
    "let mut a = [1, 2]; for x in a { a = [3, 4]; }",
    "func f(r: &mut number) { } let mut a = [1, 2]; for x in a { f(&mut a[1]); }",
    "func f(r: &mut Array<number, 2>) { } let mut a = [1, 2]; for x in a { f(&mut a); }",
    "struct S { items: Array<number, 2> } let mut s = S { items: [1, 2] }; for x in s.items { s = S { items: [3, 4] }; }",
    "func f(r: &mut Array<number, 2>) { for x in *r { r[0] = x; } }",
    "func g(r: &mut Array<number, 2>) { } func f(r: &mut Array<number, 2>) { for x in r { g(r); } }",
    "let mut a = [1, 2]; for x in a { for y in [1] { a[1] = y; } }",
];

#[test]
fn an_iterated_array_may_only_be_read() {
    assert_each(ITERATED_READ, |source| errors(source).is_empty());
    assert_each(ITERATED_CHANGED, |source| {
        errors(source)
            .iter()
            .any(|m| m.contains("while a 'for' loop iterates over it"))
    });
}

// `null` (S19).

const NULL: &[&str] = &[
    "let mut a: Unit; let mut b: Building; a = null; b = null;",
    "let mut a: Unit; if a == null { a = @unit; } print(a != null);",
    "let mut a: Unit; print(a);",        // starts as null
    "let a: Unit; a = @unit; print(a);", // still deferred init
    "let mut a: Item; print(a == null, a == @copper); a = lookup_item(1); a = null;",
    "func f(t: Team, b: Block) { print(t == null, b == null); } f(null, null);",
];

const NOT_NULL: &[(&str, &str)] = &[
    ("let x = null;", "cannot infer a type from 'null'"),
    ("let n: number = null;", "expected a number, found a null"),
    ("print(null == null);", "cannot be compared"),
    ("let mut n: number; print(n);", "before it is assigned"),
    ("let a: Unit = null; print(a == 0);", "cannot compare"),
    ("let mut s: str = null;", "expected a str, found a null"),
];

#[test]
fn null_is_for_what_can_be_absent() {
    assert_each(NULL, |source| errors(source).is_empty());
    assert_errors(NOT_NULL);
}

#[test]
fn a_missing_borrow_is_reported_once() {
    // The value isn't moved too, which would make its next use an error.
    assert_eq!(
        errors(
            "struct P { x: number } func f(p: &P) { } let p = P { x: 1 }; f(p); f(&p); print(p.x);"
        ),
        ["expected a &P; pass a borrow such as '&x'"]
    );
    assert_eq!(
        errors("func f(r: &mut number) { } f(&mut 1);").len(),
        1,
        "a borrow that failed is accepted as any type"
    );
}

#[test]
fn links_that_clash_are_reported_once() {
    // A remote processor whose block is taken has no variables to look up.
    assert_eq!(
        errors("link a = processor1; remote b = processor1 { x: number };"),
        ["block 'processor1' is already linked"]
    );
}

/// Operations that take one of several types, and what content has (W2, W9).
#[test]
fn what_operations_take() {
    let link = "link b = sorter1; ";
    let valid = [
        "b.configure(@copper); b.configure(b); b.configure(null); b.configure(@poly);",
        "let i: Item = @copper; print(b.sensor(i) + b.sensor(@water) + b.sensor(@poly));",
        "print_char(65); print_char(@copper); draw b as d { d.image(0, 0, b, 1, 0); }",
        "print(@copper.sensor(@name), @crux.sensor(@color), @router.sensor(@copper));",
        "func f() -> number { stop() } print(f());",
        "let x: number; if @tick > 1 { x = 1; } else { stop(); } print(x);",
        "const X = round(2.5) + sign(-3) + mod_floor(-1, 4); let a = [0; X]; print(a[4]);",
    ];
    for source in valid {
        assert_eq!(errors(&format!("{link}{source}")), [""; 0], "{source}");
    }
    let cases = [
        (
            "b.configure(5);",
            "expected an Item, a Liquid, a UnitType, a Block or a Building, found a number",
        ),
        (
            "print_char(null);  print_char(\"a\");",
            "expected a number, an Item, a Liquid, a UnitType or a Block, found a str",
        ),
        (
            "print(@copper.sensor(@health));",
            "an Item has no property '@health'",
        ),
        (
            "print(@poly.sensor(@type));",
            "a UnitType has no property '@type'",
        ),
        (
            "print(b.sensor(@id));",
            "only content, such as @copper, has '@id'",
        ),
        (
            "print(@router.sensor(@water));",
            "'sensor' takes a property, such as @size, or an item, not a Liquid",
        ),
        (
            "print(@copper.sensor(@lead));",
            "'sensor' takes a property, such as @id, not an Item",
        ),
        (
            "let a = TextAlign::Left; draw b as d { d.print(0, 0, \"\", a); }",
            "expected a constant TextAlign::… variant",
        ),
        (
            "draw b as d { d.print(0, 0, TextAlign::Left); }",
            "'d.print' takes the text that it shows: d.print(x, y, text, align)",
        ),
        (
            "draw b as d { d.print(0, 0, [1], TextAlign::Left); }",
            "cannot print an Array<number, 1>",
        ),
        ("print(b.print_flush());", "cannot print '()'"),
        ("func stop() { }", "'stop' is a built-in function"),
    ];
    for (source, expected) in cases {
        let found = errors(&format!("{link}{source}"));
        assert!(
            found.len() == 1 && found[0].contains(expected),
            "{source}: {found:?}"
        );
    }
}

/// An `impl` block with type parameters, of what has none, is one error, whatever calls its
/// functions (S15, S29).
#[test]
fn an_impl_of_no_generic_type_is_one_error() {
    let imp = |of: &str| format!("impl {of}<T> {{ func size(n: T) -> number {{ 1 }} }}");
    let calls = [
        "",
        "print({}::size(1));",
        "print({}::<number>::size(1));",
        "const X = {}::size(1); print(X);",
        "func f() -> number { {}::size(1) } print(f());",
    ];
    for (declared, of, message) in [
        ("", "Stack", "unknown type 'Stack'"),
        ("struct S { x: number }", "S", "'S' has no type parameters"),
        ("enum E { A, B }", "E", "'E' has no type parameters"),
        ("", "number", "'number' has no type parameters"),
    ] {
        for call in calls {
            let source = format!("{declared} {} {}", imp(of), call.replace("{}", of));
            assert_eq!(errors(&source), [message], "{source}");
        }
    }
    // On a value too.
    for (source, message) in [
        (
            "struct S { x: number } impl S<T> { func get(&self, n: T) -> T { n } } \
             let s = S { x: 1 }; print(s.get(1));",
            "'S' has no type parameters",
        ),
        (
            "enum E { A, B } impl E<T> { func get(self, n: T) -> T { n } } print(E::A.get(1));",
            "'E' has no type parameters",
        ),
        (
            "struct S<T> { x: T } impl S<T, U> { func get(n: U) -> number { 1 } } \
             print(S::<number, number>::get(1));",
            "'S' has type parameters: write 'impl S<T>'",
        ),
    ] {
        assert_eq!(errors(source), [message], "{source}");
    }
}

/// The checker's warnings about a program without errors.
#[track_caller]
fn warnings(source: &str) -> Vec<String> {
    let (_, result) = check_source(source).unwrap_or_else(|e| panic!("{source}: {e}"));
    assert!(result.is_ok(), "{source}: {:?}", result.errors);
    let shown = |w: Diagnostic| format!("{}: {}", w.span.column, w.message);
    result.warnings.into_iter().map(shown).collect()
}

/// A statement whose value nothing uses, and that does nothing else (S55).
#[test]
fn statements_that_do_nothing_are_warned_about() {
    const UNUSED: &str = "nothing uses this value";
    for (source, expected) in [
        (
            "let mut s = 1; if @links > 2 { s == 3; } print(s);",
            "32: '==' only compares, and nothing uses the result: to assign, write '='",
        ),
        (
            "let mut a = [1]; a[0] == 3; print(a[0]);",
            "18: '==' only compares, and nothing uses the result: to assign, write '='",
        ),
        // What isn't a place can't be assigned to.
        ("let s = 1; s + 1 == 3;", "12: nothing uses this value"),
        ("let s = 1; s != 3;", "12: nothing uses this value"),
        (
            "let t = 1; t + 1;",
            "12: nothing uses this value: to change a variable, write '+='",
        ),
        (
            "let t = [1]; t[0] ** 2;",
            "14: nothing uses this value: to change a variable, write '**='",
        ),
        ("let t = 1; 1 + t;", "12: nothing uses this value"),
        ("let t = 1; -t;", "12: nothing uses this value"),
        ("let t = 1; t;", "12: nothing uses this value"),
        ("1;", "1: nothing uses this value"),
        ("\"use\";", "1: nothing uses this value"),
        ("@copper;", "1: nothing uses this value"),
        ("enum E { A, B } E::A;", "17: nothing uses this value"),
        ("let a = [1, 2]; a[0];", "17: nothing uses this value"),
        ("let a = [1, 2]; a.len;", "17: nothing uses this value"),
        ("let a = [1, 2]; a[0..1];", "17: nothing uses this value"),
        ("(1, 2);", "1: nothing uses this value"),
        ("[1, 2];", "1: nothing uses this value"),
        ("0..3;", "1: nothing uses this value"),
        (
            "struct P { x: number } P { x: 1 };",
            "24: nothing uses this value",
        ),
        ("Option::Some(3);", "1: nothing uses this value"),
        // Built-in functions that only calculate, or only read.
        (
            "let x = 1.5; floor(x);",
            "14: nothing uses what 'floor' gives",
        ),
        (
            "let a = [1]; copy(&a);",
            "14: nothing uses what 'copy' gives",
        ),
        ("number(true);", "1: nothing uses what 'number' gives"),
        (
            "link c = container1; c.sensor(@copper);",
            "22: nothing uses what 'sensor' gives",
        ),
        // The right side of `and` and `or` may run or not, and here does nothing.
        (
            "let a = true; a and a == false;",
            "15: nothing uses this value",
        ),
        // One for a generic function, whatever it is called with.
        (
            "func f<T>(x: T) { 1 + 2; } f(1); f(true);",
            "19: nothing uses this value",
        ),
    ] {
        assert_eq!(warnings(source), [expected], "{source}");
    }
    assert!(warnings("1; 2;").iter().all(|w| w.ends_with(UNUSED)));
    assert_eq!(warnings("1; 2;").len(), 2);
}

#[test]
fn statements_that_do_something_are_not_warned_about() {
    for source in [
        // It may do anything, and its value is dropped.
        "func f() -> number { print(1); 2 } f();",
        "struct P { x: number } impl P { func grow(&mut self) -> number { self.x += 1; self.x } } \
         let mut p = P { x: 1 }; p.grow();",
        "let mut v: Vec<number, 4> = Vec::new(); v.push(1); v.pop();",
        // The right side runs only if the left one holds.
        "func f() -> bool { print(1); true } let a = @links > 1; a and f(); a or f(); a and not a or f();",
        // Values that are used.
        "func f(a: number) -> bool { a == 3 } print(f(1));",
        "let x = { let y = 1; y + 1 }; print(x);",
        "print(1);",
        "wait(1);",
        "();",
        "let mut n = 0; match n { 0 => n += 1, _ => () }",
        "let mut n = 0; if n == 0 { n += 1; } else { n -= 1; };",
        // An error says it already.
        "let mut n = 0; loop { n += 1; if n > 3 { break; } }",
        "ubind @poly as u { u.move(1, 2); }",
    ] {
        assert_eq!(warnings(source), [""; 0], "{source}");
    }
    // What is wrong isn't warned about too (S15).
    let (_, result) = check_source("nothing == 3; nothing + 1;").unwrap();
    assert_eq!(result.errors.len(), 2);
    assert_eq!(result.warnings, []);
}
