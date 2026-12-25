//! Per-function summaries (OPTIMIZE.md §4.2, O6).
//!
//! A call reads and writes only what its arguments give it (IR.md §6). The IR
//! passes an array to a call without saying whether the callee writes it, so
//! each function gets a summary computed from its body, bottom-up over the
//! call graph and to a fixed point for recursive functions. World effects are
//! already recorded on the function (IR.md I6).

use indexmap::IndexMap;
use rustc_hash::FxHashMap;

use super::dominators::{Dominators, loops};
use super::fold::number_of;
use crate::bits::BitSet;
use crate::intern::Name;
use crate::ir::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    /// The positions of the array parameters it may write, by a `store`, a
    /// `copy_array` into it, or by passing it to a call that may write it.
    pub writes: BitSet,
    /// Whether a call to it might not come back normally. It might `stop` on
    /// an unproven index (IR.md §4.2), run forever in a loop, or call a
    /// function that might. Such a call can't be removed even when its results
    /// are unused, because what follows it would then run.
    pub may_stop: bool,
    pub world_effects: bool,
}

impl Summary {
    /// Whether a call whose results are unused can be removed: it changes
    /// nothing the caller or the world can see, and always comes back.
    pub fn is_removable(&self) -> bool {
        self.writes.is_empty() && !self.may_stop && !self.world_effects
    }
}

/// The summary of each function, by name. A function without one may do
/// anything.
pub type Summaries = FxHashMap<Name, Summary>;

/// The caller's arrays that a call may write.
pub fn written_arrays<'a>(
    function: Name,
    dests: &'a [Dest],
    args: &'a [Arg],
    summaries: &'a Summaries,
) -> impl Iterator<Item = ArrayId> + 'a {
    let summary = summaries.get(&function);
    let results = dests.iter().filter_map(|d| match d {
        Dest::Array(a) => Some(*a),
        Dest::Value(_) => None,
    });
    let passed = args.iter().enumerate().filter_map(move |(n, a)| match a {
        Arg::Array(a) if summary.is_none_or(|s| s.writes.contains(n)) => Some(*a),
        _ => None,
    });
    results.chain(passed)
}

/// Whether each index is known to be in range of its dimension once truncated:
/// a constant, or a value whose range is in range.
pub fn indices_in_bounds(f: &Function, indices: &[Operand], dims: &[u64]) -> bool {
    indices.iter().zip(dims).all(|(index, size)| {
        let size = *size as f64;
        match index {
            Operand::Value(v) => (f[*v].range).is_some_and(|r| -1.0 < r.lo && r.hi < size),
            _ => number_of(*index).is_some_and(|x| (0.0..size).contains(&(x.trunc() + 0.0))),
        }
    })
}

/// Whether `i` can stop the program: an `elem` or a `copy_array` with an index
/// that isn't known to be in range (IR.md §4.2, §4.3), a `check`, or
/// `stop`.
pub fn may_stop(f: &Function, arrays: &Arrays, i: &Instr) -> bool {
    match i {
        Instr::Elem {
            array,
            indices,
            checked,
            ..
        } => *checked && !indices_in_bounds(f, indices, &arrays[*array].dims),
        Instr::CopyArray {
            dest,
            dest_indices,
            src,
            src_indices,
            is_unsafe,
        } => {
            !is_unsafe
                && !(indices_in_bounds(f, dest_indices, &arrays[*dest].dims)
                    && indices_in_bounds(f, src_indices, &arrays[*src].dims))
        }
        Instr::Check { .. } => true,
        Instr::Mindustry { name, .. } => *name == "stop",
        _ => false,
    }
}

/// What a function does itself, whatever it calls.
struct Body<'a> {
    f: &'a Function,
    /// The arrays it writes; `None` if it may write any.
    written: Option<Vec<ArrayId>>,
    may_stop: bool,
    calls: Vec<(Name, &'a [Dest], &'a [Arg])>,
}

impl<'a> Body<'a> {
    fn of(f: &'a Function, arrays: &Arrays) -> Body<'a> {
        let mut elems = FxHashMap::default();
        for i in f.instrs() {
            if let Instr::Elem { dest, array, .. } = i {
                elems.insert(*dest, *array);
            }
        }
        let mut written = Some(Vec::new());
        let mut calls = Vec::new();
        for i in f.instrs() {
            let to = match i {
                Instr::Store { elem, .. } => elems.get(elem).copied(),
                Instr::CopyArray { dest, .. } => Some(*dest),
                Instr::Call {
                    dests,
                    function,
                    args,
                    ..
                } => {
                    calls.push((*function, &dests[..], &args[..]));
                    continue;
                }
                _ => continue,
            };
            written = written.zip(to).map(|(mut written, to)| {
                written.push(to);
                written
            });
        }
        Body {
            f,
            written,
            may_stop: f.instrs().any(|i| may_stop(f, arrays, i))
                || !loops(f, &Dominators::new(f)).is_empty(),
            calls,
        }
    }

    fn writes(&self, summaries: &Summaries) -> BitSet {
        let params = self.f.params.iter().enumerate();
        let by_calls: Vec<ArrayId> = (self.calls.iter())
            .flat_map(|(function, dests, args)| written_arrays(*function, dests, args, summaries))
            .collect();
        params
            .filter(|(_, p)| match p {
                Dest::Array(a) => {
                    let written = self.written.as_ref();
                    by_calls.contains(a) || written.is_none_or(|w| w.contains(a))
                }
                Dest::Value(_) => false,
            })
            .map(|(n, _)| n)
            .collect()
    }

    fn may_stop(&self, summaries: &Summaries) -> bool {
        self.may_stop
            || (self.calls.iter())
                .any(|(function, ..)| summaries.get(function).is_none_or(|s| s.may_stop))
    }
}

/// The summary of every function of a program.
///
/// `writes` starts empty and grows to the least fixed point. `may_stop` starts
/// true and shrinks to the greatest one, so a function on a cycle of the call
/// graph keeps it: recursion might never end.
pub fn summarize(functions: &IndexMap<Name, Function>, arrays: &Arrays) -> Summaries {
    let bodies: Vec<Body> = functions.values().map(|f| Body::of(f, arrays)).collect();
    let mut summaries: Summaries = (functions.iter())
        .map(|(name, f)| {
            let summary = Summary {
                writes: BitSet::new(),
                may_stop: true,
                world_effects: f.world_effects,
            };
            (*name, summary)
        })
        .collect();
    let mut changed = true;
    while changed {
        changed = false;
        for body in &bodies {
            let new = body.writes(&summaries);
            let summary = summaries.get_mut(&body.f.name).expect("a summary");
            changed |= summary.writes != new;
            summary.writes = new;
        }
    }
    changed = true;
    while changed {
        changed = false;
        for body in &bodies {
            let new = body.may_stop(&summaries);
            let summary = summaries.get_mut(&body.f.name).expect("a summary");
            changed |= summary.may_stop != new;
            summary.may_stop = new;
        }
    }
    summaries
}
