//! Copy propagation and dead-code elimination (OPTIMIZE.md §3).

use super::Context;
use crate::analysis::deciding::Deciding;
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

/// The values that are used and the blocks where something happens, and what each needs
/// in turn.
struct Liveness {
    is_live: Vec<bool>,
    /// By block, whether something in it is needed.
    is_busy: Vec<bool>,
    /// By block, whether its branch decides something that is needed.
    is_deciding: Vec<bool>,
    work: Vec<Needed>,
}

enum Needed {
    Value(ValueId),
    Block(BlockId),
}

impl Liveness {
    fn mark(&mut self, x: Operand) {
        if let Operand::Value(v) = x
            && !std::mem::replace(&mut self.is_live[v.index()], true)
        {
            self.work.push(Needed::Value(v));
        }
    }

    fn mark_block(&mut self, b: BlockId) {
        if !std::mem::replace(&mut self.is_busy[b.index()], true) {
            self.work.push(Needed::Block(b));
        }
    }

    /// Marks the way that `f` goes on from `b`.
    fn mark_way(&mut self, f: &Function, b: BlockId) {
        self.mark_block(b);
        if let Terminator::Branch { left, right, .. } = &f[b].terminator
            && !std::mem::replace(&mut self.is_deciding[b.index()], true)
        {
            self.mark(*left);
            self.mark(*right);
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

/// Removes unused results of removable instructions, unused block parameters with their
/// jump arguments, and branches that decide nothing: whichever way they go, only such
/// instructions run until the ways meet again.
///
/// All that is unused goes in one run. Were a branch taken for needed, a chain of them,
/// as of an unrolled loop, would go one at a time, over as many rounds of the passes (O3).
pub fn dead_code(f: &mut Function, context: &Context) -> bool {
    let incoming = f.incoming();
    let mut origins = vec![Origin::Outside; f.value_count()];
    let mut live = Liveness {
        is_live: vec![false; f.value_count()],
        is_busy: vec![false; f.block_count()],
        is_deciding: vec![false; f.block_count()],
        work: Vec::new(),
    };
    let deciding = Deciding::new(f);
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
                live.mark_block(b);
            }
        }
        // Jump arguments become live with their parameter.
        if let end @ Terminator::Return(_) = &block.terminator {
            end.for_each_use(|x| live.mark(x));
        }
        if deciding.is_end(b) || deciding.meets(b).is_none() {
            live.mark_way(f, b);
        }
    }
    while let Some(needed) = live.work.pop() {
        let v = match needed {
            Needed::Block(b) => {
                for by in deciding.by(b) {
                    live.mark_way(f, *by);
                }
                continue;
            }
            Needed::Value(v) => v,
        };
        match origins[v.index()] {
            Origin::Instr(b, n) => {
                f[b].instrs[n].for_each_use(|x| live.mark(x));
                live.mark_block(b);
            }
            Origin::Param(b, n) => {
                live.mark_block(b);
                for edge in &incoming[b.index()] {
                    live.mark(f.edge(*edge).args[n]);
                    // Which edge it comes by decides what it is.
                    live.mark_way(f, edge.0);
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
    let mut is_cut = false;
    for k in 0..f.order.len() {
        let b = f.order[k];
        if matches!(f[b].terminator, Terminator::Branch { .. })
            && !live.is_deciding[b.index()]
            && let Some(meets) = deciding.meets(b)
        {
            // One that took a parameter would be needed.
            debug_assert!(f[meets].params.is_empty());
            f[b].terminator = Terminator::Jump(Edge::to(meets));
            is_cut = true;
        }
    }
    if is_cut {
        f.reorder();
    }
    changed || is_cut
}
