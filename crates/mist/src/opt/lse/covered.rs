//! Stores to an array that a loop then writes whole.
//!
//! A store is dead when, on every path from it, every element of the array is
//! written before any is read. What writes them all is a *covering loop*: its
//! counter `i` runs from 0 by 1 while `i < n`, `n` being the array's one
//! dimension; it stores `a[i]` in a block that every iteration passes; it
//! leaves only from its header; and nothing in it reads `a`. A backward data
//! flow finds the stores from which every path reaches such a loop's entry, or
//! the function's end, before a read of `a`. Only arrays of the function's own
//! are handled (not parameters, passed, copied from or returned), so at the end
//! they are gone: the next run of the program initializes them again.

use rustc_hash::{FxHashMap, FxHashSet};

use super::elements::{Index, Usage};
use crate::analysis::dominators::{Dominators, Loop, loops};
use crate::analysis::fold::number_of;
use crate::bits::BitSet;
use crate::ir::*;
use crate::mlog::{Cmp, OpKind};

/// Removes stores after which every element is written before any is read.
pub fn overwritten_arrays(f: &mut Function, arrays: &Arrays) -> bool {
    let usage = Usage::of(f);
    let mut candidates: BitSet = (f.instrs())
        .filter_map(|i| match i {
            Instr::Store { elem, .. } => usage.array_of.get(elem).map(|a| a.index()),
            _ => None,
        })
        .collect();
    candidates.subtract(&usage.escaping);
    if candidates.is_empty() {
        return false;
    }
    let dom = Dominators::new(f);
    let covering: FxHashMap<BlockId, (Loop, BitSet)> = (loops(f, &dom).into_iter())
        .filter_map(|l| {
            let mut covered = covered(f, arrays, &dom, &l, &usage)?;
            covered.intersect_with(&candidates);
            Some((l.header, (l, covered)))
        })
        .collect();

    // The arrays overwritten from the start of each block on. At first all are:
    // a cycle with no read keeps the fact.
    let mut before = vec![candidates.clone(); f.block_count()];
    let after = |before: &[BitSet], b: BlockId, block: &Block| {
        // Where the function ends, its own arrays are gone: a run of the
        // program starts with their initialization again.
        let mut fact = candidates.clone();
        for s in block.successors() {
            let mut on_edge = before[s.index()].clone();
            if let Some((l, covered)) = covering.get(&s)
                && !l.contains(b)
            {
                on_edge.union_with(covered);
            }
            fact.intersect_with(&on_edge);
        }
        fact
    };
    // Goes back over an instruction. Whether it is a dead store.
    let back = |fact: &mut BitSet, i: &Instr| match i {
        Instr::Load { elem, .. } => {
            if let Some(a) = usage.array_of.get(elem) {
                fact.remove(a.index());
            }
            false
        }
        Instr::CopyArray {
            dest, dest_indices, ..
        } => {
            // The whole array, overwritten.
            if dest_indices.is_empty() && candidates.contains(dest.index()) {
                fact.insert(dest.index());
            }
            false
        }
        Instr::Store { elem, .. } => {
            (usage.array_of.get(elem)).is_some_and(|a| fact.contains(a.index()))
        }
        _ => false,
    };
    let mut changed = true;
    while changed {
        changed = false;
        for b in dom.rpo.iter().rev() {
            let mut fact = after(&before, *b, &f[*b]);
            for i in f[*b].instrs.iter().rev() {
                back(&mut fact, i);
            }
            if fact != before[b.index()] {
                before[b.index()] = fact;
                changed = true;
            }
        }
    }
    let mut removed = false;
    for b in &dom.rpo {
        let mut fact = after(&before, *b, &f[*b]);
        let mut is_dead: Vec<bool> = (f[*b].instrs.iter().rev())
            .map(|i| back(&mut fact, i))
            .collect();
        removed |= is_dead.contains(&true);
        f[*b]
            .instrs
            .retain(|_| !is_dead.pop().expect("one for each"));
    }
    removed
}

/// The arrays whose every element `l` writes, if it is a covering loop.
fn covered(
    f: &Function,
    arrays: &Arrays,
    dom: &Dominators,
    l: &Loop,
    usage: &Usage,
) -> Option<BitSet> {
    let header = &f[l.header];
    let Terminator::Branch {
        cmp,
        left,
        right,
        then,
        otherwise,
    } = &header.terminator
    else {
        return None;
    };
    let leaves = |b: BlockId| f[b].successors().any(|s| !l.contains(s));
    if !l.contains(then.target)
        || l.contains(otherwise.target)
        || l.blocks().any(|b| b != l.header && leaves(b))
    {
        return None;
    }
    let ([latch], pre) = (&l.latches[..], l.preheader(f, dom)?) else {
        return None;
    };
    let (Terminator::Jump(enter), Terminator::Jump(back)) =
        (&f[pre].terminator, &f[*latch].terminator)
    else {
        return None;
    };

    // The counter: 0 on entry, i + 1 on the back edge, tested i < n.
    let Some(Index::Constant(n)) = Index::of(*right) else {
        return None;
    };
    let size = match cmp {
        Cmp::LessThan => n,
        Cmp::LessThanEq => n + 1,
        _ => return None,
    };
    let counter = left.value()?;
    let k = header.params.iter().position(|p| *p == counter)?;
    let instrs = || {
        l.blocks()
            .flat_map(|b| f[b].instrs.iter().map(move |i| (b, i)))
    };
    let is_step = |i: &Instr| match i {
        Instr::Op {
            dest,
            kind: OpKind::Add,
            args,
        } if back.args[k] == Operand::Value(*dest) => match args[..] {
            [Operand::Value(v), by] | [by, Operand::Value(v)] => {
                v == counter && number_of(by) == Some(1.0)
            }
            _ => false,
        },
        _ => false,
    };
    if Index::of(enter.args[k]) != Some(Index::Constant(0)) || !instrs().any(|(_, i)| is_step(i)) {
        return None;
    }

    let current: FxHashSet<ValueId> = instrs()
        .filter_map(|(_, i)| match i {
            Instr::Elem { dest, indices, .. } if indices[..] == [counter.into()] => Some(*dest),
            _ => None,
        })
        .collect();
    let is_covered = |a: ArrayId| matches!(arrays[a].dims[..], [n] if i64::try_from(n) == Ok(size));
    let mut covered: BitSet = instrs()
        .filter_map(|(b, i)| match i {
            Instr::Store { elem, .. } if current.contains(elem) && dom.dominates(b, *latch) => {
                usage.array_of.get(elem)
            }
            _ => None,
        })
        .filter(|a| is_covered(**a))
        .map(|a| a.index())
        .collect();
    for (_, i) in instrs() {
        if let Instr::Load { elem, .. } = i
            && let Some(a) = usage.array_of.get(elem)
        {
            covered.remove(a.index());
        }
    }
    Some(covered)
}
