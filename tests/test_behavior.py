"""Optimization keeps behavior (DOCS §8.2): each program prints the same
before and after ``optimize``, run on the reference IR interpreter."""

import re
from pathlib import Path

import pytest
from test_ir import VALID

from mist.ir import lower_source
from mist.ir.interp import run
from mist.opt import optimize

ROOT = Path(__file__).resolve().parent.parent


def grammar_example():
    text = (ROOT / "GRAMMAR.md").read_text()
    match = re.search(
        r"## 8\. A complete example\n\n```mist\n(.*?)```", text, re.DOTALL
    )
    assert match is not None
    return match.group(1)


PROGRAMS = [
    # Arithmetic, folding and null.
    "print(1 + 2 * 3); print(7 / 2); print(idiv(-7, 2)); print(-7 % 3);",
    "print(1 / 0); print(1 / 0 + 0); let z = 0; print(5 / z);",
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
]


def outcome(source, optimized):
    program = lower_source(source)
    if optimized:
        optimize(program, check=True)
    return run(program)


@pytest.mark.parametrize("source", PROGRAMS + VALID)
def test_optimization_keeps_behavior(source):
    before = outcome(source, optimized=False)
    after = outcome(source, optimized=True)
    assert after == before


# The interpreter itself computes what MLOG would.


@pytest.mark.parametrize(
    ("source", "printed", "ending"),
    [
        (
            "print(1 + 2 * 3); print(7 / 2); print(idiv(-7, 2)); print(-7 % 3);",
            ["7", "3.5", "-4", "-1"],
            "end",
        ),
        ("print(1 / 0); print(1 / 0 + 0);", ["null", "0"], "end"),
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
        ("while true do { }", [], "timeout"),
    ],
)
def test_interpreter(source, printed, ending):
    result = outcome(source, optimized=False)
    assert result.printed == printed
    assert result.ending == ending
