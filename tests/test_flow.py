"""Definite assignment and moves (SEMANTICS.md S10, S12)."""

import pytest

from mist.semantics import check_source


def errors(source: str) -> list[str]:
    return [str(e) for e in check_source(source).errors]


@pytest.mark.parametrize(
    "source",
    [
        "let x: number; x = 1; print(x);",
        "let mut x: number; x = 1; x = 2; print(x);",
        "let x: number; if true then { x = 1; } else { x = 2; } print(x);",
        (
            "func f() { let x: number; if true then { x = 1; } else { return; } "
            "print(x); }"
        ),
        (
            "let x: number; if true then { x = 1; } else if false then { x = 2; } "
            "else { x = 3; } print(x);"
        ),
        (
            "enum E { A, B } let e = E::A; let x: number; "
            "match e { E::A => { x = 1; }, E::B => { x = 2; } } print(x);"
        ),
        # `repeat` runs its body at least once.
        "let mut x: number; repeat { x = 1; } until true; print(x);",
        # A loop condition always runs.
        "let mut x: number; while { x = 1; false } do { } print(x);",
        # Declared inside the loop: a fresh binding on each iteration.
        "while false do { let x: number; x = 1; print(x); }",
        "for i in 0..3 do { let x: number; x = i; print(x); }",
        # Assigned before the loop, read inside it.
        "let x: number; x = 1; while false do { print(x); }",
        # A diverging branch doesn't need to assign.
        (
            "func f(c: bool) -> number { let x: number; if c then { x = 1; } "
            "else { return 0; } x }"
        ),
        # `continue` in `repeat` goes to the condition, after an assignment.
        (
            "let mut x: number; repeat { x = 1; if true then { continue; } } "
            "until x > 0; print(x);"
        ),
        # Assigned in the left operand of `and`.
        "let mut x: number; if { x = 1; true } and false then { } print(x);",
        # Whole-value assignment of an array.
        "let a: Array<number, 2>; a = [1, 2]; print(a[0]);",
        "let mut a: Array<number, 2>; a = [1, 2]; a[0] = 3; print(a[0]);",
    ],
)
def test_valid(source: str) -> None:
    assert errors(source) == []


@pytest.mark.parametrize(
    ("source", "fragment"),
    [
        ("let x: number; print(x);", "'x' is used before it is assigned"),
        (
            "let x: number; if true then { x = 1; } print(x);",
            "'x' may be unassigned here",
        ),
        (
            "let x: number; if true then { x = 1; } else { } print(x);",
            "'x' may be unassigned here",
        ),
        (
            (
                "enum E { A, B } let e = E::A; let x: number; "
                "match e { E::A => { x = 1; }, E::B => { } } print(x);"
            ),
            "'x' may be unassigned here",
        ),
        (
            "let mut x: number; while true do { x = 1; } print(x);",
            "'x' may be unassigned here",
        ),
        (
            "let mut x: number; for i in 0..3 do { x = i; } print(x);",
            "'x' may be unassigned here",
        ),
        (
            (
                "let mut x: number; repeat { if true then { break; } x = 1; } "
                "until true; print(x);"
            ),
            "'x' may be unassigned here",
        ),
        (
            "let mut x: number; if false and { x = 1; true } then { } print(x);",
            "'x' may be unassigned here",
        ),
        # Reads in all their forms.
        ("let mut x: number; x += 1;", "'x' is used before"),
        (
            "struct P { a: number } let mut p: P; p.a = 1;",
            "'p' is used before",
        ),
        ("let mut a: Array<number, 2>; a[0] = 1;", "'a' is used before"),
        (
            "func f(r: &mut number) { } let mut x: number; f(&mut x);",
            "'x' is used before",
        ),
        ("let x: number; let y = x + 1;", "'x' is used before"),
        ("func f() { let x: number; print(x); }", "'x' is used before"),
        # Used in its own assignment.
        ("let mut x: number; x = x + 1;", "'x' is used before"),
        # Immutable: assigned once on each path.
        ("let x: number; x = 1; x = 2;", "'x' is already assigned"),
        (
            "let x: number; if true then { x = 1; } x = 2;",
            "'x' may already be assigned",
        ),
        (
            "let x: number; while false do { x = 1; }",
            "'x' is assigned in a loop",
        ),
        (
            "let x: number; repeat { x = 1; } until true;",
            "'x' is assigned in a loop",
        ),
        (
            "let x: number; for i in 0..1 do { x = i; }",
            "'x' is assigned in a loop",
        ),
        (
            "let x: number; while true do { while true do { x = 1; } }",
            "'x' is assigned in a loop",
        ),
    ],
)
def test_errors(source: str, fragment: str) -> None:
    messages = errors(source)
    assert any(fragment in m for m in messages), messages


def test_each_binding_reported_once() -> None:
    assert errors("let x: number; print(x); print(x);") == [
        "1:22: variable 'x' is used before it is assigned"
    ]


def test_unreachable_code_has_no_errors() -> None:
    messages = errors("func f() { let x: number; return; print(x); }")
    assert messages == ["1:35: unreachable code"]


# Moves (S12).

P = "struct P { a: number } struct Q { p: P } func take(p: P) { } "


@pytest.mark.parametrize(
    "source",
    [
        P + "let p = P { a: 1 }; let q = p; print(q.a);",
        # Copy types don't move.
        "let x = 1; let y = x; print(x + y);",
        P + "let p = P { a: 1 }; let a = p.a; print(p.a + a);",
        # Borrowing doesn't move.
        "func f(r: &P) { } " + P + "let p = P { a: 1 }; f(&p); take(p);",
        # Reassigning after a move.
        P + "let mut p = P { a: 1 }; take(p); p = P { a: 2 }; print(p.a);",
        P + "let mut p = P { a: 1 }; while true do { take(p); p = P { a: 1 }; }",
        # Moved on one branch, the other returns.
        (
            "struct R { a: number } func g(c: bool, r: R) -> number "
            "{ if c then { let s = r; return s.a; } r.a }"
        ),
        # Moved once, then the loop ends.
        P + "let p = P { a: 1 }; while true do { take(p); break; }",
        # Declared inside the loop.
        P + "while true do { let p = P { a: 1 }; take(p); }",
        # The tail of a block moves only if the block's value is used.
        P + "let p = P { a: 1 }; let q = { p }; print(q.a);",
        # Struct and array literals.
        P + "let p = P { a: 1 }; let q = Q { p: p }; print(q.p.a);",
        P + "let p = P { a: 1 }; let a = [p]; print(a[0].a);",
        # A function returns a parameter by moving it.
        "struct R { a: number } func id(r: R) -> R { r }",
        # Fields of a temporary value.
        P + "func mk() -> Q { Q { p: P { a: 1 } } } let p = mk().p;",
        # Reading through a reference.
        "struct R { a: number } func f(r: &R) -> number { r.a }",
    ],
)
def test_moves_valid(source: str) -> None:
    assert errors(source) == []


@pytest.mark.parametrize(
    ("source", "fragment"),
    [
        (
            P + "let p = P { a: 1 }; take(p); print(p.a);",
            "'p' is used after it was moved",
        ),
        (
            P + "let p = P { a: 1 }; let q = p; take(p);",
            "'p' is used after it was moved",
        ),
        (P + "let p = P { a: 1 }; take(p); take(p);", "'p' is used after it was moved"),
        (
            P + "let p = P { a: 1 }; if true then { take(p); } print(p.a);",
            "'p' is used after it was moved",
        ),
        (
            "func f(r: &P) { } " + P + "let p = P { a: 1 }; take(p); f(&p);",
            "'p' is used after it was moved",
        ),
        (
            P + "let mut p = P { a: 1 }; take(p); p.a = 2;",
            "'p' is used after it was moved",
        ),
        (
            "let a = [1, 2]; let b = a; print(a[0]);",
            "'a' is used after it was moved",
        ),
        ("struct R { a: number } func f(r: R) -> R { let s = r; r }", "'r' is used"),
        # Moves in loops.
        (
            P + "let p = P { a: 1 }; while true do { take(p); }",
            "'p' is moved in a loop",
        ),
        (
            P + "let p = P { a: 1 }; for i in 0..3 do { take(p); }",
            "'p' is moved in a loop",
        ),
        (
            P + "let p = P { a: 1 }; repeat { take(p); } until false;",
            "'p' is moved in a loop",
        ),
        (
            P + "let mut p = P { a: 1 }; while true do { take(p); "
            "if true then { continue; } p = P { a: 1 }; }",
            "'p' is moved in a loop",
        ),
        # No partial moves.
        (
            P + "let q = Q { p: P { a: 1 } }; let p = q.p;",
            "cannot move a field out of a struct",
        ),
        (
            P + "let a = [P { a: 1 }]; take(a[0]);",
            "cannot move an element out of an array",
        ),
        # No moves out of references.
        (
            "struct R { a: number } func f(r: &R) -> R { *r }",
            "cannot move a value out of a reference",
        ),
        (
            P + "func f(q: &Q) -> P { q.p }",
            "cannot move a value out of a reference",
        ),
    ],
)
def test_moves_errors(source: str, fragment: str) -> None:
    messages = errors(source)
    assert any(fragment in m for m in messages), messages


def test_move_in_loop_reported_once() -> None:
    source = P + "let p = P { a: 1 }; while true do { take(p); }"
    assert errors(source) == [
        (
            f"1:{len(P) + 42}: 'p' is moved in a loop; "
            "assign it a new value before the next iteration"
        )
    ]
