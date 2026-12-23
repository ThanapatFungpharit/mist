//! Copy propagation and dead-code elimination (OPTIMIZE.md §3).

use super::Context;
use crate::analysis::summary::may_stop;
use crate::ir::*;

/// Replaces each `v = copy x` by `x`, and drops trivial parameters.
pub fn copy_propagation(f: &mut Function, _: &Context) -> bool {
    let mut sub = Substitution::default();
    for k in 0..f.order.len() {
        let b = f.order[k];
        f[b].instrs.retain(|i| match i {
            Instr::Copy { dest, src } => {
                sub.insert(*dest, *src);
                false
            }
            _ => true,
        });
    }
    f.substitute(&sub);
    f.remove_trivial_params() || !sub.is_empty()
}

/// Whether `i` may be removed when its results are unused.
fn is_removable(f: &Function, i: &Instr, context: &Context) -> bool {
    match i {
        Instr::Op { .. }
        | Instr::Copy { .. }
        | Instr::Load { .. }
        | Instr::Slot { .. }
        | Instr::Address { .. }
        | Instr::Key { .. }
        | Instr::Bank { .. }
        | Instr::TableName { .. }
        | Instr::TextRead { .. } => true,
        Instr::Elem { .. } => !may_stop(f, context.arrays, i),
        Instr::Mindustry { effect, .. } => *effect != Effect::Writes,
        // A call is removable only if its summary (O6) says it changes nothing
        // and always comes back, and it fills no array.
        Instr::Call {
            dests, function, ..
        } => {
            let summary = context.summaries.get(function);
            summary.is_some_and(|s| s.is_removable())
                && dests.iter().all(|d| matches!(d, Dest::Value(_)))
        }
        Instr::Check { .. }
        | Instr::Store { .. }
        | Instr::CopyArray { .. }
        | Instr::Save { .. }
        | Instr::Restore(_) => false,
    }
}

/// The values that are used, and what each needs in turn.
struct Liveness {
    is_live: Vec<bool>,
    work: Vec<ValueId>,
}

impl Liveness {
    fn mark(&mut self, x: Operand) {
        if let Operand::Value(v) = x
            && !std::mem::replace(&mut self.is_live[v.index()], true)
        {
            self.work.push(v);
        }
    }
}

/// Where a value comes from.
#[derive(Clone, Copy)]
enum Origin {
    Outside,
    Instr(BlockId, usize),
    Param(BlockId, usize),
}

/// Removes unused results of removable instructions, and unused block
/// parameters with their jump arguments.
pub fn dead_code(f: &mut Function, context: &Context) -> bool {
    let incoming = f.incoming();
    let mut origins = vec![Origin::Outside; f.value_count()];
    let mut live = Liveness {
        is_live: vec![false; f.value_count()],
        work: Vec::new(),
    };
    for (b, block) in f.each_block() {
        for (n, p) in block.params.iter().enumerate() {
            origins[p.index()] = Origin::Param(b, n);
        }
        for (n, i) in block.instrs.iter().enumerate() {
            for d in i.defs() {
                origins[d.index()] = Origin::Instr(b, n);
            }
            if !is_removable(f, i, context) {
                i.for_each_use(|x| live.mark(x));
            }
        }
        // Jump arguments become live with their parameter.
        match &block.terminator {
            Terminator::Branch { left, right, .. } => {
                live.mark(*left);
                live.mark(*right);
            }
            end @ Terminator::Return(_) => end.for_each_use(|x| live.mark(x)),
            Terminator::Jump(_) | Terminator::End | Terminator::Unreachable => {}
        }
    }
    while let Some(v) = live.work.pop() {
        match origins[v.index()] {
            Origin::Instr(b, n) => f[b].instrs[n].for_each_use(|x| live.mark(x)),
            Origin::Param(b, n) => {
                for edge in &incoming[b.index()] {
                    live.mark(f.edge(*edge).args[n]);
                }
            }
            Origin::Outside => {}
        }
    }

    let is_live = |v: ValueId| live.is_live[v.index()];
    let mut changed = false;
    for k in 0..f.order.len() {
        let b = f.order[k];
        let mut instrs = std::mem::take(&mut f[b].instrs);
        let before = instrs.len();
        instrs.retain(|i| i.defs().any(is_live) || !is_removable(f, i, context));
        changed |= instrs.len() != before;
        f[b].instrs = instrs;
        for n in (0..f[b].params.len()).rev() {
            if !is_live(f[b].params[n]) {
                f[b].params.remove(n);
                for edge in &incoming[b.index()] {
                    f.edge_mut(*edge).args.remove(n);
                }
                changed = true;
            }
        }
    }
    changed
}
