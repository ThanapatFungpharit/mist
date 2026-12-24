//! Small arrays split whole, whose elements become variables.

use indexmap::IndexSet;
use rustc_hash::{FxHashMap, FxHashSet};

use super::site::{REGION_MAX, SIZE_MAX, Site, Uses, can_branch, split};
use super::{DISPATCH, INDEX_KEYED};
use crate::analysis::calls::CallGraph;
use crate::analysis::weights::block_weights;
use crate::ir::*;

/// The most IR instructions the copies add to a program.
const GROWTH_MAX: i64 = 400;
/// Steps to find an element at run time in a memory block, at base 0.
const INDEX_MEMORY: f64 = 0.0;

/// Splits the accesses to every small array where that is expected to run fewer
/// instructions, by the weights storage selection compares strategies with
/// (STORAGE.md M6). `has_memory`: whether a memory block is given, which the
/// array could use instead. `branching`: whether an arm may end with the
/// block's branch. Returns the accesses split.
pub(in crate::storage) fn split_arrays(
    program: &mut Program,
    has_memory: bool,
    branching: bool,
) -> usize {
    let recursive = CallGraph::new(program).recursive;
    let index_cost = if has_memory {
        INDEX_MEMORY
    } else {
        INDEX_KEYED
    };
    let mut room = GROWTH_MAX;
    let (mut count, mut branched) = (0, 0);
    let functions = program.functions.len();
    for n in 0..=functions {
        let elsewhere: FxHashSet<ArrayId> = (program.each_function().enumerate())
            .filter(|(k, _)| *k != n)
            .flat_map(|(_, f)| f.instrs().filter_map(elem_array))
            .collect();
        let f = match program.functions.get_index_mut(n) {
            // Its variables are saved at each call.
            Some((name, _)) if recursive.contains(name) => continue,
            Some((_, f)) => f,
            None => &mut program.main,
        };
        for a in candidates(f, &program.arrays, &elsewhere) {
            let size = program.arrays[a].size();
            let Some((steps, growth)) = gain(f, a, size, index_cost, branching) else {
                continue;
            };
            if steps <= 0.0 || growth > room {
                continue;
            }
            room -= growth;
            while let Some(site) = next(f, a, size, branching) {
                branched += usize::from(site.branches);
                split(f, site);
                count += 1;
            }
        }
    }
    program.branched += branched;
    count
}

fn elem_array(i: &Instr) -> Option<ArrayId> {
    match i {
        Instr::Elem { array, .. } => Some(*array),
        _ => None,
    }
}

/// The arrays of `f` that only its `elem` instructions touch, that a run-time
/// index selects from and that are small enough.
fn candidates(f: &Function, arrays: &Arrays, elsewhere: &FxHashSet<ArrayId>) -> Vec<ArrayId> {
    let mut shared: FxHashSet<ArrayId> = f.array_params().collect();
    let mut found = IndexSet::new();
    for (_, block) in f.each_block() {
        for i in &block.instrs {
            match i {
                Instr::Elem { array, indices, .. } => {
                    if matches!(indices[..], [Operand::Value(_)])
                        && (2..=SIZE_MAX).contains(&arrays[*array].size())
                    {
                        found.insert(*array);
                    }
                }
                _ => i.for_each_array(|a| {
                    shared.insert(a);
                }),
            }
        }
        shared.extend(block.terminator.arrays());
    }
    let is_own = |a: &ArrayId| !shared.contains(a) && !elsewhere.contains(a);
    found.into_iter().filter(is_own).collect()
}

/// What to copy for instruction `at` of `b`, an `elem` of an array of `size`:
/// up to the last use of every element selected there, and the one instruction
/// that takes a loaded value, so it needs no copy of its own.
fn site(
    f: &Function,
    b: BlockId,
    at: usize,
    size: u64,
    uses: &Uses,
    branching: bool,
) -> Option<Site> {
    let block = &f[b];
    let Instr::Elem {
        indices,
        checked: false,
        ..
    } = &block.instrs[at]
    else {
        return None;
    };
    let [Operand::Value(index)] = indices[..] else {
        return None;
    };
    let r = f[index].range.filter(|r| r.integer && r.lo >= 0.0)?;
    let (mut end, mut k) = (at + 1, at);
    while k < end {
        match &block.instrs[k] {
            Instr::Elem { dest, .. } => {
                for (used_in, n) in uses.of(*dest) {
                    if *used_in != b || *n >= block.instrs.len() {
                        return None;
                    }
                    end = end.max(n + 1);
                }
            }
            Instr::Load { dest, .. } => {
                // An instruction that takes the loaded value reads the
                // variable.
                if let Some(n) = uses.only(*dest, b, block)
                    && !matches!(block.instrs[n], Instr::Call { .. })
                    && n < at + REGION_MAX
                {
                    end = end.max(n + 1);
                }
            }
            _ => {}
        }
        k += 1;
        if end - at > REGION_MAX {
            return None;
        }
    }
    let branches = branching && can_branch(f, b, at, end, uses);
    Some(Site {
        block: b,
        start: at,
        end: if branches { block.instrs.len() } else { end },
        index,
        first: r.lo as i64,
        // Unchecked: the index is proven below the size where it is used, even
        // if the value's own range, from where it is computed, reaches further.
        last: r.hi.min(size as f64 - 1.0) as i64,
        stops: false,
        branches,
    })
}

/// The index of `i`, if it selects an element of `a` at run time.
fn dynamic_index(i: &Instr, a: ArrayId) -> Option<ValueId> {
    match i {
        Instr::Elem { array, indices, .. } if *array == a => indices[0].value(),
        _ => None,
    }
}

/// The steps a run that splitting `a` is expected to save, and the instructions
/// it adds, or `None` if an access can't be split.
fn gain(
    f: &Function,
    a: ArrayId,
    size: u64,
    index_cost: f64,
    branching: bool,
) -> Option<(f64, i64)> {
    let weights = block_weights(f);
    let uses = Uses::new(f);
    // Whether each reference to an element is at a run-time index.
    let refs: FxHashMap<ValueId, bool> = (f.instrs())
        .filter_map(|i| match i {
            Instr::Elem { dest, array, .. } if *array == a => {
                Some((*dest, dynamic_index(i, a).is_some()))
            }
            _ => None,
        })
        .collect();
    let stores = f.instrs().filter_map(|i| match i {
        Instr::Store { elem, value } => Some((refs.get(elem)?, value)),
        _ => None,
    });
    let is_constant = |x: &Operand| matches!(x, Operand::Const(_) | Operand::Symbol(..));
    if stores.fold(true, |all, (is_dynamic, value)| {
        all && !is_dynamic && is_constant(value)
    }) {
        return None; // a constant string is better (§5.8)
    }
    let (mut steps, mut growth) = (0.0, 0);
    for (b, block) in f.each_block() {
        let weight = weights[b.index()];
        let mut covered = 0;
        for (k, i) in block.instrs.iter().enumerate() {
            // An access to memory or a key is an instruction; one to a variable
            // is often part of the operation beside it.
            match i {
                Instr::Load { elem, .. } if refs.contains_key(elem) => steps += weight,
                Instr::Store { elem, value } if refs.contains_key(elem) => {
                    steps += weight;
                    if !is_computed_in(*value, &block.instrs) {
                        steps -= weight;
                    }
                }
                _ => {}
            }
            if dynamic_index(i, a).is_none() {
                continue;
            }
            let site = site(f, b, k, size, &uses, branching)?;
            steps += weight * index_cost;
            if k < covered {
                continue;
            }
            steps -= weight * DISPATCH;
            covered = site.end;
            for i in &block.instrs[site.start..site.end] {
                if let Instr::Load { dest, .. } = i
                    && uses.outlives(*dest, &site)
                {
                    steps -= weight; // copied, for the code after the arms
                }
            }
            growth += (site.last - site.first) * (site.end - site.start + 2) as i64;
        }
    }
    Some((steps, growth))
}

/// Whether an operation of `instrs` computes `x`.
pub(super) fn is_computed_in(x: Operand, instrs: &[Instr]) -> bool {
    (instrs.iter()).any(|i| matches!(i, Instr::Op { dest, .. } if x == (*dest).into()))
}

/// The first access to `a` at a run-time index.
fn next(f: &Function, a: ArrayId, size: u64, branching: bool) -> Option<Site> {
    let (b, k) = f.each_block().find_map(|(b, block)| {
        let k = (block.instrs.iter()).position(|i| dynamic_index(i, a).is_some())?;
        Some((b, k))
    })?;
    let site = site(f, b, k, size, &Uses::new(f), branching);
    Some(site.expect("each access can be split, as `gain` found"))
}
