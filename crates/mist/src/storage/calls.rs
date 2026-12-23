//! Calls, once arrays have places: whole arrays move only through layouts the
//! caller and the callee share, and `copy_array` (STORAGE.md §3, M2).

use indexmap::{IndexMap, IndexSet};
use rustc_hash::{FxHashMap, FxHashSet};

use super::StorageError;
use super::groups::Groups;
use crate::analysis::calls::CallGraph;
use crate::analysis::summary::summarize;
use crate::intern::Name;
use crate::ir::*;

/// A parameter or a result: of which function, and its number.
type Place = (Name, usize);

/// Makes parameters and arguments share a layout where they can, and copies
/// arrays in and out where they can't.
pub(super) fn rewrite_calls(
    program: &mut Program,
    groups: &mut Groups,
) -> Result<(), StorageError> {
    let shared = share_params(program, groups)?;
    let results = result_arrays(program);
    let copied_out: FxHashSet<Place> = (summarize(&program.functions, &program.arrays).iter())
        .flat_map(|(name, summary)| summary.writes.iter().map(|n| (*name, n)))
        .collect();
    let params: FxHashMap<Name, Vec<Dest>> = (program.functions.iter())
        .map(|(name, f)| (*name, f.params.clone()))
        .collect();
    let copy = |dest, src| Instr::CopyArray {
        dest,
        dest_indices: Vec::new(),
        src,
        src_indices: Vec::new(),
        is_unsafe: false,
    };
    for f in program.each_function_mut() {
        for k in 0..f.order.len() {
            let b = f.order[k];
            let mut out = Vec::new();
            for i in std::mem::take(&mut f[b].instrs) {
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
                    {
                        out.push(copy(*p, *a));
                        if copied_out.contains(&(*function, n)) {
                            after.push(copy(*a, *p));
                        }
                    }
                }
                let given = dests.iter().filter_map(|d| match d {
                    Dest::Array(a) => Some(*a),
                    Dest::Value(_) => None,
                });
                for (d, result) in given.zip(&results[function]) {
                    after.push(copy(d, *result));
                }
                out.push(i);
                out.append(&mut after);
            }
            f[b].instrs = out;
        }
    }
    Ok(())
}

/// Each callee's parameter shares its argument's layout if it only ever
/// receives one array. Returns the parameters that do.
fn share_params(program: &Program, groups: &mut Groups) -> Result<FxHashSet<Place>, StorageError> {
    let mut received: IndexMap<Place, IndexSet<ArrayId>> = IndexMap::new();
    for i in program.each_function().flat_map(Function::instrs) {
        if let Instr::Call { function, args, .. } = i {
            for (n, a) in args.iter().enumerate() {
                if let Arg::Array(a) = a {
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
    let recursive = CallGraph::new(program).recursive;
    for (name, n) in received.keys() {
        if !shared.contains(&(*name, *n)) && recursive.contains(name) {
            // A copy into the parameter would overwrite it for the calls still
            // active (§3).
            return Err(StorageError(format!(
                "function '{name}' is recursive and is passed different arrays as one \
                 parameter, which isn't supported: each call would need the array copied in \
                 and saved for the calls still active"
            )));
        }
    }
    Ok(shared)
}

/// The array that holds each array result of each function (§3), in order: the
/// one it always returns, or a new one that every `return` copies to.
fn result_arrays(program: &mut Program) -> FxHashMap<Name, Vec<ArrayId>> {
    let mut results = FxHashMap::default();
    for (name, f) in &mut program.functions {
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
