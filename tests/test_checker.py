import re
from pathlib import Path

import pytest

from mist.semantics import check_source
from mist.semantics.types import (
    BOOL,
    ITEM,
    NUMBER,
    STR,
    ArrayType,
    EnumType,
    StructType,
)
from mist.syntax import ast

ROOT = Path(__file__).resolve().parent.parent


def errors(source: str) -> list[str]:
    return [d.message for d in check_source(source).errors]


def assert_ok(source: str) -> None:
    assert errors(source) == []


def assert_error(source: str, fragment: str) -> None:
    messages = errors(source)
    assert any(fragment in m for m in messages), messages


# Programs that must check cleanly.


def test_grammar_example_checks() -> None:
    text = (ROOT / "docs" / "GRAMMAR.md").read_text()
    example = re.search(
        r"## 8\. A complete example\n\n```mist\n(.*?)```", text, re.DOTALL
    )
    assert example is not None
    assert_ok(example.group(1))


@pytest.mark.parametrize(
    "source",
    [
        # Functions, returns and diverging branches.
        "func add(a: number, b: number) -> number { a + b }",
        "func f(x: number) -> number { if x < 0 then { return 0; } x * 2 }",
        "func f(c: bool) -> number { if c then { return 1; } else { 2 } }",
        "func f() -> number { return 1; }",
        "func f() { return; }",
        "func f() { }",
        "func f() -> number { while true do { } return 0; }",
        # Mutual recursion and use before declaration.
        "func a(n: number) -> number { b(n) } func b(n: number) -> number { a(n) }",
        # Shadowing and scopes.
        "let x = 1; let x = x + 1; print(x);",
        "let x = 1; { let x = true; print(x); } print(x + 1);",
        # Types and operators.
        "let a = 1 + 2 * 3 ** 2 % 4; let b = a & 1 == 0; let c = not b or b and true;",
        'let s = "hi"; let same = s == "hi";',
        "let i = @copper; let same = i == @lead; let w = @water; let t = @sharded;",
        "let n = @time + @tick; let u = @unit; let me = @this;",
        "let n = div_floor(7, 2) + 1;",
        # Structs, enums, arrays.
        "struct P { x: number, y: number } let p = P { y: 2, x: 1 }; print(p.x + p.y);",
        "enum S { A, B } let s = S::A; let b = s == S::B;",
        "let mut v = [0; 4]; v[0] = 1; v[3] += v[0];",
        "let a = [@copper, @lead]; for i in a do { print(i); }",
        "let a: Array<number, 2> = [1, 2];",
        "struct P { x: number } let ps = [P { x: 1 }, P { x: 2 }]; print(ps[1].x);",
        "let g: Array<Array<number, 2>, 3> = [[0; 2], [0; 2], [0; 2]]; print(g[2][1]);",
        # Loops.
        "for i in 0..10 do { if i == 5 then { break; } continue; }",
        "let mut n = 0; repeat { n += 1; } until n >= 3;",
        "let mut n = 0; while n < 3 do { n = n + 1; }",
        # Mutability through references.
        "func inc(v: &mut number) { *v = *v + 1; } let mut x = 1; inc(&mut x);",
        "func read(v: &number) -> number { *v } let x = 1; print(read(&x));",
        "func set(r: &mut number) { *r = 42; } let mut y = 0; set(&mut y);",
        # Auto-deref through reference parameters (S7).
        "struct P { x: number } func f(p: &mut P) { p.x = p.x + 1; }",
        "func f(a: &mut Array<number, 3>) { a[0] = a[1]; for x in a do { print(x); } }",
        # Re-borrowing reference parameters (S11).
        "func g(r: &number) -> number { *r } func f(r: &mut number) -> number { g(r) }",
        "func g(r: &mut number) { } func f(r: &mut number) { g(r); g(&mut *r); }",
        # Borrows that don't overlap (S11 §7.2).
        (
            "struct P { x: number, y: number } func f(a: &mut number, b: &mut number) { } "
            "let mut p = P { x: 1, y: 2 }; f(&mut p.x, &mut p.y);"
        ),
        "func f(a: &mut number, b: &mut number) { } let mut v = [0; 2]; f(&mut v[0], &mut v[1]);",
        "func f(a: &number, b: &number) { } let x = 1; f(&x, &x);",
        "func f(a: &mut number, b: number) { } let mut x = 1; f(&mut x, x);",
        # match.
        "enum S { A, B } let s = S::A; let n = match s { S::A => 1, S::B => 2 };",
        "let b = true; match b { true => print(1), false => print(2) }",
        "let n = 3; match n { 0 => print(0), -1 => print(1), _ => print(2) }",
        'let s = "a"; match s { "a" => print(1), _ => print(2) }',
        "let i = @copper; match i { @copper => print(1), _ => print(2) }",
        # Declaration without a value (definite assignment: tests/test_flow.py).
        "let x: bool; x = true;",
        # Block-like statements without ';' of type ().
        "if true then { print(1); } while false do { } let y = 1;",
        # A function and a variable may share a name (S1).
        "func f() -> number { 1 } let f = f();",
    ],
)
def test_valid_programs(source: str) -> None:
    assert_ok(source)


# Programs that must be rejected, with a fragment of the expected message.


@pytest.mark.parametrize(
    ("source", "fragment"),
    [
        # Names and namespaces (§1).
        ("print(x);", "unknown name 'x'"),
        ("{ let x = 1; } print(x);", "unknown name 'x'"),
        ("g();", "unknown function 'g'"),
        ("func f() { } let x = f;", "'f' is a function"),
        ("let f = 1; f();", "'f' is a variable, not a function"),
        ("func f() -> number { top } let top = 1;", "unknown name 'top'"),
        ("let top = 1; func f() -> number { top }", "unknown name 'top'"),
        ("func f() { } func f() { }", "function 'f' is already declared"),
        ("func print() { }", "'print' is a built-in function"),
        ("struct S { } enum S { A }", "type 'S' is already declared"),
        ("struct number { }", "'number' is a built-in type"),
        ("func f(a: number, a: number) { }", "parameter 'a' is declared twice"),
        ("struct S { a: number, a: bool }", "field 'a' is declared twice"),
        ("enum E { A, A }", "variant 'A' is declared twice"),
        # Types (§2).
        ("let x: Foo = 1;", "unknown type 'Foo'"),
        ("let x: number<2> = 1;", "does not take type arguments"),
        ("let x: Array<number> = [1];", "Array<T, N>"),
        ("struct S { s: S }", "struct 'S' contains itself"),
        ("struct A { b: B } struct B { a: Array<A, 2> }", "contains itself"),
        ("let x: number = true;", "expected a number, found a bool"),
        ("let c = @nope;", "unknown constant '@nope'"),
        # Operators (§3.1).
        ("let x = 1 + true;", "'+' needs numbers, found a bool"),
        ("let x = not 1;", "'not' needs a bool, found a number"),
        ("let x = -true;", "'-' needs a number"),
        ("let x = 1 and true;", "'and' needs bools"),
        ("let x = 1 == true;", "cannot compare a number with a bool"),
        ('let x = "a" < "b";', "'<' needs numbers"),
        (
            "struct P { x: number } let a = P { x: 1 }; let b = a == a;",
            "cannot be compared",
        ),
        ("let a = [1] == [1];", "cannot be compared"),
        ("if 1 then { }", "a condition must be a bool"),
        ("while 0 do { }", "a condition must be a bool"),
        ("repeat { } until 1;", "a condition must be a bool"),
        # Blocks and branches (§3.3).
        ("let x = if true then { 1 } else { false };", "different types"),
        ("if true then { 1 }", "an 'if' without 'else' must have type ()"),
        ("if true then { 1 } else { 2 } let y = 1;", "add ';' to discard"),
        ("func f() -> number { return 1; print(2); }", "unreachable code"),
        ("func f() -> number { return 1; 2 }", "unreachable code"),
        ("while true do { 1 }", "a loop body must have type ()"),
        # Context rules (S6).
        ("break;", "'break' outside of a loop"),
        ("continue;", "'continue' outside of a loop"),
        ("for i in 0..1 do { } break;", "'break' outside of a loop"),
        ("while true do { func_call(); } ", "unknown function"),
        ("return;", "'return' outside of a function"),
        ("let r = 0..3;", "'..' is only allowed in a 'for' header"),
        ("let x = 1; x(2);", "'x' is a variable"),
        ("struct P { f: number } let p = P { f: 1 }; p.f();", "only named functions"),
        (
            "let x = 1; let r = &x;",
            "'&' and '&mut' can only be used on a call argument",
        ),
        # Functions (§4).
        ("func f() -> number { }", "must return a number on every path"),
        ("func f(c: bool) -> number { if c then { return 1; } }", "on every path"),
        ("func f() -> number { true }", "returns a number, but its body has type bool"),
        ("func f() -> number { return true; }", "expected a number, found a bool"),
        ("func f() -> number { return; }", "'return;' needs a value"),
        ("func f() { 1 }", "returns '()'"),
        ("func f(a: number) { } f();", "takes 1 argument(s), but 0 were given"),
        ("func f(a: number) { } f(true);", "expected a number, found a bool"),
        ("print();", "takes 1 argument(s)"),
        ("print(());", "cannot print '()'"),
        ("struct P { } print(P { });", "cannot print a P"),
        ("print([1]);", "cannot print an Array<number, 1>"),
        # Recursion and inline (§4.1).
        (
            "inline func f(n: number) -> number { f(n) }",
            "recursive function 'f' cannot be 'inline'",
        ),
        (
            "inline func a() { b(); } func b() { a(); }",
            "recursive function 'a' cannot be 'inline' (recursive functions: 'a', 'b')",
        ),
        # Structs, fields, indexing (§3.6).
        ("struct P { x: number } let p = P { };", "missing field(s) 'x'"),
        ("struct P { x: number } let p = P { x: 1, y: 2 };", "has no field 'y'"),
        ("struct P { x: number } let p = P { x: 1, x: 2 };", "given twice"),
        ("let p = Q { };", "unknown struct 'Q'"),
        ("enum E { A } let e = E { };", "'E' is an enum, not a struct"),
        ("struct P { x: number } let p = P { x: 1 }; print(p.y);", "has no field 'y'"),
        ("let x = 1; print(x.y);", "a number has no fields"),
        ("let x = 1; print(x[0]);", "cannot index a number"),
        ("let v = [1, 2]; print(v[2]);", "index 2 is out of range"),
        ("let v = [1, 2]; print(v[-1]);", "index -1 is out of range"),
        ("let v = [1, 2]; print(v[0.5]);", "index 0.5 is out of range"),
        ("let v = [1, 2]; print(v[true]);", "an index must be a number"),
        ("enum E { A } let e = E::B;", "enum 'E' has no variant 'B'"),
        ("let e = F::A;", "unknown enum 'F'"),
        # Arrays (S8).
        ("let a = [1, true];", "array elements have different types"),
        ("struct P { } let a = [P { }; 2];", "'[e; N]' copies its value"),
        ("let g = [[0; 2]; 3];", "'[e; N]' copies its value, but an Array<number, 2>"),
        ("let a: Array<number, 3> = [0; 2];", "expected an Array<number, 3>"),
        (
            "struct P { } let ps = [P { }]; for p in ps do { }",
            "'for' copies each element",
        ),
        ("let x = 1; for i in x do { }", "'for' iterates over a range"),
        # Mutability (S9).
        ("let x = 1; x = 2;", "cannot assign to immutable variable 'x'"),
        ("let x = 1; x += 2;", "cannot assign to immutable variable 'x'"),
        ("func f(a: number) { a = 1; }", "cannot assign to immutable parameter 'a'"),
        ("for i in 0..2 do { i = 1; }", "cannot assign to immutable loop variable 'i'"),
        ("let v = [0; 2]; v[0] = 1;", "cannot assign to immutable variable 'v'"),
        (
            "struct P { x: number } let p = P { x: 1 }; p.x = 2;",
            "immutable variable 'p'",
        ),
        ("func f(r: &number) { *r = 1; }", "cannot write through a shared reference"),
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
        # A binding declared without a value allows only a direct `x = …` (S9).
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
        ("let x: number; x += 1;", "cannot assign to immutable variable 'x'"),
        ("let x = 1; print(&x);", "'print' takes a value, not a borrow"),
        ("let mut b = true; b += 1;", "expected a number, found a bool"),
        ("let mut x = 1; x = true;", "expected a number, found a bool"),
        # References (S11).
        ("let x: &number = 1;", "reference types are only allowed as parameter types"),
        (
            "func f() -> &number { }",
            "reference types are only allowed as parameter types",
        ),
        (
            "struct S { r: &number }",
            "reference types are only allowed as parameter types",
        ),
        ("func f(r: &&number) { }", "references to references"),
        ("func f(r: &number) -> number { r }", "a reference can only be dereferenced"),
        ("func f(r: &number) { let s = r; }", "a reference can only be dereferenced"),
        (
            "func f(r: &number) -> bool { r == r }",
            "a reference can only be dereferenced",
        ),
        ("func f(r: &number) { } f(1);", "expected a &number; pass a borrow"),
        ("func f(r: &mut number) { } let x = 1; f(&x);", "borrow with '&mut'"),
        (
            "func f(r: &number) { } let x = true; f(&x);",
            "expected &number, found &bool",
        ),
        ("func f(r: &number) { } f(&1);", "can only borrow a place"),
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
        # Call-local borrow checking (§7.2).
        (
            "func f(a: &mut number, b: &number) { } let mut x = 1; f(&mut x, &x);",
            "borrowed twice",
        ),
        (
            "func f(a: &mut number, b: &mut number) { } let mut x = 1; f(&mut x, &mut x);",
            "mutably borrowed twice",
        ),
        (
            (
                "struct P { x: number } func f(a: &mut number, b: &mut P) { } "
                "let mut p = P { x: 1 }; f(&mut p.x, &mut p);"
            ),
            "borrowed twice",
        ),
        (
            "func f(a: &mut number, b: &Array<number, 2>) { } let mut v = [0; 2]; f(&mut v[0], &v);",
            "borrowed twice",
        ),
        (
            (
                "func f(a: &mut number, b: &mut number) { } "
                "func g(v: &mut Array<number, 2>, i: number) { f(&mut v[i], &mut v[0]); }"
            ),
            "borrowed twice",
        ),
        (
            "func f(a: &mut number, b: &number) { } func g(r: &mut number) { f(r, r); }",
            "borrowed twice",
        ),
        # match (S14).
        ("enum E { A, B } let n = match E::A { E::A => 1 };", "missing E::B"),
        ("let n = match true { true => 1 };", "missing false"),
        ("let n = match 1 { 0 => 1 };", "missing _"),
        ("let n = match 1 { _ => 1, 0 => 2 };", "unreachable arm: an earlier '_'"),
        ("let n = match 1 { 0 => 1, 0 => 2, _ => 3 };", "already matched"),
        (
            "enum E { A } let n = match E::A { E::A => 1, E::A => 2 };",
            "already matched",
        ),
        ("let n = match 1 { true => 1, _ => 2 };", "this pattern is a bool"),
        (
            "enum E { A } enum G { A } let n = match E::A { G::A => 1, _ => 2 };",
            "this pattern is a G",
        ),
        (
            "enum E { A } let n = match E::A { E::B => 1, _ => 2 };",
            "has no variant 'B'",
        ),
        ("struct P { } let n = match P { } { _ => 1 };", "expected"),
        ("let n = match [1] { _ => 1 };", "cannot match on an Array<number, 1>"),
        ("let n = match 1 { 0 => 1, _ => true };", "'match' arms have different types"),
    ],
)
def test_errors(source: str, fragment: str) -> None:
    if fragment == "expected":
        # A struct literal can't be a match scrutinee: that's a syntax error.
        from mist.syntax import MistSyntaxError

        with pytest.raises(MistSyntaxError):
            check_source(source)
        return
    assert_error(source, fragment)


def test_errors_are_collected_and_sorted() -> None:
    result = check_source("let a = x; let b = y; let c: number = true;")
    assert [d.message for d in result.errors] == [
        "unknown name 'x'",
        "unknown name 'y'",
        "expected a number, found a bool",
    ]
    assert [d.span.column for d in result.errors] == [9, 20, 39]
    assert str(result.errors[0]) == "1:9: unknown name 'x'"


def test_errors_do_not_cascade() -> None:
    # One unknown name yields one error, not one per use of the result.
    assert errors("let a = x + 1; let b = a * 2 == a; print(b);") == [
        "unknown name 'x'"
    ]


@pytest.mark.parametrize(
    "source, message",
    [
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
            (
                "func g(a: &number) -> number { *a } "
                "func f(a: &number) -> number { g({ a }) }"
            ),
            "a reference can only be dereferenced or passed to a call",
        ),
    ],
)
def test_reference_errors_do_not_cascade(source: str, message: str) -> None:
    assert errors(source) == [message]


def test_reference_value_still_reported_without_reference_return() -> None:
    # Only a rejected `-> &T` silences the reference it returns.
    assert errors("func f(a: &number) -> number { a }") == [
        "a reference can only be dereferenced or passed to a call"
    ]


def test_unreachable_reported_once() -> None:
    assert errors("func f() { return; print(1); print(2); }") == ["unreachable code"]


# The tables the checker produces (keyed by node identity).


def test_expression_types_are_recorded() -> None:
    result = check_source(
        "struct P { x: number } enum E { A } let p = P { x: 1 }; let e = E::A; "
        'let s = "a"; let b = 1 < 2; let i = @copper; let a = [1, 2];'
    )
    assert result.ok
    lets = [n for n in result.program.body if isinstance(n, ast.Let)]
    types = [result.types[id(let.value)] for let in lets]
    assert types == [
        StructType("P"),
        EnumType("E"),
        STR,
        BOOL,
        ITEM,
        ArrayType(NUMBER, 2),
    ]


def test_names_resolve_to_bindings_by_identity() -> None:
    result = check_source("let x = 1; let x = x + 1; print(x);")
    first, second, call = result.program.body
    assert isinstance(first, ast.Let) and isinstance(second, ast.Let)
    assert isinstance(call, ast.ExprStmt) and isinstance(call.expr, ast.Call)
    # The two `x` uses are equal as AST values but resolve to different bindings.
    assert isinstance(second.value, ast.Binary)
    inner_x = second.value.left
    printed_x = call.expr.args[0]
    assert inner_x == printed_x
    assert result.names[id(inner_x)] is result.bindings[id(first)]
    assert result.names[id(printed_x)] is result.bindings[id(second)]


def test_recursive_functions_are_recorded() -> None:
    result = check_source(
        "func a() { b(); } func b() { a(); } func c() { c(); } func d() { a(); }"
    )
    assert result.ok
    assert result.recursive == {"a", "b", "c"}


# S17: an array can't change while a `for` loop iterates over it.


@pytest.mark.parametrize(
    "source",
    [
        "let a = [1, 2]; for x in a do { print(a[0] + x); }",
        (
            "struct S { items: Array<number, 2>, count: number } "
            "let mut s = S { items: [1, 2], count: 0 }; "
            "for x in s.items do { s.count += x; }"
        ),
        "let mut g = [[1, 2], [3, 4]]; for x in g[0] do { g[1][0] = x; }",
        "func f(r: &number) { } let a = [1, 2]; for x in a do { f(&a[0]); }",
        "let mut a = [1, 2]; for x in a do { print(x); } a[0] = 3;",
        "let mut b = [1, 2]; for x in [1, 2] do { b[0] = x; }",
        "let mut a = [1, 2]; for i in 0..2 do { a[i] = i; }",
    ],
)
def test_iterated_array_may_be_read(source: str) -> None:
    assert_ok(source)


@pytest.mark.parametrize(
    "source",
    [
        "let mut a = [1, 2]; for x in a do { a[0] = x; }",
        "let mut a = [1, 2]; for x in a do { a[0] += 1; }",
        "let mut a = [1, 2]; for x in a do { a = [3, 4]; }",
        "func f(r: &mut number) { } let mut a = [1, 2]; for x in a do { f(&mut a[1]); }",
        (
            "func f(r: &mut Array<number, 2>) { } let mut a = [1, 2]; "
            "for x in a do { f(&mut a); }"
        ),
        (
            "struct S { items: Array<number, 2> } let mut s = S { items: [1, 2] }; "
            "for x in s.items do { s = S { items: [3, 4] }; }"
        ),
        "func f(r: &mut Array<number, 2>) { for x in *r do { r[0] = x; } }",
        (
            "func g(r: &mut Array<number, 2>) { } "
            "func f(r: &mut Array<number, 2>) { for x in r do { g(r); } }"
        ),
        "let mut a = [1, 2]; for x in a do { for y in [1] do { a[1] = y; } }",
    ],
)
def test_iterated_array_cannot_change(source: str) -> None:
    assert_error(source, "while a 'for' loop iterates over it")


def test_null_for_units_and_buildings() -> None:
    assert_ok("let mut a: Unit; let mut b: Building; a = null; b = null;")
    assert_ok("let mut a: Unit; if a == null then { a = @unit; } print(a != null);")
    assert_ok("let mut a: Unit; print(a);")  # starts as null
    assert_ok("let a: Unit; a = @unit; print(a);")  # still deferred init


def test_null_is_rejected_elsewhere() -> None:
    assert_error("let x = null;", "cannot infer a type from 'null'")
    assert_error("let n: number = null;", "expected a number, found a null")
    assert_error("print(null == null);", "cannot be compared")
    assert_error("let mut n: number; print(n);", "before it is assigned")
    assert_error("let a: Unit = null; print(a == 0);", "cannot compare")
