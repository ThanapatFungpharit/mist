//! What range analysis changes (OPTIMIZE.md §7, O10, O20).

use super::Context;
use crate::analysis::fold::number_of;
use crate::analysis::ranges::{Passed, Ranges, passed};
use crate::ir::*;

/// Stores each value's range on it, marks `elem` instructions whose indices
/// are proven in range as unchecked, and drops the sides of a `check` that are
/// proven (O20).
pub fn range_analysis(f: &mut Function, context: &Context) -> bool {
    let ranges = Ranges::new(f, context.arrays);
    let mut changed = false;
    for (v, r) in ranges.found() {
        if f[v].range != Some(r) {
            f[v].range = Some(r);
            changed = true;
        }
    }
    for b in &ranges.dom.rpo {
        let mut instrs = std::mem::take(&mut f[*b].instrs);
        let mut is_needed = vec![true; instrs.len()];
        // The checks of the block that ran already.
        let mut ran: Vec<Passed> = Vec::new();
        for n in 0..instrs.len() {
            changed |= simplify(&mut instrs, n, *b, &ranges, &ran, context);
            is_needed[n] = !matches!(
                instrs[n],
                Instr::Check {
                    low: false,
                    high: false,
                    ..
                }
            );
            if is_needed[n] {
                ran.extend(passed(&instrs[n], context.arrays));
            }
        }
        let mut is_needed = is_needed.into_iter();
        instrs.retain(|_| is_needed.next().expect("one for each"));
        f[*b].instrs = instrs;
    }
    changed
}

/// Drops the bounds checks of instruction `n` of `b` that are proven.
fn simplify(
    instrs: &mut [Instr],
    n: usize,
    b: BlockId,
    ranges: &Ranges,
    ran: &[Passed],
    context: &Context,
) -> bool {
    let (before, after) = instrs.split_at_mut(n + 1);
    match &mut before[n] {
        Instr::Elem {
            array,
            indices,
            checked,
            is_unsafe,
            ..
        } if *checked || *is_unsafe => {
            let dims = &context.arrays[*array].dims;
            let is_proven = (indices.iter().zip(dims))
                .all(|(x, size)| ranges.sides(*x, *size, b, ran) == (true, true));
            if is_proven {
                (*checked, *is_unsafe) = (false, false);
            }
            is_proven
        }
        // One that always stops the program keeps its failing side.
        Instr::Check { index, size, .. }
            if number_of(*index).is_some_and(|x| !(-1.0 < x && x < *size as f64)) =>
        {
            false
        }
        Instr::Check {
            index,
            size,
            low,
            high,
        } => {
            let mut proven = ranges.sides(*index, *size, b, ran);
            if proven != (true, true) && !after.is_empty() {
                let mut later = ran.to_vec();
                later.extend(checked_next(after, *index, context.arrays));
                let ahead = ranges.sides(*index, *size, b, &later);
                proven = (proven.0 || ahead.0, proven.1 || ahead.1);
            }
            let before = (*low, *high);
            *low &= !proven.0;
            *high &= !proven.1;
            (*low, *high) != before
        }
        _ => false,
    }
}

/// The other indices checked from the start of `instrs`, before anything that
/// shows whether the program already stopped: a check that one of them implies
/// needn't run first.
fn checked_next(instrs: &[Instr], index: Operand, arrays: &Arrays) -> Vec<Passed> {
    (instrs.iter())
        .take_while(|i| is_unseen(i))
        .filter(|i| matches!(i, Instr::Check { index: other, .. } if *other != index))
        .flat_map(|i| passed(i, arrays))
        .collect()
}

/// Whether stopping the program before `i` or after it looks the same: it
/// computes, or reads, without a trap past an array's end. A constant string's
/// character has a range, which holds only in range.
fn is_unseen(i: &Instr) -> bool {
    match i {
        Instr::Op { .. }
        | Instr::Copy { .. }
        | Instr::Load { .. }
        | Instr::Key { .. }
        | Instr::Address { .. }
        | Instr::Slot { .. }
        | Instr::Check { .. }
        | Instr::Bank { .. }
        | Instr::TableName { .. } => true,
        Instr::Mindustry { effect, .. } => *effect == Effect::Pure,
        _ => false,
    }
}
