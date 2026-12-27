//! Arrays that calls within a cycle of the call graph pass (STORAGE.md §3, M11).
//!
//! Every array has one static storage, so an array parameter that shares its argument's
//! is lost when the function is entered again with another array. Such a parameter gets a
//! storage of its own that is only in use at a call: the caller copies the argument into
//! it right before, and the function copies it into an array of its own, which call
//! planning saves like any other local array (CALLS.md §6).

use rustc_hash::FxHashSet;

use super::calls::{Copied, Place, copy, share_params};
use super::groups::Groups;
use crate::analysis::arrays::ArrayLiveness;
use crate::analysis::calls::CallGraph;
use crate::ir::*;

/// Gives the parameters that need it a storage of their own, and the others their
/// arguments'. Returns those that share. `written`: the array parameters that each
/// function may write.
pub(super) fn separate_params(
    program: &mut Program,
    groups: &mut Groups,
    written: &Copied,
) -> FxHashSet<Place> {
    let graph = CallGraph::new(program);
    let mut separate = FxHashSet::default();
    loop {
        let mut trial = Groups::default();
        let shared = share_params(program, &mut trial, &separate);
        let mut found = overwritten(program, &graph, written, &separate);
        // One that receives several arrays can share none of them.
        for (name, f) in &program.functions {
            if graph.recursive.contains(name) {
                let several = (0..f.params.len()).map(|n| (*name, n)).filter(|place| {
                    matches!(f.params[place.1], Dest::Array(_))
                        && !shared.contains(place)
                        && !separate.contains(place)
                });
                found.extend(several);
            }
        }
        if found.is_empty() {
            *groups = trial;
            return shared;
        }
        for place in found {
            if separate.insert(place) {
                keep_own(program, &graph, place, written);
            }
        }
    }
}

/// The array parameters of `f` that a caller reads after a call.
pub(super) fn read_back(f: &Function, written: &Copied) -> Vec<ArrayId> {
    let params = f.params.iter().enumerate();
    let of = params.filter_map(|(n, p)| match p {
        Dest::Array(a) if written.contains(&(f.name, n)) => Some(*a),
        _ => None,
    });
    of.collect()
}

/// The parameters that may not share the storage of their arguments, since those are
/// local to a function of the cycle, and one of the two is used after a call that enters
/// the function again.
fn overwritten(
    program: &Program,
    graph: &CallGraph,
    written: &Copied,
    separate: &FxHashSet<Place>,
) -> Vec<Place> {
    let cycles = || (program.functions.values()).filter(|f| graph.recursive.contains(&f.name));
    // Those that receive an array of the cycle itself, by themselves or from another.
    let mut local: FxHashSet<Place> = FxHashSet::default();
    let mut found = Vec::new();
    let mut changed = true;
    while changed {
        changed = false;
        for f in cycles() {
            for i in f.instrs() {
                let Instr::Call { function, args, .. } = i else {
                    continue;
                };
                if !graph.is_same_cycle(f.name, *function) {
                    continue;
                }
                for (n, a) in args.iter().enumerate() {
                    let Arg::Array(a) = a else { continue };
                    let own = f.params.iter().position(|p| *p == Dest::Array(*a));
                    let is_local = own.is_none_or(|k| local.contains(&(f.name, k)));
                    if is_local && !separate.contains(&(*function, n)) {
                        changed |= local.insert((*function, n));
                    }
                }
            }
        }
    }
    if local.is_empty() {
        return found;
    }
    for f in cycles() {
        let used = ArrayLiveness::new(f, &program.arrays, |_| true, &read_back(f, written));
        for (b, block) in f.each_block() {
            for (at, i) in block.instrs.iter().enumerate() {
                let Instr::Call { function, args, .. } = i else {
                    continue;
                };
                if !graph.is_same_cycle(f.name, *function) {
                    continue;
                }
                for a in used.after(b, at) {
                    let own = f.params.iter().position(|p| *p == Dest::Array(a));
                    if let Some(k) = own {
                        found.extend(Some((f.name, k)).filter(|p| local.contains(p)));
                        continue;
                    }
                    let given = args.iter().enumerate();
                    let given = given.filter(|(_, x)| **x == Arg::Array(a));
                    found.extend(
                        given
                            .map(|(n, _)| (*function, n))
                            .filter(|p| local.contains(p)),
                    );
                }
            }
        }
    }
    found.sort_unstable();
    found.dedup();
    found
}

/// Has a function work on an array of its own in the place of a parameter that has a
/// storage of its own, if it needs the parameter after it is entered again.
fn keep_own(program: &mut Program, graph: &CallGraph, (name, n): Place, written: &Copied) {
    let f = &program.functions[&name];
    let Dest::Array(param) = f.params[n] else {
        unreachable!("an array parameter");
    };
    let used = ArrayLiveness::new(f, &program.arrays, |a| a == param, &read_back(f, written));
    let is_needed = f.each_block().any(|(b, block)| {
        (block.instrs.iter().enumerate()).any(|(at, i)| match i {
            Instr::Call { function, args, .. } if graph.is_same_cycle(name, *function) => {
                let mut others = args.iter().enumerate();
                let is_moved =
                    others.any(|(k, a)| *a == Arg::Array(param) && (*function, k) != (name, n));
                is_moved || used.after(b, at).next().is_some()
            }
            _ => false,
        })
    });
    if !is_needed {
        return;
    }
    let array = program.arrays[param].clone();
    let own = program.arrays.add(array);
    let f = &mut program.functions[&name];
    f.rename_array(param, own);
    if written.contains(&(name, n)) {
        for k in 0..f.order.len() {
            let b = f.order[k];
            if let Terminator::Return(_) = f[b].terminator {
                f[b].instrs.push(copy(param, own));
            }
        }
    }
    let entry = f.entry();
    if f.each_block()
        .any(|(_, b)| b.successors().any(|s| s == entry))
    {
        let first = f.add_block(Block {
            instrs: vec![copy(own, param)],
            terminator: Terminator::Jump(Edge {
                target: entry,
                args: Vec::new(),
            }),
            ..Block::default()
        });
        f.order.insert(0, first);
    } else {
        f[entry].instrs.insert(0, copy(own, param));
    }
}
