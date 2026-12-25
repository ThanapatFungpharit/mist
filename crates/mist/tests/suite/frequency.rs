//! The static estimate of how often blocks run (CODEGEN.md G11).

use mist::analysis::frequency::{Frequencies, LOOP_EXIT_STAY, LOOP_TRIPS};
use mist::intern::Name;
use mist::ir::{BlockId, Instr, Range, Terminator};
use mist::mlog::OpKind;
use mist::{Options, compile_program};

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
    chances.iter().for_each(|p| assert_near(*p, 0.5));
}

/// The chances that the branches of the entry function take their first side,
/// in order.
fn firsts(source: &str) -> Vec<f64> {
    let program = optimized(source);
    let found = Frequencies::new(&program);
    let branches = (program.main.each_block())
        .filter(|(_, block)| matches!(block.terminator, Terminator::Branch { .. }));
    let chances = branches.map(|(b, _)| found.blocks[0].chances[b.index()][0].1);
    chances.collect()
}

/// Whether some branch goes to one side with chance `p`, whichever it is.
#[track_caller]
fn assert_some(source: &str, p: f64) {
    let firsts = firsts(source);
    let is_near = |x: f64| (x - p).abs() < 1e-3;
    assert!(
        firsts.iter().any(|x| is_near(*x) || is_near(1.0 - x)),
        "{p} is not in {firsts:?}"
    );
}

#[test]
fn a_break_on_the_unknown_leaves_less_often_than_the_test() {
    let source = "let mut i = 0; while i < @links do { if @time < 9 then { break; } i += 1; }";
    assert_some(source, LOOP_EXIT_STAY);
}

#[test]
fn a_break_on_known_values_leaves_by_their_chance() {
    let source = "let mut i = 0; while i < @links do { if rand(1) < 0.1 then { break; } i += 1; }";
    assert_some(source, 0.9);
}

#[test]
fn a_loop_is_run_to_see_when_it_ends() {
    // 1000, 100, 10 and 1; then 0.
    let source = "let t = @time; let mut n = 1000; \
                  while n > 0 do { print(n * t); n = div_floor(n, 10); }";
    assert_near(branch(source).0, 5.0);
    // 2 to 10; then 121 > 100.
    let source = "let t = @time; let mut d = 2; while d * d <= 100 do { print(d * t); d += 1; }";
    assert_near(branch(source).0, 10.0);
}

#[test]
fn a_long_loop_goes_on_in_a_straight_line() {
    let source = "let t = @time; let mut i = 0; while i < 90000 do { print(i * t); i += 3; }";
    assert_near(1.0 - 1.0 / branch(source).0, 1.0 - 1.0 / 10_000.0);
    let source = "let t = @time; let mut i = 0; while i < 9000 do { print(i * t); i += 3; }";
    assert_near(branch(source).0, 3001.0);
}

#[test]
fn a_remainder_is_anywhere_below_what_divides() {
    assert_some(
        "if floor(@time) % 5 == 0 then { print(1); } else { print(2); }",
        0.2,
    );
    assert_some(
        "if floor(@time) % 10 < 3 then { print(1); } else { print(2); }",
        0.3,
    );
}

#[test]
fn values_told_apart_are_out() {
    let source = "let x = floor(@time) % 4; if x == 0 then { print(1); } \
                  else { if x == 1 then { print(2); } else { print(@time); } }";
    assert_some(source, 0.25);
    assert_some(source, 1.0 / 3.0);
}

#[test]
fn a_bit_is_set_half_the_time() {
    let source = "if floor(@time) & 32768 != 0 then { print(1); } else { print(@time); }";
    assert_some(source, 0.5);
}

/// How often the block of the entry function that runs most does, by the
/// estimate, in the program as it is compiled: with its jump tables.
fn most(source: &str) -> f64 {
    let compiled = compile_program(source, &Options::default()).unwrap();
    let runs = &Frequencies::new(&compiled.program).blocks[0].runs;
    runs.iter().copied().fold(0.0, f64::max)
}

/// A check of an index would stop the program, and isn't how the loop ends.
#[test]
fn a_check_of_an_index_ends_no_loop() {
    let source = "let mut a = [0; 50]; for i in 0..50 do { a[i] = @time; } \
                  let n = @links; let mut i = 0; let mut s = 0; \
                  while i < 300 do { let k = i * n % 60; s += a[k]; a[k] = s; i += 1; if i == n then { s = 0; } } \
                  print(s);";
    assert_near(most(source), 301.0);
}

/// How often the blocks of the entry function that end in a branch run.
fn tests(source: &str) -> Vec<f64> {
    let program = optimized(source);
    let runs = &Frequencies::new(&program).blocks[0].runs;
    let branches = (program.main.each_block())
        .filter(|(_, block)| matches!(block.terminator, Terminator::Branch { .. }));
    branches.map(|(b, _)| runs[b.index()]).collect()
}

/// An unknown bound is guessed, a count of 10, and not the laps to it: a loop
/// whose body is repeated takes as long as before.
#[test]
fn a_loop_repeated_in_its_body_takes_as_long() {
    let source = "let t = @time; for i in 0..t do { print(i * t); }";
    assert_near(branch(source).0, 11.0);
    // 0 to 9 in fives, and none left over.
    let source = "let t = @time; let mut i = 0; let last = t - 4; \
                  while i < last do { print(i * t); i += 5; } \
                  while i < t do { print(i); i += 1; }";
    let found = tests(source);
    assert_near(found[0], 3.0);
    assert!(found[1] < 4.0, "{found:?}");
}

/// The start of a counter that runs to a constant is guessed as well.
#[test]
fn a_counter_down_from_the_unknown_takes_ten_laps() {
    let source = "let t = @time; let mut i = t; while i > 0 do { print(i * t); i -= 1; }";
    assert_near(branch(source).0, 11.0);
}

/// Nobody writes a loop that never runs: the guess was wrong.
#[test]
fn a_loop_is_taken_to_run() {
    let source = "let t = @time; let mut i = 50; while i < @links do { print(i * t); i += 1; }";
    assert_near(branch(source).0, LOOP_TRIPS + 1.0);
}

/// The optimizer widens a range until it holds, often far past every value:
/// that is no guess of how long a loop to it runs.
#[test]
fn a_proven_range_is_no_guess() {
    let source = "let t = @time; for i in 0..floor(t) do { print(i * t); }";
    let mut program = optimized(source);
    let f = &mut program.main;
    let bound = f.instrs().find_map(|i| match i {
        Instr::Op { dest, kind, .. } if *kind == OpKind::Floor => Some(*dest),
        _ => None,
    });
    f[bound.unwrap()].range = Some(Range::integers(-1.0, 12345.0));
    let runs = &Frequencies::new(&program).blocks[0].runs;
    assert_near(runs.iter().copied().fold(0.0, f64::max), LOOP_TRIPS + 1.0);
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
