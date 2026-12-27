//! Calls, once arrays have places: whole arrays move only through layouts the
//! caller and the callee share, and `copy_array` (STORAGE.md §3, M2).

use indexmap::{IndexMap, IndexSet};
use rustc_hash::{FxHashMap, FxHashSet};

use super::groups::Groups;
use super::recursion::{read_back, separate_params};
use crate::analysis::arrays::ArrayLiveness;
use crate::analysis::calls::CallGraph;
use crate::analysis::summary::summarize;
use crate::intern::Name;
use crate::ir::*;

/// A parameter or a result: of which function, and its number.
pub(super) type Place = (Name, usize);
/// The array parameters that a function may write, so that a call copies them back.
pub(super) type Copied = FxHashSet<Place>;

pub(super) fn copy(dest: ArrayId, src: ArrayId) -> Instr {
    Instr::CopyArray {
        dest,
        dest_indices: Vec::new(),
        src,
        src_indices: Vec::new(),
        is_unsafe: false,
    }
}

/// Makes parameters and arguments share a layout where they can, and copies
/// arrays in and out where they can't.
pub(super) fn rewrite_calls(program: &mut Program, groups: &mut Groups) {
    let copied_out: Copied = (summarize(&program.functions, &program.arrays).iter())
        .flat_map(|(name, summary)| summary.writes.iter().map(|n| (*name, n)))
        .collect();
    let params: FxHashMap<Name, Vec<Dest>> = (program.functions.iter())
        .map(|(name, f)| (*name, f.params.clone()))
        .collect();
    let shared = separate_params(program, groups, &copied_out);
    let results = result_arrays(program);
    let mut transfers: FxHashSet<ArrayId> = results.values().flatten().copied().collect();
    for (name, f) in &program.functions {
        for (n, p) in f.params.iter().enumerate() {
            if let Dest::Array(p) = p
                && !shared.contains(&(*name, n))
            {
                transfers.insert(*p);
            }
        }
    }
    program.transfers = transfers;
    let arrays = std::mem::take(&mut program.arrays);
    for f in program.each_function_mut() {
        let used = ArrayLiveness::new(f, &arrays, |_| true, &read_back(f, &copied_out));
        for k in 0..f.order.len() {
            let b = f.order[k];
            let mut out = Vec::new();
            for (at, i) in std::mem::take(&mut f[b].instrs).into_iter().enumerate() {
                let Instr::Call {
                    dests,
                    function,
                    args,
                    ..
                } = &i
                else {
                    out.push(i);
                    continue;
                };
                let mut after = Vec::new();
                for (n, (a, p)) in args.iter().zip(&params[function]).enumerate() {
                    if let (Arg::Array(a), Dest::Array(p)) = (a, p)
                        && !shared.contains(&(*function, n))
                        && a != p
                    {
                        out.push(copy(*p, *a));
                        let mut read = used.after(b, at);
                        if copied_out.contains(&(*function, n)) && read.any(|x| x == *a) {
                            after.push(copy(*a, *p));
                        }
                    }
                }
                let given = dests.iter().filter_map(|d| match d {
                    Dest::Array(a) => Some(*a),
                    Dest::Value(_) => None,
                });
                for (d, result) in given.zip(&results[function]) {
                    if d != *result {
                        after.push(copy(d, *result));
                    }
                }
                out.push(i);
                out.append(&mut after);
            }
            f[b].instrs = out;
        }
    }
    program.arrays = arrays;
}

/// Each callee's parameter shares its argument's layout if it only ever
/// receives one array, and isn't one of those kept `separate`. Returns the parameters
/// that do.
pub(super) fn share_params(
    program: &Program,
    groups: &mut Groups,
    separate: &FxHashSet<Place>,
) -> FxHashSet<Place> {
    let mut received: IndexMap<Place, IndexSet<ArrayId>> = IndexMap::new();
    for i in program.each_function().flat_map(Function::instrs) {
        if let Instr::Call { function, args, .. } = i {
            for (n, a) in args.iter().enumerate() {
                if let Arg::Array(a) = a
                    && !separate.contains(&(*function, n))
                {
                    received.entry((*function, n)).or_default().insert(*a);
                }
            }
        }
    }
    // Arguments are compared by group, not by array: a function that passes
    // its own array parameter on passes the caller's array, once that parameter
    // shares the caller's layout. Sharing one parameter can let another share,
    // so this runs until nothing changes.
    let mut shared = FxHashSet::default();
    let mut changed = true;
    while changed {
        changed = false;
        for ((name, n), arrays) in &received {
            if shared.contains(&(*name, *n)) {
                continue;
            }
            let Dest::Array(param) = program.functions[name].params[*n] else {
                unreachable!("an array passed to a scalar parameter");
            };
            let own = groups.find(param);
            let roots: FxHashSet<ArrayId> = (arrays.iter())
                .map(|a| groups.find(*a))
                .filter(|root| *root != own)
                .collect();
            if roots.len() <= 1 {
                for a in arrays {
                    groups.union(param, *a);
                }
                shared.insert((*name, *n));
                changed = true;
            }
        }
    }
    shared
}

/// Whether `f` uses its local array `a` after a call that enters `f` again.
fn is_kept(f: &Function, arrays: &Arrays, graph: &CallGraph, a: ArrayId) -> bool {
    if !graph.recursive.contains(&f.name) {
        return false;
    }
    let used = ArrayLiveness::new(f, arrays, |x| x == a, &[]);
    f.each_block().any(|(b, block)| {
        (block.instrs.iter().enumerate()).any(|(at, i)| {
            matches!(i, Instr::Call { function, .. } if graph.is_same_cycle(f.name, *function))
                && used.after(b, at).next().is_some()
        })
    })
}

/// The array that holds each array result of each function (§3), in order: the
/// one it always returns, or a new one that every `return` copies to. It is a new one
/// too if the function needs its array after a call that enters it again: call planning
/// gives that back its elements before the caller reads the result.
fn result_arrays(program: &mut Program) -> FxHashMap<Name, Vec<ArrayId>> {
    let graph = CallGraph::new(program);
    let mut results = FxHashMap::default();
    for (name, f) in &mut program.functions {
        let params: Vec<ArrayId> = f.array_params().collect();
        let mut own = Vec::new();
        for (n, shape) in f.results.clone().into_iter().enumerate() {
            let Shape::Array(shape) = shape else {
                continue;
            };
            let returned: Vec<(BlockId, ArrayId)> = (f.each_block())
                .filter_map(|(b, block)| match &block.terminator {
                    Terminator::Return(values) => match values[n] {
                        Arg::Array(a) => Some((b, a)),
                        Arg::Scalar(_) => unreachable!("a scalar returned as an array"),
                    },
                    _ => None,
                })
                .collect();
            if let Some((_, first)) = returned.first()
                && returned.iter().all(|(_, a)| a == first)
                && (params.contains(first) || !is_kept(f, &program.arrays, &graph, *first))
            {
                own.push(*first);
                continue;
            }
            let result = program.arrays.add(Array {
                element: shape.element,
                dims: shape.dims,
                hint: Name::new(format!("{name}.result")),
                layout: None,
            });
            own.push(result);
            for (b, a) in returned {
                let block = &mut f[b];
                block.instrs.push(Instr::CopyArray {
                    dest: result,
                    dest_indices: Vec::new(),
                    src: a,
                    src_indices: Vec::new(),
                    is_unsafe: false,
                });
                if let Terminator::Return(values) = &mut block.terminator {
                    values[n] = Arg::Array(result);
                }
            }
        }
        results.insert(*name, own);
    }
    results
}
