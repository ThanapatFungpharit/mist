//! The static estimate of how often blocks run (CODEGEN.md G11).

use mist::analysis::frequency::{Frequencies, LOOP_EXIT_STAY, LOOP_TRIPS};
use mist::intern::Name;
use mist::ir::{BlockId, Terminator};

use crate::optimized;

#[track_caller]
fn assert_near(x: f64, expected: f64) {
    assert!(
        (x - expected).abs() < 1e-6 * expected.abs(),
        "{x} is not {expected}"
    );
}

/// How often the one block of the entry function that ends in a branch runs,
/// and the chances of its sides.
fn branch(source: &str) -> (f64, Vec<f64>) {
    let program = optimized(source);
    let found = Frequencies::new(&program);
    let mut branches = (program.main.each_block())
        .filter(|(_, block)| matches!(block.terminator, Terminator::Branch { .. }));
    let (b, _): (BlockId, _) = branches.next().unwrap();
    assert!(branches.next().is_none());
    let main = &found.blocks[0];
    let chances = main.chances[b.index()].iter().map(|(_, p)| *p);
    (main.runs[b.index()], chances.collect())
}

#[test]
fn a_loop_of_known_trips_runs_its_header_once_more() {
    assert_near(
        branch("let t = @tick; for i in 0..4 do { print(i * t); }").0,
        5.0,
    );
}

#[test]
fn a_loop_of_unknown_trips_runs_ten_times() {
    let (runs, _) = branch("for i in 0..@links do { print(i); }");
    assert_near(runs, LOOP_TRIPS + 1.0);
}

#[test]
fn an_if_takes_each_side_half_the_time() {
    let (runs, chances) =
        branch("let x = rand(1); if x < 0.5 then { print(1); } else { print(2); }");
    assert_near(runs, 1.0);
    assert_eq!(chances, [0.5, 0.5]);
}

#[test]
fn a_break_leaves_less_often_than_the_test() {
    let program = optimized(
        "let mut i = 0; while i < @links do { if rand(1) < 0.1 then { break; } i += 1; }",
    );
    let found = Frequencies::new(&program);
    let mut chances = found.blocks[0].chances.iter().flatten();
    assert!(chances.any(|(_, p)| (p - (1.0 - LOOP_EXIT_STAY)).abs() < 1e-9));
}

fn calls(source: &str, name: &str) -> f64 {
    Frequencies::new(&optimized(source)).calls[&Name::new(name)]
}

#[test]
fn a_function_runs_as_often_as_its_calls() {
    let source = "func f(x: number) { print(x); print(x * 2); } \
                  let t = @tick; for i in 0..4 do { f(i * t); }";
    assert_near(calls(source, "f"), 4.0);
}

#[test]
fn a_recursive_function_runs_ten_times_its_outside_calls() {
    let source = "func fib(n: number) -> number { if n < 2 then { n } else \
                  { fib(n - 1) + fib(n - 2) } } print(fib(@links));";
    assert_near(calls(source, "fib"), LOOP_TRIPS);
}
