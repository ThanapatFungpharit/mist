//! IR-to-IR optimization (OPTIMIZE.md; DOCS §8).

mod counted;
mod dce;
mod evaluate;
mod gvn;
mod joins;
mod logic;
mod loops;
mod lse;
mod peephole;
mod ranges;
mod reach;
mod readings;
mod sccp;
mod simplify;
mod sink;
mod tabulate;
mod unroll;

pub use counted::repeat_counted;
pub use joins::duplicate_joins;
pub use sink::sink_copies;
pub use tabulate::tabulate;
pub use unroll::{repeat_shifting, unroll};

use crate::analysis::summary::{Summaries, summarize};
use crate::ir::{Arrays, Function, Program};

/// What a pass may ask of the program its function is in.
pub struct Context<'a> {
    pub arrays: &'a Arrays,
    /// What each callee does (O6). A call to a function without a summary may
    /// write every array passed to it and is never removed.
    pub summaries: &'a Summaries,
}

/// Rewrites a function, and returns whether it changed.
pub type Pass = fn(&mut Function, &Context) -> bool;

/// The passes, in order and by name; the list runs until none changes anything
/// (O3).
const PASSES: [(&str, Pass); 13] = [
    ("sccp", sccp::sccp),
    ("ranges", ranges::range_analysis),
    ("peephole", peephole::peephole),
    ("copies", dce::copy_propagation),
    ("gvn", gvn::gvn),
    ("readings", readings::readings),
    ("lse", lse::lse),
    ("licm", loops::licm),
    ("strength", loops::strength_reduction),
    ("dce", dce::dead_code),
    ("sink", sink::sink),
    ("logic", logic::logical_operations),
    ("simplify", simplify::simplify),
];

const MAX_ROUNDS: usize = 50;

/// The passes to run on a program, before or after storage selection. After
/// it, load and store elimination is left out: it reasons about arrays one
/// function at a time, and then an array's storage is static and may be shared
/// with other functions (STORAGE.md §3).
pub fn passes(is_stored: bool) -> impl Iterator<Item = (&'static str, Pass)> + Clone {
    (PASSES.into_iter()).filter(move |(name, _)| !(is_stored && *name == "lse"))
}

/// Runs the passes on `f` until none changes anything, calling `after` with
/// each one's name once it ran.
pub fn optimize_function(
    f: &mut Function,
    context: &Context,
    is_stored: bool,
    mut after: impl FnMut(&str, &Function),
) {
    for _ in 0..MAX_ROUNDS {
        let mut changed = false;
        for (name, pass) in passes(is_stored) {
            changed |= pass(f, context);
            after(name, f);
        }
        if !changed {
            return;
        }
    }
    panic!("no fixed point after {MAX_ROUNDS} rounds in '{}'", f.name);
}

/// Optimizes every function of a program, calling `after` with each pass's
/// name and what it made.
pub fn optimize_with(program: &mut Program, mut after: impl FnMut(&str, &Function, &Arrays)) {
    for n in 0..=program.functions.len() {
        optimize_nth_with(program, n, &mut after);
    }
}

/// Optimizes function number `n`, `main` being the one past the last, with
/// summaries of the others as they are.
fn optimize_nth_with(
    program: &mut Program,
    n: usize,
    mut after: impl FnMut(&str, &Function, &Arrays),
) {
    let is_stored = program.storage.is_some();
    let summaries = summarize(&program.functions, &program.arrays);
    let context = Context {
        arrays: &program.arrays,
        summaries: &summaries,
    };
    let f = match program.functions.get_index_mut(n) {
        Some((_, f)) => f,
        None => &mut program.main,
    };
    optimize_function(f, &context, is_stored, |name, f| {
        after(name, f, context.arrays);
    });
}

/// Optimizes function number `n`, also running its loops on constants (O24).
pub fn optimize_nth(program: &mut Program, n: usize) {
    optimize_nth_with(program, n, |_, _, _| {});
    while evaluate::run_constant_loops(program.nth_function_mut(n)) {
        optimize_nth_with(program, n, |_, _, _| {});
    }
}

pub fn optimize(program: &mut Program) {
    for n in 0..=program.functions.len() {
        optimize_nth(program, n);
    }
}
