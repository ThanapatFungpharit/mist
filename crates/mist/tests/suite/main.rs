//! The compiler's tests, in one binary: it links once.

mod behavior;
mod chains;
mod checker;
mod docs;
mod flow;
mod frequency;
mod ir;
mod lexer;
mod opt;
mod parser;
#[path = "../../src/testing.rs"]
mod testing;

use std::fmt::Debug;

use mist::ir::Program;
use mist::semantics::check_source;
use mist::source::Diagnostic;

/// The checker's errors, with where they are.
fn located_errors(source: &str) -> Vec<String> {
    let (_, result) = check_source(source).unwrap_or_else(|e| panic!("{source}: {e}"));
    result.errors.iter().map(|e| e.to_string()).collect()
}

/// The checker's messages.
fn errors(source: &str) -> Vec<String> {
    let (_, result) = check_source(source).unwrap_or_else(|e| panic!("{source}: {e}"));
    result.errors.into_iter().map(|e| e.message).collect()
}

/// The IR of a valid program, right after lowering.
#[track_caller]
fn lowered(source: &str) -> Program {
    let (program, analysis) = check_source(source).unwrap_or_else(|e| panic!("{source}: {e}"));
    assert!(analysis.is_ok(), "{source}: {:?}", analysis.errors);
    mist::ir::lower(&program, &analysis, false)
}

/// The IR of a valid program, optimized.
#[track_caller]
fn optimized(source: &str) -> Program {
    let mut program = lowered(source);
    mist::opt::optimize(&mut program);
    program
}

/// Every case must hold: all that don't are listed.
#[track_caller]
fn assert_each<T: Copy + Debug>(cases: &[T], holds: impl Fn(T) -> bool) {
    let failed: Vec<T> = cases.iter().copied().filter(|&c| !holds(c)).collect();
    assert!(failed.is_empty(), "{} fail: {failed:#?}", failed.len());
}

/// Each program must have an error with the text beside it.
#[track_caller]
fn assert_errors(cases: &[(&str, &str)]) {
    assert_each(cases, |(source, text)| {
        errors(source).iter().any(|m| m.contains(text))
    });
}

/// Each source must be rejected as a syntax error with the text beside it.
#[track_caller]
fn assert_rejected<T>(cases: &[(&str, &str)], read: impl Fn(&str) -> Result<T, Diagnostic>) {
    assert_each(cases, |(source, text)| {
        read(source).is_err_and(|e| e.message.contains(text))
    });
}
