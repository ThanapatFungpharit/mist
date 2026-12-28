//! Call lowering (CALLS.md).
//!
//! [`prepare_calls`] runs before storage selection: recursive tail calls become
//! loops, functions are inlined, and the program is optimized again (C1–C3).
//! [`plan_calls`] runs after it: strategies, tail calls and the stack (C4–C6).
//! [`remote`] and [`placement`] move functions to helper processors (C7, C8).

mod bound;
mod delay;
mod extract;
mod frame;
mod inline;
mod linear;
pub mod placement;
mod plan;
pub mod remote;
mod schedule;
mod steps;
mod tail;
mod undo;

pub use self::extract::extract_loops;
pub use self::plan::{plan_calls, room_for_calls, stack_users, stacked_returns};
pub use self::schedule::{movable, schedule};
pub(crate) use self::steps::{step_of, stepped};

use rustc_hash::FxHashSet;

use self::inline::inline_calls;
use self::linear::two_loops;
use self::tail::tail_loops;
use crate::analysis::calls::CallGraph;
use crate::intern::Name;
use crate::ir::Program;
use crate::opt::{
    duplicate_joins, optimize, optimize_nth, optimize_with_room, repeat_counted, repeat_shifting,
    sink_copies, unroll,
};

/// A keyed stack that holds fewer calls inside each other is a small one: arrays make room
/// for it where they can, and the compiler warns where they can't (CALLS.md C6).
pub const FEW_CALLS: u64 = 8;

/// How many joins are copied one at a time, with the function optimized after
/// each, before twice as many are copied in each round (OPTIMIZE.md O13).
const SINGLE_JOINS: u32 = 32;

/// How many more instructions what runs while compiling may leave in a function
/// (OPTIMIZE.md O24): the elements of an array of 256.
const ELEMENTS_ROOM: usize = 512;

/// Turns recursive tail calls into loops, inlines, and optimizes again.
///
/// With `inline_all`, every non-recursive function is inlined (C2), and loops
/// with a constant trip count are unrolled while the copies fit `budget` IR
/// instructions (OPTIMIZE.md O12), as are copies of joins (O13) and the bodies of
/// loops that are repeated (O19, O21). All trade size for fewer executed
/// instructions (DOCS §8.1); the compiler lowers them when the program would not
/// fit.
pub fn prepare_calls(program: &mut Program, inline_all: bool, budget: usize) {
    let left = expand(program, inline_all, budget);
    repeat_loops(program, left, true);
}

/// [`prepare_calls`] up to the loops whose bodies are repeated. Returns what is
/// left of `budget`.
pub fn expand(program: &mut Program, inline_all: bool, mut budget: usize) -> usize {
    for f in program.functions.values_mut() {
        tail_loops(f);
    }
    inline_calls(program, inline_all);
    optimize(program);
    // Inlined, a function says what its calls pass; two loops can be inlined in turn.
    if two_loops(program) {
        inline_calls(program, inline_all);
        optimize(program);
    }
    for n in 0..=program.functions.len() {
        let mut rounds = 0;
        budget -= optimize_with_room(program, n, budget.min(ELEMENTS_ROOM));
        while budget > 0 {
            let f = program.nth_function_mut(n);
            let mut added = unroll(f, budget);
            if added == 0 {
                // One join at a time, so each copy sees what the last one
                // folded, until there are too many for that.
                rounds += 1;
                for _ in 0..1_u64 << u32::min(rounds - rounds.min(SINGLE_JOINS), 63) {
                    let more = duplicate_joins(f, budget - added);
                    added += more;
                    if more == 0 || added >= budget {
                        break;
                    }
                }
            }
            if added == 0 {
                break;
            }
            budget = budget.saturating_sub(added);
            optimize_nth(program, n);
        }
    }
    drop_uncalled(program);
    budget
}

/// Drops the functions that the program can't call, such as one whose calls all ran while
/// compiling (OPTIMIZE.md O24): a recursive one would ask for a stack.
fn drop_uncalled(program: &mut Program) {
    let graph = CallGraph::new(program);
    let mut called = FxHashSet::default();
    let mut work = vec![Name::default()];
    while let Some(name) = work.pop() {
        for callee in &graph.edges[&name] {
            if called.insert(*callee) {
                work.push(*callee);
            }
        }
    }
    program.functions.retain(|name, _| called.contains(name));
}

/// Repeats the bodies of loops within `budget` IR instructions: of those that
/// hand values from one variable to another (O19), and with `all`, of those that
/// count, one test for all the copies, and those whose values cycle (O21).
pub fn repeat_loops(program: &mut Program, mut budget: usize, all: bool) {
    for n in 0..=program.functions.len() {
        let mut added = if all {
            repeat_counted(program.nth_function_mut(n), budget)
        } else {
            0
        };
        // Then the passes left over, where their number is constant.
        while added > 0 {
            budget = budget.saturating_sub(added);
            optimize_nth(program, n);
            added = unroll(program.nth_function_mut(n), budget);
        }
        // All such loops at once: unrolling can leave a hundred of them.
        let added = repeat_shifting(program.nth_function_mut(n), budget, all);
        if added > 0 {
            budget = budget.saturating_sub(added);
            optimize_nth(program, n);
        }
        let (added, has_moved) = sink_copies(program.nth_function_mut(n), budget);
        if has_moved {
            budget = budget.saturating_sub(added);
            optimize_nth(program, n);
        }
    }
}
