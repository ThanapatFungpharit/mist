//! What range analysis changes (OPTIMIZE.md §7, O10, O20).

use super::Context;
use crate::analysis::fold::number_of;
use crate::analysis::ranges::{Passed, Ranges, passed};
use crate::analysis::residues::Residues;
use crate::ir::*;
use crate::mlog::{Cmp, OpKind};

/// Stores each value's range on it, marks `elem` instructions whose indices
/// are proven in range as unchecked, drops the sides of a `check` that are
/// proven (O20), and settles the operations and branches whose outcome the
/// ranges give (O22).
pub fn range_analysis(f: &mut Function, context: &Context) -> bool {
    let ranges = Ranges::new(f, context.arrays);
    let mut changed = false;
    let mut is_cut = false;
    for (v, r) in ranges.found() {
        if f[v].range != Some(r) {
            f[v].range = Some(r);
            changed = true;
        }
    }
    let facts = Facts {
        residues: Residues::new(f),
        ranges,
    };
    let ranges = &facts.ranges;
    for b in &ranges.dom.rpo {
        let mut instrs = std::mem::take(&mut f[*b].instrs);
        let mut is_needed = vec![true; instrs.len()];
        // The checks of the block that ran already.
        let mut ran: Vec<Passed> = Vec::new();
        for n in 0..instrs.len() {
            changed |= simplify(&mut instrs, n, *b, ranges, &ran, context);
            if let Instr::Op { dest, kind, args } = &instrs[n]
                && let Some(src) = facts.settled(*kind, args, *b, &ran)
            {
                instrs[n] = Instr::Copy { dest: *dest, src };
                changed = true;
            }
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
        let edge = match &f[*b].terminator {
            Terminator::Branch {
                cmp,
                left,
                right,
                then,
                otherwise,
            } => facts
                .compare(*cmp, *left, *right, *b, &ran)
                .map(|holds| if holds { then } else { otherwise }),
            _ => None,
        };
        if let Some(edge) = edge.cloned() {
            f[*b].terminator = Terminator::Jump(edge);
            is_cut = true;
        }
    }
    if is_cut {
        f.reorder();
    }
    changed || is_cut
}

/// What is known of a function's values.
struct Facts {
    ranges: Ranges,
    residues: Residues,
}

impl Facts {
    /// Whether `x cmp y` in `b`, if known.
    fn compare(
        &self,
        cmp: Cmp,
        x: Operand,
        y: Operand,
        b: BlockId,
        ran: &[Passed],
    ) -> Option<bool> {
        self.ranges.compare(cmp, x, y, b, ran).or_else(|| {
            let (x, y) = (self.residues.of(x)?, self.residues.of(y)?);
            let is_equality = matches!(cmp, Cmp::Equal | Cmp::NotEqual);
            (is_equality && x.is_apart(y)).then_some(cmp == Cmp::NotEqual)
        })
    }

    /// What an operation in `b` gives, if the ranges of its operands settle it: an
    /// operand, or a constant (O22).
    fn settled(
        &self,
        kind: OpKind,
        args: &[Operand],
        b: BlockId,
        ran: &[Passed],
    ) -> Option<Operand> {
        if let (Some(cmp), [x, y]) = (kind.cmp(), args) {
            let holds = self.compare(cmp, *x, *y, b, ran)?;
            return Some(Const::Bool(holds).into());
        }
        let x = args[0];
        // With a range, neither is `null`.
        let r = self.ranges.at(x, b)?;
        // What is left when it is divided by a constant, or its last bits. A
        // remainder has the dividend's sign.
        let rest = |d: f64| self.residues.of(x)?.modulo(d as i128).map(Operand::number);
        let by = args.get(1).and_then(|y| Some((*y, self.ranges.at(*y, b)?)));
        match (kind, by) {
            (OpKind::Floor | OpKind::Ceil | OpKind::Round, _) if r.integer => Some(x),
            (OpKind::Abs, _) if r.lo >= 0.0 => Some(x),
            (OpKind::Mod, Some((_, m))) if r.magnitude() < m.least_magnitude() => Some(x),
            (OpKind::Mod, Some((_, m))) if m.integer && m.lo == m.hi && r.lo >= 0.0 => rest(m.lo),
            (OpKind::IDiv, Some((_, d))) if r.lo >= 0.0 && r.hi < d.lo => Some(Operand::number(0)),
            (OpKind::Min, Some((y, s))) | (OpKind::Max, Some((y, s))) => {
                let is_min = kind == OpKind::Min;
                if r.hi <= s.lo {
                    Some(if is_min { x } else { y })
                } else {
                    (s.hi <= r.lo).then_some(if is_min { y } else { x })
                }
            }
            // All the bits it can have are in the mask.
            (OpKind::BitAnd, Some((_, mask))) => {
                let ones = mask.lo as i64;
                let is_mask = mask.lo == mask.hi && ones > 0 && (ones & (ones + 1)) == 0;
                if !is_mask {
                    None
                } else if r.integer && r.lo >= 0.0 && r.hi <= mask.lo {
                    Some(x)
                } else {
                    rest(mask.lo + 1.0)
                }
            }
            _ => None,
        }
    }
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
