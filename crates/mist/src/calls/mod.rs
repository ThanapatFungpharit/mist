//! Call lowering (CALLS.md).
//!
//! [`prepare_calls`] runs before storage selection: recursive tail calls become
//! loops, functions are inlined, and the program is optimized again (C1–C3).
//! [`plan_calls`] runs after it: strategies, tail calls and the stack (C4–C6).
//! [`remote`] and [`placement`] move functions to helper processors (C7, C8).

mod bound;
mod inline;
pub mod placement;
mod plan;
pub mod remote;
mod schedule;
mod tail;

pub use self::plan::{plan_calls, stacked_returns};
pub use self::schedule::{movable, schedule};

use self::inline::inline_calls;
use self::tail::tail_loops;
use crate::ir::Program;
use crate::opt::{duplicate_joins, optimize, optimize_nth, repeat_shifting, unroll};

/// How many joins are copied one at a time, with the function optimized after
/// each, before twice as many are copied in each round (OPTIMIZE.md O13).
const SINGLE_JOINS: u32 = 32;

/// Turns recursive tail calls into loops, inlines, and optimizes again.
///
/// With `inline_all`, every non-recursive function is inlined (C2), and loops
/// with a constant trip count are unrolled while the copies fit `budget` IR
/// instructions (OPTIMIZE.md O12), as are copies of joins (O13) and of loops that
/// shift their values (O19). All trade size for fewer executed instructions (DOCS
/// §8.1); the compiler lowers them when the program would not fit.
pub fn prepare_calls(program: &mut Program, inline_all: bool, mut budget: usize) {
    for f in program.functions.values_mut() {
        tail_loops(f);
    }
    inline_calls(program, inline_all);
    optimize(program);
    for n in 0..=program.functions.len() {
        let mut rounds = 0;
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
        // All such loops at once: unrolling can leave a hundred of them.
        let added = repeat_shifting(program.nth_function_mut(n), budget);
        if added > 0 {
            budget = budget.saturating_sub(added);
            optimize_nth(program, n);
        }
    }
}
