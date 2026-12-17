"""Optimization keeps behavior (DOCS §8.2): each program prints the same
before and after ``optimize``, run on the reference IR interpreter."""

import re
from pathlib import Path

import pytest
from test_ir import VALID

from mist.ir import lower_source
from mist.ir.interp import Outcome, run
from mist.opt import optimize

ROOT = Path(__file__).resolve().parent.parent


def grammar_example() -> str:
    text = (ROOT / "docs" / "GRAMMAR.md").read_text()
    match = re.search(
        r"## 8\. A complete example\n\n```mist\n(.*?)```", text, re.DOTALL
    )
    assert match is not None
    return match.group(1)


PROGRAMS = [
    # null units and buildings (SEMANTICS.md S19).
    "let mut a: Unit; print(a == null); a = @unit; print(a == null);",
    "let mut b: Building; let mut n = 0; while n < 3 do { if b == null then { b = @this; } n += 1; } print(b != null);",
    # Arithmetic, folding and null.
    "print(1 + 2 * 3); print(7 / 2); print(div_floor(-7, 2)); print(-7 % 3);",
    "print(1 / 0); print(1 / 0 + 0); let z = 0; print(5 / z);",
    "let mut x = -7; while x < 8 do { print(floor(x / 2)); print(floor(x / -0.5)); x += 3; } print(floor(x / 0));",
    "func f(x: number) -> number { x + 0 } print(f(1 / 0)); print(f(2));",
    "func f(x: number) -> number { (x - x) + x * 0 } print(f(1 / 0)); print(f(3));",
    "print(~6); print(5 & 3); print(1 << 4); print(-5 >> 1); print(2 ** 10);",
    "print(0.1 + 0.2 == 0.3); print(1 < 2 and 2 < 3); print(not (1 > 2) or false);",
    # Control flow.
    (
        "let mut s = 0; for i in 0..10 do { if i % 3 == 0 then { continue; } "
        "if i == 8 then { break; } s += i; } print(s);"
    ),
    "let mut i = 0; while i < 5 do { i += 1; print(i); }",
    (
        "let mut t = 0; repeat { t += 1; if t == 2 then { continue; } print(t); } "
        "until t > 3;"
    ),
    "for i in 0..2.5 do { print(i); }",
    "for i in 3..1 do { print(i); } print(9);",
    (
        "enum E { A, B, C } func name(e: E) -> number "
        "{ match e { E::A => 1, E::B => 2, E::C => 3 } } "
        "print(name(E::A)); print(name(E::C));"
    ),
    'let s = "b"; print(match s { "a" => 1, "b" => 2, _ => 3 });',
    (
        "func clamp01(x: number) -> number "
        "{ if x < 0 then { 0 } else if x > 1 then { 1 } else { x } } "
        "for i in 0..5 do { print(clamp01(i / 2 - 1)); }"
    ),
    # Functions, structs, references.
    (
        "func fib(n: number) -> number { if n < 2 then { n } else { fib(n - 1) + fib(n - 2) } } "
        "print(fib(10));"
    ),
    (
        "struct P { x: number, y: number } func swap(p: P) -> P { P { x: p.y, y: p.x } } "
        "let q = swap(P { x: 1, y: 2 }); print(q.x); print(q.y);"
    ),
    (
        "struct P { x: number, y: number } func bump(p: &mut P) { p.x += 1; p.y *= 2; } "
        "let mut p = P { x: 1, y: 3 }; bump(&mut p); bump(&mut p); print(p.x); print(p.y);"
    ),
    # Arrays.
    (
        "let mut a = [1, 2, 3]; a[1] += 10; let i = 2; a[i] = a[0] + a[1]; "
        "for x in a do { print(x); }"
    ),
    (
        "func sum(a: &Array<number, 4>) -> number { let mut s = 0; "
        "for x in *a do { s += x; } s } let v = [1, 2, 3, 4]; print(sum(&v));"
    ),
    (
        "func fill(a: &mut Array<number, 3>, v: number) { for i in 0..3 do { a[i] = v + i; } } "
        "let mut a = [0; 3]; fill(&mut a, 5); for x in a do { print(x); }"
    ),
    (
        "func bump(r: &mut number) { *r += 1; } let mut a = [1, 2]; let i = 1; "
        "bump(&mut a[i]); bump(&mut a[0]); print(a[0]); print(a[1]);"
    ),
    (
        "let mut g = [[1, 2], [3, 4]]; g[1] = [5, 6]; g[0][1] = 9; "
        "for row in 0..2 do { for col in 0..2 do { print(g[row][col]); } }"
    ),
    (
        "struct P { x: number, y: number } "
        "let ps = [P { x: 1, y: 2 }, P { x: 3, y: 4 }]; print(ps[1].y + ps[0].x);"
    ),
    "let a = [1, 2, 3]; let b = a; print(b[2]);",
    # A bounds check stops the program.
    "let a = [1, 2]; let mut i = 0; while true do { print(a[i]); i += 1; }",
    # Built-ins that change at run time are read once.
    "let u = @unit; print(u); print(@copper == @copper);",
    grammar_example(),
    # Range analysis: a value that overflows to null has no range, so
    # `x + 0` is kept (it prints 0, not null).
    "let mut x = 1; while x > 0 do { x = x * 2; } print(x + 0); print(x);",
    "let mut i = 0; while i < 10 do { i += 1; } print(i + 0);",
    "let mut i = 10; while i >= 0 do { print(i + 0); i -= 3; }",
    (
        "let a = [5, 6, 7]; let mut i = 0; while i < 3 do { print(a[i]); i += 1; } "
        "let mut j = 3; while j > 0 do { j -= 1; print(a[j]); }"
    ),
    "let a = [1, 2]; let mut i = 0; while i <= 2 do { print(a[i]); i += 1; }",
    "for i in 0..4 do { print(i / 2 + 0); print(div_floor(i, 2) + 0); print(i % 3 + 0); }",
    "for i in 0..3 do { print((i - 5) * 1); print(-i * 1); print((i & 1) + 0); }",
    # Common subexpressions and dynamic-key reuse.
    (
        "func f(a: &mut Array<number, 3>, i: number, x: number) -> number "
        "{ a[i] += x * x; a[i] + x * x } let mut a = [1, 2, 3]; "
        "print(f(&mut a, 1, 2)); print(a[1]); print(f(&mut a, 7, 1)); print(9);"
    ),
    (
        "func f(c: bool, x: number) -> number { if c then { print(x + 1); } x + 1 } "
        "print(f(true, 1)); print(f(false, 2));"
    ),
    # Load and store elimination around calls.
    (
        "func peek(a: &Array<number, 2>) -> number { a[0] } "
        "let mut a = [1, 2]; a[0] = 5; let p = peek(&a); print(a[0] + p);"
    ),
    (
        "func poke(a: &mut Array<number, 2>) { a[0] = 9; } "
        "let mut a = [1, 2]; a[0] = 5; poke(&mut a); print(a[0]);"
    ),
    (
        "func poke(a: &mut Array<number, 2>, v: number) { a[1] = v; } "
        "func twice(a: &mut Array<number, 2>) { poke(a, 3); poke(a, 4); } "
        "let mut a = [1, 2]; a[1] = 5; twice(&mut a); print(a[1]);"
    ),
    (
        "let mut a = [1, 2, 3]; let i = 1; let j = 2; a[i] = 10; a[j] = 20; "
        "print(a[i]); a[1] = 30; print(a[i]); print(a[j]);"
    ),
    (
        "func f(a: &mut Array<number, 3>, i: number, j: number) -> number "
        "{ a[i] = 1; a[j] = 2; a[i] } let mut a = [0; 3]; "
        "print(f(&mut a, 0, 1)); print(f(&mut a, 2, 2));"
    ),
    (
        "let mut a = [0; 3]; let mut i = 0; while i < 3 do { a[i] = i * 10; i += 1; } "
        "for x in a do { print(x); }"
    ),
    "let mut a = [0; 2]; a[0] = 1 / 0; print(a[0]); a[0] = 2; a[0] = 3; print(a[0]);",
    "let mut a = [0; 2]; let i = 5; a[i] = 1; print(1);",
    # A call whose result is unused stays if it might stop or never return.
    (
        "func g(a: &Array<number, 2>, i: number) -> number { a[i] } "
        "let a = [1, 2]; let y = g(&a, 5); print(1);"
    ),
    (
        "func spin(n: number) -> number { let mut i = 0; while i < 1 do { i += n; } i } "
        "let y = spin(0); print(1);"
    ),
    (
        "func down(n: number) -> number { if n > 0 then { down(n - 1) } else { 0 } } "
        "let y = down(1); print(1);"
    ),
    "func sq(x: number) -> number { x * x } let y = sq(3); print(1); print(sq(4));",
    # Loop-invariant motion.
    (
        "func f(a: &Array<number, 4>, n: number, k: number) -> number { let mut s = 0; "
        "for i in 0..n do { s += a[k] + n * n; } s } let a = [1, 2, 3, 4]; "
        "print(f(&a, 3, 2)); print(f(&a, 0, 9)); print(f(&a, 2, 9));"
    ),
    (
        "let mut a = [1, 2, 3]; let mut s = 0; "
        "for i in 0..3 do { s += a[1]; a[i] = 7; } print(s);"
    ),
    (
        "let mut s = 0; for i in 0..3 do { for j in 0..2 do { s += i * 10 + 2 * 3; } } "
        "print(s);"
    ),
    "let mut t = 0; let mut i = 0; while i < 4 do { let d = 6 / 2; t += d; i += 1; } print(t);",
    # Strength reduction.
    "for i in 0..10 do { print(i * 3); }",
    "for i in 2..7 do { print(i * -2); }",
    "let mut i = 0; while i <= 9 do { print(i * 4); i += 3; }",
    "for i in 0..4 do { print(i * 3); print(i); }",
    # Storage: arrays across calls, results, encodings, shared categories.
    (
        "func inc(a: &mut Array<number, 2>, i: number) { a[i] += 1; } "
        "let mut x = [1, 2]; let mut y = [5, 6]; inc(&mut x, 0); inc(&mut y, 1); "
        "inc(&mut x, 0); print(x[0]); print(y[1]); print(x[1] + y[0]);"
    ),
    (
        "func sum(a: &Array<number, 2>) -> number { a[0] + a[1] } "
        "let x = [1, 2]; let y = [5, 6]; print(sum(&x) + sum(&y));"
    ),
    (
        "func pick(c: bool, a: Array<number, 2>, b: Array<number, 2>) -> Array<number, 2> "
        "{ if c then { a } else { b } } let r = pick(false, [1, 2], [3, 4]); "
        "let s = pick(true, [5, 6], [7, 8]); print(r[0] + s[1]); print(r[1]);"
    ),
    (
        "enum E { A, B, C } func f(i: number) -> number { i } "
        "let mut es = [E::A; 3]; let mut bs = [false; 3]; let k = f(2); "
        "es[k] = E::C; bs[k] = true; print(es[k] == E::C); print(es[k]); "
        "print(bs[f(1)]); print(bs[k]);"
    ),
    (
        "let mut a = [0; 5]; for i in 0..5 do { a[i] = i * i; } "
        "let mut s = 0; for x in a do { s += x; } print(s);"
    ),
    (
        "func f(i: number) -> number { i } let mut a = [1; 4]; let mut b = [2; 4]; "
        "let mut c = [3; 4]; let i = f(3); a[i] = 10; b[i] = 20; c[i] = 30; "
        "print(a[i] + b[f(2)] + c[i]); print(a[f(0)] + c[f(1)]);"
    ),
    (
        "func f(i: number) -> number { i } let mut g = [[0, 0, 0], [0, 0, 0]]; "
        "for r in 0..2 do { for c in 0..3 do { g[r][c] = r * 10 + c; } } "
        "print(g[f(1)][f(2)]); print(g[f(0)][1]);"
    ),
    (
        "func f(i: number) -> number { i } let mut a = [0; 3]; a[f(1)] = 1 / 0; "
        "print(a[1]); print(a[f(0)]);"
    ),
    "func f(a: Array<number, 2>) -> number { let mut b = a; b[0] = 1; b[0] + b[1] } print(1);",
    (
        "func f(a: Array<number, 2>) -> number { let mut b = a; b[0] = 1; b[0] + b[1] } "
        "print(f([3, 4])); print(f([5, 6]));"
    ),
    # Calls: recursion, tail calls, inlining.
    (
        "func gcd(a: number, b: number) -> number { if b == 0 then { a } else "
        "{ gcd(b, a % b) } } print(gcd(48, 18)); print(gcd(17, 5));"
    ),
    (
        "func count(n: number, acc: &mut number) { if n > 0 then { *acc += n; "
        "count(n - 1, acc); } } let mut t = 0; count(4, &mut t); print(t);"
    ),
    (
        "func sum(a: &Array<number, 4>, i: number, s: number) -> number "
        "{ if i >= 4 then { s } else { sum(a, i + 1, s + a[i]) } } "
        "let a = [1, 2, 3, 4]; print(sum(&a, 0, 0));"
    ),
    (
        "func even(n: number) -> bool { if n == 0 then { true } else { odd(n - 1) } } "
        "func odd(n: number) -> bool { if n == 0 then { false } else { even(n - 1) } } "
        "print(even(6)); print(odd(3)); print(even(3));"
    ),
    (
        "func depth(n: number) -> number { if n <= 0 then { 0 } else "
        "{ 1 + depth(n - 1) } } print(depth(3)); print(depth(300));"
    ),
    (
        "inline func sq(x: number) -> number { x * x } "
        "func twice(x: number) -> number { sq(x) + sq(x + 1) } "
        "print(twice(2)); print(twice(3)); print(twice(4));"
    ),
    (
        "func get(i: number) -> number { let a = [10, 20, 30]; a[i] } "
        "func rec(n: number) -> number { if n <= 0 then { 0 } else "
        "{ get(n % 3) + rec(n - 1) } } print(rec(5));"
    ),
    (
        "func a(n: number) -> number { if n > 0 then { 1 + b(n - 1) } else { 0 } } "
        "func b(n: number) -> number { 2 + a(n) } print(a(4));"
    ),
    # Parameters passed on unchanged through recursion need no save
    # (CALLS.md C9); swapped ones, or ones passed changed, still do.
    (
        "func walk(n: number, m: number, limit: number) -> number { if n >= limit "
        "then { 0 } else { (walk(n + 1, m, limit) * 3 + n) % m } } "
        "print(walk(0, 1000, 8));"
    ),
    (
        "func f(k: number, m: number) -> number { if k <= 0 then { 1 } else "
        "{ (g(m, k) * 2 + k) % m } } "
        "func g(m: number, k: number) -> number { (f(k - 1, m) + m) % 97 } "
        "print(f(6, 1000));"
    ),
    (
        "func h(a: number, b: number, n: number) -> number { if n <= 0 then "
        "{ a * 10 + b } else { h(b, a, n - 1) * 100 + a * 10 + b } } print(h(1, 2, 3));"
    ),
    (
        "func f(n: number, acc: &mut number, m: &number) { if n > 0 then "
        "{ *acc = (*acc * 3 + n) % *m; f(n - 1, acc, m); *acc += *m % 7; } } "
        "let mut t = 1; let m = 1000; f(5, &mut t, &m); print(t);"
    ),
    # A recursive function with a local array, saved around its call.
    (
        "func walk(n: number) -> number { let mut a = [n, n * 2, n * 3]; "
        "if n <= 0 then { 0 } else { let r = walk(n - 1); a[n % 3] += r; "
        "a[0] + a[1] + a[2] } } print(walk(4));"
    ),
    # Code generation: run-time sub-array copies, and a branch with copies
    # on both edges (CODEGEN.md §3.3, §4).
    (
        "let i = @tick; let mut m = [[1, 2], [3, 4], [5, 6]]; m[i + 1] = [7, 8]; "
        "print(m[2][0] + m[i][1]); m[i - 1] = [9, i]; print(m[0][1] + m[0][0]);"
    ),
    (
        "let i = @tick; let mut c = [[[0, 0], [0, 0]], [[0, 0], [0, 0]]]; c[i][i - 1] = [3, 4]; "
        "c[i - 1] = [[i, 2], [5, 6]]; print(c[1][0][1] + c[0][1][0] + c[0][0][0]);"
    ),
    (
        "let t = @tick; let mut s = 0; for k in 0..4 do { "
        "let y = if t > k then { 5 } else { 7 }; s += y; } print(s);"
    ),
    # A sub-array index out of range stops the program.
    "func f(i: number) { let mut g = [[1, 2], [3, 4]]; g[i] = [5, 6]; print(1); } f(7);",
    "func f(i: number) { let mut g = [[1, 2], [3, 4]]; g[i] = [5, 6]; } f(9); print(2);",
    (
        "func f() -> number { let mut i = 0; while i < 10 do { print(i * 3); i += 1; } i } "
        "print(f());"
    ),
    (
        "func f(c: bool) -> number { let mut i = 0; while i < 10 do "
        "{ print(i * 3); i += 1; if c then { return i; } } 0 } print(f(true)); print(f(false));"
    ),
]


def outcome(source: str, optimized: bool) -> Outcome:
    program = lower_source(source)
    if optimized:
        optimize(program, check=True)
    return run(program)


@pytest.mark.parametrize("source", PROGRAMS + VALID)
def test_optimization_keeps_behavior(source: str) -> None:
    before = outcome(source, optimized=False)
    after = outcome(source, optimized=True)
    assert after == before


# The interpreter itself computes what MLOG would.


@pytest.mark.parametrize(
    ("source", "printed", "ending"),
    [
        (
            "print(1 + 2 * 3); print(7 / 2); print(div_floor(-7, 2)); print(-7 % 3);",
            ["7", "3.5", "-4", "-1"],
            "end",
        ),
        ("print(1 / 0); print(1 / 0 + 0);", ["null", "0"], "end"),
        # floor of a null quotient is 0; idiv of the same operands is null.
        (
            "print(floor(1 / 0)); print(div_floor(1, 0)); print(floor(-7 / 2));",
            ["0", "null", "-4"],
            "end",
        ),
        (
            "print(~6); print(5 & 3); print(1 << 4); print(-5 >> 1);",
            ["-7", "1", "16", "-3"],
            "end",
        ),
        ("for i in 0..2.5 do { print(i); }", ["0", "1", "2"], "end"),
        (
            "let a = [1, 2]; let mut i = 0; while true do { print(a[i]); i += 1; }",
            ["1", "2"],
            "stop",
        ),
        (
            (
                "func fib(n: number) -> number "
                "{ if n < 2 then { n } else { fib(n - 1) + fib(n - 2) } } print(fib(10));"
            ),
            ["55"],
            "end",
        ),
        (
            (
                "func bump(r: &mut number) { *r += 1; } let mut a = [1, 2]; let i = 1; "
                "bump(&mut a[i]); print(a[1]);"
            ),
            ["3"],
            "end",
        ),
        # A borrow is copied in after every argument is evaluated, so a later
        # argument's write to the borrowed place is seen (DOCS.md §7.3).
        (
            (
                "func g(a: &mut number) -> number { *a = 9; 0 } "
                "func f(a: &mut number, b: number) { *a += b; } "
                "let mut x = 1; f(&mut x, g(&mut x)); print(x);"
            ),
            ["9"],
            "end",
        ),
        (
            (
                "func f(a: &number, b: number) -> number { *a + b } "
                "let mut x = 1; print(f(&x, { x = 5; 0 }));"
            ),
            ["5"],
            "end",
        ),
        (
            (
                "func f(r: &mut Array<number, 2>, b: number) { r[1] = 7; } "
                "let mut m = [[0, 0], [0, 0]]; f(&mut m[0], { m[0][0] = 5; 0 }); "
                "print(m[0][0]); print(m[0][1]);"
            ),
            ["5", "7"],
            "end",
        ),
        (
            (
                "func f(a: &mut number, b: number) { *a = 7; } let mut a = [0, 0]; "
                "let mut i = 0; f(&mut a[i], { i = 1; 0 }); print(a[0]); print(a[1]);"
            ),
            ["7", "0"],
            "end",
        ),
        ("while true do { }", [], "timeout"),
    ],
)
def test_interpreter(source: str, printed: list[str], ending: str) -> None:
    result = outcome(source, optimized=False)
    assert result.printed == printed
    assert result.ending == ending
