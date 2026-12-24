//! Accesses that get a jump table of their own, the array staying where it is
//! found by name.

use rustc_hash::FxHashSet;

use super::arrays::is_computed_in;
use super::site::{REGION_MAX, Site, Uses, can_branch, split};
use super::{DISPATCH, INDEX_KEYED};
use crate::analysis::calls::CallGraph;
use crate::analysis::ranges::{Ranges, integral_values, passed};
use crate::analysis::weights::block_weights;
use crate::ir::*;

/// The largest array an access of which gets a jump table of its own.
const TABLE_MAX: u64 = 256;
/// The fewest steps an execution such a table must save.
const GAIN_MIN: f64 = 1.0;

/// An access that may get a jump table.
struct Table {
    /// The number of its function, the entry function's being the last.
    function: usize,
    site: Site,
    /// The steps a run it is expected to save.
    gain: f64,
    growth: usize,
}

/// Gives the accesses to arrays by name a jump table each where that runs fewer
/// steps, those that save the most for their lines first, while the copies add
/// at most `room` instructions (STORAGE.md M10). With `branching`, an arm may
/// end with the block's branch. Returns how many got one.
pub(in crate::storage) fn split_accesses(
    program: &mut Program,
    mut room: usize,
    branching: bool,
) -> usize {
    let recursive = CallGraph::new(program).recursive;
    let main = program.functions.len();
    let mut found: Vec<Table> = (program.each_function().enumerate())
        .filter(|(n, f)| *n == main || !recursive.contains(&f.name))
        .flat_map(|(n, f)| tables(n, f, &program.arrays, branching))
        .collect();
    let rate = |t: &Table| t.gain / t.growth as f64;
    found.sort_by(|a, b| rate(b).total_cmp(&rate(a)));
    found.retain(|t| {
        let fits = t.growth <= room;
        if fits {
            room -= t.growth;
        }
        fits
    });
    // The last of a block first: the others' numbers stay right.
    found.sort_by_key(|t| std::cmp::Reverse(t.site.start));
    let count = found.len();
    for Table {
        function, mut site, ..
    } in found
    {
        let f = match program.functions.get_index_mut(function) {
            Some((_, f)) => f,
            None => &mut program.main,
        };
        // An access split before this one may have renamed its index, which it
        // passes on as a parameter.
        let Instr::Elem { indices, .. } = &f[site.block].instrs[site.start] else {
            unreachable!("an access");
        };
        site.index = indices[0].value().expect("a run-time index");
        program.branched += usize::from(site.branches);
        split(f, site);
    }
    count
}

/// Where the instructions each arm copies for the access that is instruction
/// `at` of `b` end, as for a small array's, whatever is known of the index;
/// `None` where the element leaves the block, or another run-time index is used
/// on the way.
fn region(f: &Function, b: BlockId, at: usize, index: Operand, uses: &Uses) -> Option<usize> {
    let block = &f[b];
    let (mut end, mut k) = (at + 1, at);
    while k < end {
        match &block.instrs[k] {
            Instr::Call { .. } | Instr::CopyArray { .. } => return None,
            Instr::Elem { dest, indices, .. } => {
                if indices.iter().any(|x| x.value().is_some()) && indices[..] != [index] {
                    return None;
                }
                for (used_in, n) in uses.of(*dest) {
                    if *used_in != b || *n >= block.instrs.len() {
                        return None;
                    }
                    end = end.max(n + 1);
                }
            }
            Instr::Load { dest, .. } => {
                if let Some(n) = uses.only(*dest, b, block)
                    && n < at + REGION_MAX
                    && !matches!(
                        block.instrs[n],
                        Instr::Call { .. } | Instr::CopyArray { .. } | Instr::Elem { .. }
                    )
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
    Some(end)
}

/// The accesses of `f` at a run-time index that a jump table would run in fewer
/// steps than a `lookup`, a `sensor` and the bounds checks.
fn tables(function: usize, f: &Function, arrays: &Arrays, branching: bool) -> Vec<Table> {
    let written: FxHashSet<ValueId> = (f.instrs())
        .filter_map(|i| match i {
            Instr::Store { elem, .. } => Some(*elem),
            _ => None,
        })
        .collect();
    // A constant string is better for an array nothing writes (§5.8).
    let changing: FxHashSet<ArrayId> = (f.instrs())
        .filter_map(|i| match i {
            Instr::Elem {
                dest,
                array,
                indices,
                ..
            } if written.contains(dest) && indices.iter().any(|x| x.value().is_some()) => {
                Some(*array)
            }
            _ => None,
        })
        .collect();
    if changing.is_empty() {
        return Vec::new();
    }
    let uses = Uses::new(f);
    let weights = block_weights(f);
    let ranges = Ranges::new(f, arrays);
    let integral = integral_values(f);
    let mut found = Vec::new();
    for b in &ranges.dom.rpo {
        let block = &f[*b];
        let mut checked = Vec::new();
        let mut covered = 0;
        for (at, i) in block.instrs.iter().enumerate() {
            let before = checked.len();
            checked.extend(passed(i, arrays));
            let Instr::Elem { array, indices, .. } = i else {
                continue;
            };
            let [Operand::Value(x)] = indices[..] else {
                continue;
            };
            let size = arrays[*array].size();
            if at < covered || !changing.contains(array) || !(2..=TABLE_MAX).contains(&size) {
                continue;
            }
            let Some(end) = region(f, *b, at, x.into(), &uses) else {
                continue;
            };
            let branches = branching && can_branch(f, *b, at, end, &uses);
            let end = if branches { block.instrs.len() } else { end };
            let copied = &block.instrs[at..end];
            // The elements at the same index: one arm finds them all.
            let mut refs = FxHashSet::default();
            let mut own = FxHashSet::default();
            let mut is_checked = false;
            for i in copied {
                if let Instr::Elem {
                    dest,
                    array,
                    indices,
                    checked,
                    ..
                } = i
                    && indices[..] == [x.into()]
                {
                    refs.insert(*dest);
                    own.insert(*array);
                    is_checked |= *checked;
                }
            }
            if own.iter().any(|a| arrays[*a].size() != size) {
                continue;
            }
            let mut gain = INDEX_KEYED * own.len() as f64 - DISPATCH;
            if is_checked {
                let (low, high) = ranges.sides(x.into(), size, *b, &checked[..before]);
                gain += f64::from(u8::from(!low) + u8::from(!high));
            }
            let (mut first, mut last) = (0, size as i64 - 1);
            if let Some(r) = ranges.at(x.into(), *b).filter(|r| r.integer) {
                first = first.max(r.lo as i64);
                last = last.min(r.hi as i64);
            }
            if first > last {
                continue;
            }
            if !integral[x.index()] {
                gain -= 1.0;
            }
            // The tests need an arm for an index the range of the value doesn't
            // rule out, even one proven in range some other way, or promised to
            // be (S20). It costs no step.
            let is_inside = |r: Range| r.integer && r.lo >= first as f64 && r.hi <= last as f64;
            let site = Site {
                block: *b,
                start: at,
                end,
                index: x,
                first,
                last,
                stops: !f[x].range.is_some_and(is_inside),
                branches,
            };
            let mut kept = usize::from(branches);
            for i in copied {
                match i {
                    Instr::Elem { .. } => {}
                    // Unless copied, for the code after the arms.
                    Instr::Load { dest, elem }
                        if refs.contains(elem) && !uses.outlives(*dest, &site) =>
                    {
                        gain += 1.0;
                    }
                    // The operation writes the variable itself.
                    Instr::Store { elem, value }
                        if refs.contains(elem) && is_computed_in(*value, copied) =>
                    {
                        gain += 1.0;
                    }
                    _ => kept += 1,
                }
            }
            covered = end;
            if gain >= GAIN_MIN {
                found.push(Table {
                    function,
                    site,
                    gain: gain * weights[b.index()],
                    growth: (last - first + 1) as usize * (kept + 1),
                });
            }
        }
    }
    found
}
