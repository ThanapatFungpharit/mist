//! Definite assignment and moves (SEMANTICS.md S10, S12).

use crate::{assert_each, assert_errors, errors, located_errors};

pub const ASSIGNED: &[&str] = &[
    "let x: number; x = 1; print(x);",
    "let mut x: number; x = 1; x = 2; print(x);",
    "let x: number; if true then { x = 1; } else { x = 2; } print(x);",
    "func f() { let x: number; if true then { x = 1; } else { return; } print(x); }",
    "let x: number; if true then { x = 1; } else if false then { x = 2; } else { x = 3; } print(x);",
    "enum E { A, B } let e = E::A; let x: number; match e { E::A => { x = 1; }, E::B => { x = 2; } } print(x);",
    // `repeat` runs its body at least once.
    "let mut x: number; repeat { x = 1; } until true; print(x);",
    // A loop condition always runs.
    "let mut x: number; while { x = 1; false } do { } print(x);",
    // Declared inside the loop: a fresh binding on each iteration.
    "while false do { let x: number; x = 1; print(x); }",
    "for i in 0..3 do { let x: number; x = i; print(x); }",
    // Assigned before the loop, read inside it.
    "let x: number; x = 1; while false do { print(x); }",
    // A diverging branch doesn't need to assign.
    "func f(c: bool) -> number { let x: number; if c then { x = 1; } else { return 0; } x }",
    // `continue` in `repeat` goes to the condition, after an assignment.
    "let mut x: number; repeat { x = 1; if true then { continue; } } until x > 0; print(x);",
    // Assigned in the left operand of `and`.
    "let mut x: number; if { x = 1; true } and false then { } print(x);",
    // Whole-value assignment of an array.
    "let a: Array<number, 2>; a = [1, 2]; print(a[0]);",
    "let mut a: Array<number, 2>; a = [1, 2]; a[0] = 3; print(a[0]);",
];

const UNASSIGNED: &[(&str, &str)] = &[
    (
        "let x: number; print(x);",
        "'x' is used before it is assigned",
    ),
    (
        "let x: number; if true then { x = 1; } print(x);",
        "'x' may be unassigned here",
    ),
    (
        "let x: number; if true then { x = 1; } else { } print(x);",
        "'x' may be unassigned here",
    ),
    (
        "enum E { A, B } let e = E::A; let x: number; match e { E::A => { x = 1; }, E::B => { } } print(x);",
        "'x' may be unassigned here",
    ),
    (
        "let x: number; match 1 { 1 if { x = 1; true } => { print(x); }, _ => { print(x); } }",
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
        "let mut x: number; repeat { if true then { break; } x = 1; } until true; print(x);",
        "'x' may be unassigned here",
    ),
    (
        "let mut x: number; if false and { x = 1; true } then { } print(x);",
        "'x' may be unassigned here",
    ),
    // Reads in all their forms.
    ("let mut x: number; x += 1;", "'x' is used before"),
    (
        "struct P { a: number } let mut p: P; p.a = 1;",
        "'p' is used before",
    ),
    (
        "let mut a: Array<number, 2>; a[0] = 1;",
        "'a' is used before",
    ),
    (
        "func f(r: &mut number) { } let mut x: number; f(&mut x);",
        "'x' is used before",
    ),
    ("let x: number; let y = x + 1;", "'x' is used before"),
    (
        "func f() { let x: number; print(x); }",
        "'x' is used before",
    ),
    // Used in its own assignment.
    ("let mut x: number; x = x + 1;", "'x' is used before"),
    // Immutable: assigned once on each path.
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
];

#[test]
fn definite_assignment() {
    assert_each(ASSIGNED, |source| errors(source).is_empty());
    assert_errors(UNASSIGNED);
}

#[test]
fn each_binding_is_reported_once() {
    assert_eq!(
        located_errors("let x: number; print(x); print(x);"),
        ["1:22: variable 'x' is used before it is assigned"]
    );
}

#[test]
fn unreachable_code_has_no_errors_of_its_own() {
    assert_eq!(
        located_errors("func f() { let x: number; return; print(x); }"),
        ["1:35: unreachable code"]
    );
}

// Moves (S12).

pub const MOVED: &[&str] = &[
    "struct P { a: number } struct Q { p: P } func take(p: P) { } let p = P { a: 1 }; let q = p; print(q.a);",
    // Copy types don't move.
    "let x = 1; let y = x; print(x + y);",
    "struct P { a: number } struct Q { p: P } func take(p: P) { } let p = P { a: 1 }; let a = p.a; print(p.a + a);",
    // Borrowing doesn't move.
    "func f(r: &P) { } struct P { a: number } struct Q { p: P } func take(p: P) { } let p = P { a: 1 }; f(&p); take(p);",
    // Borrowing a temporary value made from a borrow, twice over.
    "struct P { a: number } func twice(r: &P) -> P { P { a: r.a * 2 } } let p = P { a: 1 }; print(twice(&twice(&p)).a + p.a);",
    // Reassigning after a move.
    "struct P { a: number } struct Q { p: P } func take(p: P) { } let mut p = P { a: 1 }; take(p); p = P { a: 2 }; print(p.a);",
    "struct P { a: number } struct Q { p: P } func take(p: P) { } let mut p = P { a: 1 }; while true do { take(p); p = P { a: 1 }; }",
    // Moved on one branch, the other returns.
    "struct R { a: number } func g(c: bool, r: R) -> number { if c then { let s = r; return s.a; } r.a }",
    // Moved once, then the loop ends.
    "struct P { a: number } struct Q { p: P } func take(p: P) { } let p = P { a: 1 }; while true do { take(p); break; }",
    // Declared inside the loop.
    "struct P { a: number } struct Q { p: P } func take(p: P) { } while true do { let p = P { a: 1 }; take(p); }",
    // The tail of a block moves only if the block's value is used.
    "struct P { a: number } struct Q { p: P } func take(p: P) { } let p = P { a: 1 }; let q = { p }; print(q.a);",
    // Struct and array literals.
    "struct P { a: number } struct Q { p: P } func take(p: P) { } let p = P { a: 1 }; let q = Q { p: p }; print(q.p.a);",
    "struct P { a: number } struct Q { p: P } func take(p: P) { } let p = P { a: 1 }; let a = [p]; print(a[0].a);",
    // A function returns a parameter by moving it.
    "struct R { a: number } func id(r: R) -> R { r }",
    // Fields of a temporary value.
    "struct P { a: number } struct Q { p: P } func take(p: P) { } func mk() -> Q { Q { p: P { a: 1 } } } let p = mk().p;",
    // Reading through a reference.
    "struct R { a: number } func f(r: &R) -> number { r.a }",
];

const MOVED_WRONGLY: &[(&str, &str)] = &[
    // The condition of an arm runs before the later arms (S14).
    (
        "struct P { a: number } func take(p: P) -> bool { true } let p = P { a: 1 }; match 1 { 1 if take(p) => { }, _ => { take(p); } }",
        "'p' is used after it was moved",
    ),
    (
        "struct P { a: number } func take(p: P) -> bool { true } let p = P { a: 1 }; take(p); take(p);",
        "move 'copy(&p)' instead",
    ),
    (
        "struct P { a: number } struct Q { p: P } func take(p: P) { } let p = P { a: 1 }; take(p); print(p.a);",
        "'p' is used after it was moved",
    ),
    (
        "struct P { a: number } struct Q { p: P } func take(p: P) { } let p = P { a: 1 }; let q = p; take(p);",
        "'p' is used after it was moved",
    ),
    (
        "struct P { a: number } struct Q { p: P } func take(p: P) { } let p = P { a: 1 }; take(p); take(p);",
        "'p' is used after it was moved",
    ),
    (
        "struct P { a: number } struct Q { p: P } func take(p: P) { } let p = P { a: 1 }; if true then { take(p); } print(p.a);",
        "'p' is used after it was moved",
    ),
    (
        "func f(r: &P) { } struct P { a: number } struct Q { p: P } func take(p: P) { } let p = P { a: 1 }; take(p); f(&p);",
        "'p' is used after it was moved",
    ),
    (
        "struct P { a: number } struct Q { p: P } func take(p: P) { } let mut p = P { a: 1 }; take(p); p.a = 2;",
        "'p' is used after it was moved",
    ),
    (
        "let a = [1, 2]; let b = a; print(a[0]);",
        "'a' is used after it was moved",
    ),
    (
        "struct R { a: number } func f(r: R) -> R { let s = r; r }",
        "'r' is used",
    ),
    // A temporary value takes what it is made of.
    (
        "struct P { a: number } func f(r: &P) { } let p = P { a: 1 }; f(&{ p }); print(p.a);",
        "'p' is used after it was moved",
    ),
    // Moves in loops.
    (
        "struct P { a: number } struct Q { p: P } func take(p: P) { } let p = P { a: 1 }; while true do { take(p); }",
        "'p' is moved in a loop",
    ),
    (
        "struct P { a: number } struct Q { p: P } func take(p: P) { } let p = P { a: 1 }; for i in 0..3 do { take(p); }",
        "'p' is moved in a loop",
    ),
    (
        "struct P { a: number } struct Q { p: P } func take(p: P) { } let p = P { a: 1 }; repeat { take(p); } until false;",
        "'p' is moved in a loop",
    ),
    (
        "struct P { a: number } struct Q { p: P } func take(p: P) { } let mut p = P { a: 1 }; while true do { take(p); if true then { continue; } p = P { a: 1 }; }",
        "'p' is moved in a loop",
    ),
    // No partial moves.
    (
        "struct P { a: number } struct Q { p: P } func take(p: P) { } let q = Q { p: P { a: 1 } }; let p = q.p;",
        "cannot move a field out of a struct",
    ),
    (
        "struct P { a: number } struct Q { p: P } func take(p: P) { } let a = [P { a: 1 }]; take(a[0]);",
        "cannot move an element out of an array",
    ),
    // No moves out of references.
    (
        "struct R { a: number } func f(r: &R) -> R { *r }",
        "cannot move a value out of a reference",
    ),
    (
        "struct P { a: number } struct Q { p: P } func take(p: P) { } func f(q: &Q) -> P { q.p }",
        "cannot move a value out of a reference",
    ),
];

#[test]
fn moves() {
    assert_each(MOVED, |source| errors(source).is_empty());
    assert_errors(MOVED_WRONGLY);
}

#[test]
fn a_move_in_a_loop_is_reported_once() {
    assert_eq!(
        located_errors(
            "struct P { a: number } func take(p: P) { }\nlet p = P { a: 1 }; while true do { \
             take(p); }"
        ),
        ["2:42: 'p' is moved in a loop; assign it a new value before the next iteration"]
    );
}
