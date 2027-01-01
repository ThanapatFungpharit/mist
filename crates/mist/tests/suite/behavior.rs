//! Programs that every stage must keep the behavior of (DOCS §8.2): they
//! print the same on the reference interpreter before and after it.

use mist::semantics::check_source;
use mist_vm::interpreter::Options;
use mist_vm::{Ending, Outcome, interpret};

use crate::testing::{PROGRAMS, at_run_time};
use crate::{
    checker, closures, collections, conveniences, docs, enums, flow, forms, lists, lowered, parts,
    recursion, text, traits,
};

/// Every program to check behavior on: those here, the example of
/// GRAMMAR.md §8, and those the checker's tests accept; then the same with what they start
/// from known at run time only, where that is a program too.
pub fn programs() -> Vec<String> {
    let mut all = vec![docs::grammar_example()];
    for list in [PROGRAMS, checker::VALID, flow::ASSIGNED, flow::MOVED] {
        all.extend(list.iter().map(|p| (*p).to_owned()));
    }
    all.extend(
        HELD.iter()
            .chain(enums::PRINTED)
            .map(|(p, _)| (*p).to_owned()),
    );
    let more = text::PRINTED.iter().chain(parts::PRINTED);
    let more = more.chain(conveniences::PRINTED).chain(traits::PRINTED);
    let more = more.chain(closures::PRINTED).chain(collections::PRINTED);
    let more = more.chain(recursion::PRINTED).chain(forms::PRINTED);
    let more = more.chain(lists::PRINTED);
    all.extend(more.map(|(p, _)| (*p).to_owned()));
    let is_program =
        |source: &String| check_source(source).is_ok_and(|(_, found)| found.errors.is_empty());
    let later: Vec<String> = (all.iter())
        .filter_map(|p| at_run_time(p))
        .filter(is_program)
        .collect();
    assert!(later.len() > all.len() / 3, "{}", later.len());
    all.extend(later);
    all
}

/// An array used by value keeps its elements while code that runs before the
/// use changes the variable it came from (IR.md I4), and what each prints.
const HELD: &[(&str, &[&str])] = &[
    (
        "func f(a: Array<number, 2>, n: number) -> number { a[0] + n } func g(a: &Array<number, 2>, n: number) -> number { a[0] + n } struct S { a: Array<number, 2>, n: number } let mut v = [1, 2]; print(f(v, { v = [7, 8]; 0 })); print(v[0]);",
        &["1", "7"],
    ),
    (
        "func f(a: Array<number, 2>, n: number) -> number { a[0] + n } func g(a: &Array<number, 2>, n: number) -> number { a[0] + n } struct S { a: Array<number, 2>, n: number } let mut v = [1, 2]; print(g(&{ v }, { v = [7, 8]; 0 })); print(v[0]);",
        &["1", "7"],
    ),
    (
        "func f(a: Array<number, 2>, n: number) -> number { a[0] + n } func g(a: &Array<number, 2>, n: number) -> number { a[0] + n } struct S { a: Array<number, 2>, n: number } let mut s = S { a: [1, 2], n: 0 }; print(g(&{ s }.a, { s.a[0] = 7; 0 })); print(s.a[0]);",
        &["1", "7"],
    ),
    (
        "func f(a: Array<number, 2>, n: number) -> number { a[0] + n } func g(a: &Array<number, 2>, n: number) -> number { a[0] + n } struct S { a: Array<number, 2>, n: number } let mut v = [1, 2]; let s = S { a: v, n: { v = [7, 8]; 0 } }; print(s.a[0]); print(v[0]);",
        &["1", "7"],
    ),
    (
        "func f(a: Array<number, 2>, n: number) -> number { a[0] + n } func g(a: &Array<number, 2>, n: number) -> number { a[0] + n } struct S { a: Array<number, 2>, n: number } let mut v = [1, 2]; let m = [v, { v = [7, 8]; [0, 0] }]; print(m[0][0]); print(v[0]);",
        &["1", "7"],
    ),
    (
        "func f(a: Array<number, 2>, n: number) -> number { a[0] + n } func g(a: &Array<number, 2>, n: number) -> number { a[0] + n } struct S { a: Array<number, 2>, n: number } let mut v = [1, 2]; let mut m = [[0, 0], [0, 0]]; m[{ v = [7, 8]; 0 }] = v; print(m[0][0]);",
        &["1"],
    ),
    (
        "func f(a: Array<number, 2>, n: number) -> number { a[0] + n } func g(a: &Array<number, 2>, n: number) -> number { a[0] + n } struct S { a: Array<number, 2>, n: number } let mut v = [1, 2]; for x in { v } { v[1] = 9; print(x); } print(v[1]);",
        &["1", "2", "9"],
    ),
    (
        "struct S { a: Array<number, 2>, n: number } func k(a: &mut Array<number, 2>, b: Array<number, 2>) -> number { a[0] = 9; b[0] } func q(a: &mut Array<number, 2>, b: &Array<number, 2>) -> number { a[0] = 9; b[0] } func z(a: &mut Array<number, 2>, s: S) -> number { a[0] = 9; s.a[0] } let mut v = [1, 2]; print(k(&mut v, v));",
        &["1"],
    ),
    (
        "struct S { a: Array<number, 2>, n: number } func k(a: &mut Array<number, 2>, b: Array<number, 2>) -> number { a[0] = 9; b[0] } func q(a: &mut Array<number, 2>, b: &Array<number, 2>) -> number { a[0] = 9; b[0] } func z(a: &mut Array<number, 2>, s: S) -> number { a[0] = 9; s.a[0] } let mut v = [1, 2]; print(q(&mut v, &{ v }));",
        &["1"],
    ),
    (
        "struct S { a: Array<number, 2>, n: number } func k(a: &mut Array<number, 2>, b: Array<number, 2>) -> number { a[0] = 9; b[0] } func q(a: &mut Array<number, 2>, b: &Array<number, 2>) -> number { a[0] = 9; b[0] } func z(a: &mut Array<number, 2>, s: S) -> number { a[0] = 9; s.a[0] } let mut s = S { a: [1, 2], n: 0 }; print(z(&mut s.a, s));",
        &["1"],
    ),
];

#[test]
fn a_moved_array_keeps_its_elements() {
    for (source, printed) in HELD {
        assert_eq!(run(source).printed, *printed, "{source}");
    }
}

fn run(source: &str) -> Outcome {
    interpret(&lowered(source), &Options::default())
}

/// The interpreter itself computes what MLOG would: literal output.
#[test]
fn the_interpreter() {
    use Ending::*;
    let cases: &[(&str, &[&str], Ending)] = &[
        (
            "print(1 + 2 * 3); print(7 / 2); print(div_floor(-7, 2)); print(-7 % 3);",
            &["7", "3.5", "-4", "-1"],
            End,
        ),
        ("print(1 / 0); print(1 / 0 + 0);", &["null", "0"], End),
        // floor of a null quotient is 0; idiv of the same operands is null.
        (
            "print(floor(1 / 0)); print(div_floor(1, 0)); print(floor(-7 / 2));",
            &["0", "null", "-4"],
            End,
        ),
        (
            "print(~6); print(5 & 3); print(1 << 4); print(-5 >> 1);",
            &["-7", "1", "16", "-3"],
            End,
        ),
        ("for i in 0..2.5 { print(i); }", &["0", "1", "2"], End),
        (
            "let a = [1, 2]; let mut i = 0; while true { print(a[i]); i += 1; }",
            &["1", "2"],
            Stop,
        ),
        (
            "func fib(n: number) -> number { if n < 2 { n } else { fib(n - 1) + fib(n - 2) } } print(fib(10));",
            &["55"],
            End,
        ),
        (
            "func bump(r: &mut number) { *r += 1; } let mut a = [1, 2]; let i = 1; bump(&mut a[i]); print(a[1]);",
            &["3"],
            End,
        ),
        (
            "let mut x = 3; x **= 3; print(x); x &= 26; print(x); x |= 5; print(x); x ^= 7; print(x); x <<= 2; print(x); x >>= 3; print(x);",
            &["27", "26", "31", "24", "96", "12"],
            End,
        ),
        // Loops (SEMANTICS.md S17, S23, GRAMMAR.md D22).
        (
            "for i in 1..=3 { print(i); } for i in 10..0 step -4 { print(i); } for i in 2..=0 step -1 { print(i); } for i in 0..1 step 0.5 { print(i); } let n = 2; for i in 0..=n step 2 { print(i); } for i in 5..n { print(i); }",
            &[
                "1", "2", "3", "10", "6", "2", "2", "1", "0", "0", "0.5", "0", "2",
            ],
            End,
        ),
        (
            "outer: for i in 0..9 { for j in 0..9 { if j > i { continue outer; } if i * j == 4 { break outer; } print(i * 10 + j); } }",
            &["0", "10", "11", "20", "21"],
            End,
        ),
        (
            "struct P { x: number, v: Array<number, 2> } func f(p: &P) -> number { p.x * p.v[1] } let mut ps = [P { x: 1, v: [2, 3] }, P { x: 4, v: [5, 6] }]; ps[floor(rand(1))].x = 7; for i, p in ps { print(i); print(f(p)); for k, y in p.v { print(y - k); } } for p in { ps } { print(p.x); }",
            &["0", "21", "2", "2", "1", "24", "5", "5", "7", "4"],
            End,
        ),
        // `print` takes several values, each evaluated before any is printed (S13).
        (
            "func f(x: number) -> number { print(\"f\", x); x * 2 } let b = true; print(1, f(2), \"s\", f(3)); print(b and f(4) == 8);",
            &["f", "2", "f", "3", "1", "4", "s", "6", "f", "4", "true"],
            End,
        ),
        // A copy has storage of its own (S24).
        (
            "struct P { x: number, v: Array<number, 2> } func f(q: P) -> number { let mut p = q; p.x += 1; p.v[0] = 9; p.x } let mut p = P { x: 1, v: [2, 3] }; let mut q = copy(&p); q.v[1] = 7; q.x = 5; p.v[0] = 4; print(p.x, p.v[0], p.v[1], q.x, q.v[0], q.v[1]); print(f(copy(&p)), p.x, p.v[0]);",
            &["1", "4", "3", "5", "2", "7", "2", "1", "4"],
            End,
        ),
        (
            "func f(m: &mut Array<number, 2>) -> Array<number, 2> { let old = copy(m); m[0] = 8; old } let mut g = [[1, 2], [3, 4]]; let i = floor(rand(3)); let r = copy(&g[i]); g[i][0] = 5; let o = f(&mut g[i]); print(r[0], r[1], o[0], g[1][0], g[0][0]);",
            &["3", "4", "5", "8", "1"],
            End,
        ),
        // The numbers of variants and bools (S25).
        (
            "enum E { A = 3, B, C = -2, D } const N: number = number(E::D) * 10; func f(e: E) -> number { number(e) } let es = [E::A, E::B, E::C, E::D]; for e in es { print(f(e)); } print(N, number(true), number(1 > 2), number(rand(1) < 2) + 1); let a = [1, 2, 3]; let i = floor(rand(2)) + 1; print(a[number(i == 2)]);",
            &["3", "4", "-2", "-1", "-10", "1", "0", "2", "2"],
            End,
        ),
        (
            "enum E { A = 5, B = 70000, C } let mut n = 0; for i in 0..9 { let e = if i % 3 == 0 { E::A } else if i % 3 == 1 { E::B } else { E::C }; match e { E::A => { n += 1; }, E::B => { n += 10; }, E::C => { n += 100; } } } print(n); let es = [E::B, E::C, E::A]; print(number(es[floor(rand(3))]), es[2] == E::A);",
            &["333", "70001", "true"],
            End,
        ),
        // Methods (S26): what they are called on is evaluated first and once, and
        // written back.
        (
            "struct P { x: number, y: number } impl P { func new(x: number) -> P { P { x, y: 0 } } func get(&self) -> number { self.x } func add(&mut self, n: number) { self.x += n; } func take(self) -> P { self } func swap(&mut self, other: &mut P) { let t = self.x; self.x = other.x; other.x = t; } } let mut p = P::new(1); p.add(2); p.add(p.get()); print(p.get()); let mut q = P::new(10); p.swap(&mut q); print(p.x, q.x); let r = p.take(); print(r.x, P::new(4).take().get());",
            &["6", "10", "6", "10", "4"],
            End,
        ),
        (
            "struct P { x: number, y: number } impl P { func new(x: number) -> P { P { x, y: 0 } } func get(&self) -> number { self.x } func add(&mut self, n: number) { self.x += n; } func take(self) -> P { self } func swap(&mut self, other: &mut P) { let t = self.x; self.x = other.x; other.x = t; } } func next(n: &mut number) -> number { *n += 1; *n } let mut n = -1; let mut ps = [P::new(1), P::new(2), P::new(3)]; ps[next(&mut n)].add({ print(n); next(&mut n) * 10 }); print(n); let i = floor(rand(3)); ps[i].add(5); print(ps[0].x, ps[1].x, ps[2].x);",
            &["0", "1", "11", "7", "3"],
            End,
        ),
        (
            "struct P { x: number, y: number } impl P { func new(x: number) -> P { P { x, y: 0 } } func get(&self) -> number { self.x } func add(&mut self, n: number) { self.x += n; } func take(self) -> P { self } func swap(&mut self, other: &mut P) { let t = self.x; self.x = other.x; other.x = t; } } let mut p = P::new(1); p.add({ p.x = 5; 2 }); print(p.x); print(p.take().x + { p = P::new(20); p.x }); print(p.get());",
            &["7", "27", "20"],
            End,
        ),
        (
            "enum E { A, B } impl E { func next(self) -> E { match self { E::A => E::B, E::B => E::A } } func first() -> E { E::A } } struct M { e: E, n: number } impl M { func step(&mut self) -> number { self.e = self.e.next(); self.n += number(self.e); self.n } func run(&mut self, k: number) -> number { if k == 0 { self.n } else { self.step(); self.run(k - 1) } } } let mut m = M { e: E::first(), n: 0 }; print(m.step(), m.step(), m.run(5), m.e == E::B, m.n);",
            &["1", "1", "4", "true", "4"],
            End,
        ),
        (
            "struct S { v: Array<number, 3>, n: number } impl S { func push(&mut self, x: number) -> bool { if self.n == self.v.len { return false; } self.v[self.n] = x; self.n += 1; true } func sum(&self) -> number { let mut s = 0; for x in self.v { s += x; } s } } struct T { a: S, b: S } let mut t = T { a: S { v: [0; 3], n: 0 }, b: S { v: [9; 3], n: 2 } }; let mut i = 1; while t.a.push(i) { i *= 2; } print(t.b.push(1), t.b.push(1)); print(i, t.a.sum(), t.b.sum());",
            &["true", "false", "8", "7", "19"],
            End,
        ),
        // Defaults (S27).
        (
            "enum E { A, B } const N = 3; func f(a: number, b: number = N * 2, c: bool = false, s: str = \"x\", e: E = E::B, i: Item = @lead, u: Unit = null) -> number { if c { a } else { a + b + number(e) } } print(f(1), f(1, 2), f(1, 2, true)); func g(x: number = 1, u: Unit = null) -> bool { u == null and x == 1 } print(g(), g(2));",
            &["8", "4", "1", "true", "false"],
            End,
        ),
        // Tuples (S28).
        (
            "func divided(a: number, b: number) -> (number, number) { (div_floor(a, b), a % b) } let (q, r) = divided(17, 5); print(q, r, divided(9, 2).1); let mut t = ((1, 2), 3); t.0.1 += t.1; print(t.0.1); func swap(t: (number, str)) -> (str, number) { let (a, b) = t; (b, a) } let (s, _) = swap((1, \"x\")); print(s);",
            &["3", "2", "1", "5", "x"],
            End,
        ),
        (
            "func next(n: &mut number) -> number { *n += 1; *n } let mut n = 0; let (a, b) = (next(&mut n), next(&mut n) * 10); print(a, b); let mut v = [1, 2]; let (mut w, k) = (v, { v = [7, 8]; 5 }); w[0] = 9; print(v[0], w[0], w[1], k); let mut ts = [(1, true), (2, false), (3, true)]; let i = floor(rand(3)); ts[i].0 = 8; let mut c = 0; for t in ts { if t.1 { c += t.0; } } print(ts[1].0, c);",
            &["1", "20", "7", "9", "2", "5", "8", "4"],
            End,
        ),
        // Generics (S29).
        (
            "struct Stack<T, const N> { items: Array<T, N>, len: number }\nimpl Stack<T, N> {\n    func push(&mut self, item: T) { self.items[self.len] = item; self.len += 1; }\n    func pop(&mut self) -> T { self.len -= 1; self.items[self.len] }\n    func room(&self) -> number { N - self.len }\n}\nlet mut s: Stack<number, 4> = Stack { items: [0; 4], len: 0 };\nfor i in 1..4 { s.push(i * 10); }\nprint(s.pop(), \" \", s.pop(), \" \", s.room());\nlet mut t = Stack { items: [\"a\", \"b\"], len: 1 };\nt.push(\"c\");\nprint(\" \", t.pop(), t.pop());",
            &["30", " ", "20", " ", "3", " ", "c", "a"],
            End,
        ),
        (
            "struct One { v: number } impl One { func new() -> One { One { v: 1 } } }\nstruct Two { v: number } impl Two { func new() -> Two { Two { v: 2 } } }\nfunc make<T>() -> T { T::new() }\nlet a: One = make(); let b: Two = make();\nprint(a.v, b.v, make::<Two>().v);",
            &["1", "2", "2"],
            End,
        ),
        (
            "func depth<T>(n: number, x: T) -> number { if n == 0 { 0 } else { 1 + depth(n - 1, x) } }\nfunc size<const N>(x: number) -> number { match x { N => 100, _ => N } }\nprint(depth(3, true), depth(2, \"a\"), size::<4>(4), size::<5>(4));",
            &["3", "2", "100", "5"],
            End,
        ),
        // What only runs for longer arrays is no mistake for a short one.
        (
            "func peaks<const N>(a: &Array<number, N>) -> number { let mut n = 0; for i in 1..N - 1 { if a[i] > a[i - 1] and a[i] > a[i + 1] { n += 1; } } for i in 1..a.len - 1 { n += 10; } n }\nprint(peaks(&[1, 3, 2, 5, 4]), peaks(&[1, 2]), peaks(&[7]));",
            &["32", "0", "0"],
            End,
        ),
        (
            "func second<const N>(a: &Array<number, N>) -> number { if N > 1 { a[1] } else { -1 } }\nfunc last<const N>(a: &mut Array<number, N>) -> number { if a.len <= 2 { 0 } else if N == 3 { a[2] } else { a[3] += 1; a[3] } }\nlet mut a = [4]; let mut b = [5, 6, 7]; let mut c = [1, 2, 3, 8]; print(second(&a), second(&b), last(&mut a), last(&mut b), last(&mut c));",
            &["-1", "6", "0", "7", "9"],
            End,
        ),
        // `Vec` (S31): its functions, and in structs, arrays and references.
        (
            "let mut v: Vec<number, 8> = Vec::new(); v.push(3); v.push(4); v.push(5); print(v.len, v[1], v.pop(), v.len); v[0] = 9; v.insert(1, 7); for i, x in v { print(i, x); } print(v.index_of(4), v.index_of(5), v.contains(9), v.remove(0), v[0], v.len, v.capacity());",
            &[
                "3", "4", "5", "2", "0", "9", "1", "7", "2", "4", "2", "-1", "true", "9", "7", "2",
                "8",
            ],
            End,
        ),
        (
            "struct P { x: number, y: number } struct Q { waiting: Vec<P, 3>, grid: Array<Vec<number, 2>, 2> } func total(v: &Vec<number, 2>) -> number { let mut s = 0; for x in v { s += x; } s } func bump(x: &mut number) { *x += 1; } func fill<const N>(v: &mut Vec<number, N>, upto: number) { for i in 0..upto { if not v.is_full() { v.push(i); } } } let mut q = Q { waiting: Vec::new(), grid: [Vec::new(), Vec::new()] }; let k = rand(1); q.waiting.push(P { x: 1, y: 2 }); q.waiting.push(P { x: 3, y: 4 }); let p = q.waiting.swap_remove(0); print(p.x, p.y, q.waiting[0].y, q.waiting.len); q.grid[k].push(7); q.grid[k].push(q.grid[k][0]); bump(&mut q.grid[k][1]); print(total(&q.grid[k]), total(&q.grid[1])); let mut v: Vec<number, 5> = Vec::new(); fill(&mut v, 9); print(v.len, v.last()); v[k + 1] += 10; v.push(v.pop() + v[1]); print(v[1], v[4]); v.clear(); print(v.is_empty(), v.len); let u = v; for x in u { print(\"no\"); } unsafe { print(u[0]); }",
            &[
                "1", "2", "4", "1", "15", "0", "5", "4", "11", "15", "true", "0", "0",
            ],
            End,
        ),
        // A full one, an empty one, and an index past the last element stop.
        (
            "let mut v: Vec<number, 2> = Vec::new(); let n = rand(1); while true { v.push(n); print(v.len); }",
            &["1", "2"],
            Stop,
        ),
        (
            "let mut v: Vec<number, 2> = Vec::new(); print(1); v.push(2); print(v.pop()); print(v.pop());",
            &["1", "2"],
            Stop,
        ),
        (
            "let mut v: Vec<number, 4> = Vec::new(); v.push(6); let i = 1 + rand(1); print(v[i - 1]); print(v[i]);",
            &["6"],
            Stop,
        ),
        (
            "let mut v: Vec<number, 4> = Vec::new(); v.push(6); let i = 1 + rand(1); print(1); v[0 - i] = 2; print(2);",
            &["1"],
            Stop,
        ),
        // Closures (S32): captures, results, methods, and functions by name.
        (
            "struct P { x: number, y: number } func map<T, U, const N>(a: &Array<T, N>, f: func(T) -> U) -> Array<U, N> { let mut out: Array<U, N> = [f(a[0]); N]; for i in 1..N { out[i] = f(a[i]); } out } func each<T, const CAP>(v: &Vec<T, CAP>, f: func(T)) { for x in v { f(x); } } func times(n: number, f: func()) { for i in 0..n { f(); } } func apply(f: func(number) -> number, x: number) -> number { f(x) } func twice(f: func(number) -> number, x: number) -> number { apply(f, apply(|y| f(y), x)) } func double(x: number) -> number { x * 2 } impl P { func with(&self, f: func(&P) -> number) -> number { f(self) } } let k = rand(1) + 3; let b = map(&[1, 2, 3], |x| x * k); print(b[0] == k, b[2] == 3 * k); let mut total = 0; let mut v: Vec<number, 4> = Vec::from(&[5, 6]); each(&v, |x| { total += x; }); print(total); times(2, || { total += 1; times(2, || { total += 10; }); }); print(total, twice(double, 5), apply(sqrt, 16), twice(|x| x + total, 1)); let p = P { x: 3, y: 4 }; print(p.with(|q| q.x * q.y)); let mut n = 0; let found = apply(|x| -> number { for i in 0..10 { if i * i > x { return i; } } -1 }, 30); times(4, || { v.clear(); v.push(n); n += 1; }); print(found, v[0], v.len, n);",
            &[
                "true", "true", "11", "53", "20", "4", "107", "12", "6", "3", "1", "4",
            ],
            End,
        ),
        (
            "func rec(n: number, f: func(number)) { if n > 0 { f(n); rec(n - 1, f); f(-n); } } let mut sum = 0; let mut seen: Vec<number, 9> = Vec::new(); rec(3, |x| { sum = sum * 2 + x; seen.push(x); }); print(sum); for x in seen { print(x); }",
            &["125", "3", "2", "1", "-1", "-2", "-3"],
            End,
        ),
        (
            "func fib(n: number) -> number { let mut r = n; if n > 1 { let set = 1; give(|| { r = fib(n - set) + fib(n - 2); }); } r } func give(f: func()) { f(); } print(fib(10));",
            &["55"],
            End,
        ),
        (
            "struct P { a: Array<number, 2>, n: number } func many(k: number, f: func(number)) { for i in 0..k { f(i); } } func fill(p: &mut P, by: number) { many(2, |i| { p.a[i] += by; many(2, |j| { p.n += j + by; }); }); } let mut p = P { a: [1, 2], n: 0 }; fill(&mut p, 10); print(p.a[0], p.a[1], p.n); let mut g = [[1, 2], [3, 4]]; let r = rand(1); many(2, |i| { g[r][i] = g[1][i] * 2; }); print(g[0][0], g[0][1], g[1][0]);",
            &["11", "12", "42", "6", "8", "3"],
            End,
        ),
        (
            "func two(f: func(), g: func()) { f(); g(); f(); } let mut n = 1; two(|| { n *= 3; }, || { n += 1; }); print(n);",
            &["12"],
            End,
        ),
        (
            "func go(f: func()) { f(); } let mut a = [1, 2, 3]; let i = rand(1); unsafe { go(|| { a[i] = 7; }); } for x in a { go(|| print(x)); }",
            &["7", "2", "3"],
            End,
        ),
        (
            "func pick(b: bool, f: func() -> Item) -> Item { if b { return f(); } null } print(pick(true, || null) == null, pick(true, || @lead) == @lead);",
            &["true", "true"],
            End,
        ),
        // Math (S18), and `stop`.
        (
            "for x in [-2.5, -0.4, 0, 2.5] { print(round(x), sign(x), mod_floor(x, 2)); } print(mod_floor(-7, 3), mod_floor(7, -3), angle_diff(10, 350), log_base(8, 2), noise(0, 0)); stop(); print(1);",
            &[
                "-2", "-1", "1.5", "0", "-1", "1.6", "0", "0", "0", "3", "1", "0.5", "2", "-2",
                "20", "3", "0",
            ],
            Stop,
        ),
        // `match` (S14): the first arm that fits is taken, and its condition only
        // runs once a pattern matches.
        (
            "func f(x: number) -> number { match x { ..0 => 1, 0 | 7 => 2, 1..3 => 3, 3..=4 => 4, 9.. => 5, _ => 6 } } for x in [-1, 0, 1, 2.5, 3, 4, 4.5, 7, 8, 9, 100] { print(f(x)); }",
            &["1", "2", "3", "3", "4", "4", "6", "2", "6", "5", "5"],
            End,
        ),
        (
            "func says(x: number, b: bool) -> bool { print(x); b } let i = floor(rand(8)); print(match i { 3 if says(1, true) => 1, 4 | 5 if says(2, false) => 2, 4 if says(3, true) => 3, _ if says(4, true) => 4, _ => 5 });",
            &["2", "3", "3"],
            End,
        ),
        (
            "enum S { A, B, C } func f(s: S, n: number) -> number { match s { S::A | S::B if n > 1 => 1, S::B => 2, S::A | S::C => 3 } } for s in [S::A, S::B, S::C] { print(f(s, 1)); print(f(s, 2)); }",
            &["3", "1", "2", "1", "3", "3"],
            End,
        ),
        (
            "for x in [@copper, @lead, @sand, @coal] { print(match x { @copper | @lead => \"metal\", @sand => \"sand\", _ => \"?\" }); }",
            &["metal", "metal", "sand", "?"],
            End,
        ),
        // An array's length (S22). What it is the length of still runs.
        (
            "func f() -> Array<number, 3> { print(7); [1; 3] } let mut i = 0; let g = [[0; 4], [0; 4]]; print(f().len); print(g[{ i += 1; i }].len); print(i); print(g.len);",
            &["7", "3", "4", "1", "2"],
            End,
        ),
        // Constants (SEMANTICS.md S21), used before they are declared.
        (
            "const AREA = SIDE ** 2; const SIDE = 3; const MASK = 1 << 4 | 1; func f(a: &Array<number, SIDE>) -> number { let mut s = 0; for x in a { s += x; } s * AREA } print(f(&[2; SIDE])); print(MASK); print(match AREA { SIDE => 1, AREA => 2, _ => 3 });",
            &["54", "17", "2"],
            End,
        ),
        // A borrow is copied in after every argument is evaluated, so a later
        // argument's write to the borrowed place is seen (DOCS.md §7.3).
        (
            "func g(a: &mut number) -> number { *a = 9; 0 } func f(a: &mut number, b: number) { *a += b; } let mut x = 1; f(&mut x, g(&mut x)); print(x);",
            &["9"],
            End,
        ),
        (
            "func f(a: &number, b: number) -> number { *a + b } let mut x = 1; print(f(&x, { x = 5; 0 }));",
            &["5"],
            End,
        ),
        (
            "func f(r: &mut Array<number, 2>, b: number) { r[1] = 7; } let mut m = [[0, 0], [0, 0]]; f(&mut m[0], { m[0][0] = 5; 0 }); print(m[0][0]); print(m[0][1]);",
            &["5", "7"],
            End,
        ),
        (
            "func f(a: &mut number, b: number) { *a = 7; } let mut a = [0, 0]; let mut i = 0; f(&mut a[i], { i = 1; 0 }); print(a[0]); print(a[1]);",
            &["7", "0"],
            End,
        ),
        // A borrow of a temporary value (SEMANTICS.md S11): computed at its
        // argument, once, in order with the others.
        (
            "func f(a: &number, b: &number) -> number { *a * 10 + *b } let mut x = 1; print(f(&(x + 1), &{ x = 5; x }));",
            &["25"],
            End,
        ),
        (
            "struct V { x: number, y: number } func add(a: &V, b: &V) -> V { V { x: a.x + b.x, y: a.y + b.y } } let v = V { x: 1, y: 2 }; let w = add(&add(&v, &v), &V { x: 10, y: 20 }); print(w.x); print(w.y); print(v.x);",
            &["12", "24", "1"],
            End,
        ),
        (
            "func sum(a: &Array<number, 3>) -> number { let mut s = 0; for x in a { s += x; } s } func mk(n: number) -> Array<number, 3> { [n, n + 1, n + 2] } print(sum(&[1, 2, 3])); print(sum(&mk(4))); print(sum(&if sum(&[0; 3]) == 0 { [7; 3] } else { mk(0) }));",
            &["6", "15", "21"],
            End,
        ),
        (
            "func f(a: &mut number, b: &number) { *a += *b; } let mut x = 3; f(&mut x, &(x * 2)); print(x);",
            &["9"],
            End,
        ),
        (
            "func fact(n: &number) -> number { if *n <= 1 { 1 } else { *n * fact(&(*n - 1)) } } print(fact(&5));",
            &["120"],
            End,
        ),
        (
            "func none(u: &Unit) -> bool { *u == null } print(none(&null));",
            &["true"],
            End,
        ),
        (
            "func f(b: bool) -> bool { !b } let a = false; if !a { print(1); } if !f(a) { print(2); } if !a == f(a) and !(1 > 2) { print(3); }",
            &["1", "3"],
            End,
        ),
        ("while true { }", &[], Timeout),
    ];
    for (source, printed, ending) in cases {
        let result = run(source);
        assert_eq!(result.printed, *printed, "{source}");
        assert_eq!(result.ending, *ending, "{source}");
    }
}
