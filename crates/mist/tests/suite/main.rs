//! The compiler's tests, in one binary: it links once.

mod behavior;
mod bounds;
mod calls;
mod carry;
mod chains;
mod checker;
mod closures;
mod codegen;
mod collections;
mod constants;
mod conveniences;
mod docs;
mod enums;
mod examples;
mod flow;
mod forms;
mod frequency;
mod game;
mod golden;
mod guide;
mod ir;
mod lexer;
mod lists;
mod modules;
mod opt;
mod overloads;
mod parser;
mod parts;
mod reads;
mod recursion;
mod remote;
mod speed;
mod storage;
#[path = "../../src/testing.rs"]
mod testing;
mod text;
mod traits;
mod trial;
mod world;

use std::fmt::Debug;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use mist::ir::{Layout, Program, printer};
use mist::semantics::check_source;
use mist::source::Diagnostic;
use mist_vm::{Outcome, interpret, interpreter};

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

/// Where storage put the array of that name in the source.
#[track_caller]
fn layout_of(program: &Program, hint: &str) -> Layout {
    let mut arrays = program.arrays.iter().filter(|a| a.hint == hint);
    let layout = arrays.find_map(|a| a.layout.clone());
    layout.unwrap_or_else(|| panic!("no storage for {hint}"))
}

/// The printed IR of one function.
fn print_of(program: &Program, name: &str) -> String {
    let f = program.each_function().find(|f| f.name == name);
    printer::function(f.unwrap(), &program.arrays)
}

fn count(text: &str, part: &str) -> usize {
    text.matches(part).count()
}

#[track_caller]
fn assert_has(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(text.contains(part), "no {part:?} in\n{text}");
    }
}

#[track_caller]
fn assert_lacks(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(!text.contains(part), "{part:?} in\n{text}");
    }
}

/// What the program does, run by the interpreter.
fn run(program: &Program) -> Outcome {
    interpret(program, &interpreter::Options::default())
}

/// What `work` gives, which must take less than `seconds`: about ten times what it does
/// take, for a slow computer, and well below what it took when its cost grew faster than
/// the program.
#[track_caller]
fn in_time<T: Send + 'static>(seconds: u64, work: impl FnOnce() -> T + Send + 'static) -> T {
    let (done, result) = mpsc::channel();
    thread::spawn(move || done.send(work()));
    match result.recv_timeout(Duration::from_secs(seconds)) {
        Ok(result) => result,
        Err(e) => panic!("not done in {seconds} seconds: {e}"),
    }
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
