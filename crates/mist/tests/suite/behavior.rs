//! Programs that every stage must keep the behavior of (DOCS §8.2): they
//! print the same on the reference interpreter before and after it.

use mist_vm::interpreter::Options;
use mist_vm::{Ending, Outcome, interpret};

use crate::testing::PROGRAMS;
use crate::{checker, docs, flow, lowered};

/// Every program to check behavior on: those here, the example of
/// GRAMMAR.md §8, and those the checker's tests accept.
pub fn programs() -> Vec<String> {
    let mut all = vec![docs::grammar_example()];
    for list in [PROGRAMS, checker::VALID, flow::ASSIGNED, flow::MOVED] {
        all.extend(list.iter().map(|p| (*p).to_owned()));
    }
    all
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
        ("for i in 0..2.5 do { print(i); }", &["0", "1", "2"], End),
        (
            "let a = [1, 2]; let mut i = 0; while true do { print(a[i]); i += 1; }",
            &["1", "2"],
            Stop,
        ),
        (
            "func fib(n: number) -> number { if n < 2 then { n } else { fib(n - 1) + fib(n - 2) } } print(fib(10));",
            &["55"],
            End,
        ),
        (
            "func bump(r: &mut number) { *r += 1; } let mut a = [1, 2]; let i = 1; bump(&mut a[i]); print(a[1]);",
            &["3"],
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
        ("while true do { }", &[], Timeout),
    ];
    for (source, printed, ending) in cases {
        let result = run(source);
        assert_eq!(result.printed, *printed, "{source}");
        assert_eq!(result.ending, *ending, "{source}");
    }
}
