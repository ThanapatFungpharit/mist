//! Duplicating joins that receive constants (OPTIMIZE.md O13).

use super::unroll::close;
use crate::analysis::dominators::Dominators;
use crate::analysis::fold::fold;
use crate::ir::*;

/// The largest join block copied into a predecessor.
const MAX_SIZE: usize = 24;

/// Copies a join block into one of its predecessors when the edge passes a
/// constant that the block computes with: the copy then folds, and an array
/// index that becomes a constant selects its element statically. Only a block
/// whose values are used in the block itself or passed on by its terminator is
/// copied, so the copies keep SSA form, or one that only branches, whose values
/// are passed on first; never a loop header. Returns the IR instructions added, 0
/// when nothing was done.
pub fn duplicate_joins(f: &mut Function, budget: usize) -> usize {
    let dom = Dominators::new(f);
    let mut is_used_elsewhere: Option<Vec<bool>> = None;
    for b in &dom.rpo {
        let predecessors = &dom.predecessors[b.index()];
        let block = &f[*b];
        let cost = block.instrs.len() + 1;
        if predecessors.len() < 2
            || *b == f.entry()
            || cost > MAX_SIZE.min(budget)
            || predecessors.iter().any(|p| dom.dominates(*b, *p))
        {
            continue;
        }
        let folds = |e: &Edge| {
            let constants = block.params.iter().zip(&e.args);
            (constants.filter(|(_, a)| a.constant().is_some())).any(|(p, _)| computes(block, *p))
        };
        let edge = (predecessors.iter())
            .flat_map(|p| (0..f[*p].terminator.edges().count()).map(move |n| (*p, n)))
            .find(|edge| f.edge(*edge).target == *b && folds(f.edge(*edge)));
        let Some(edge) = edge else {
            continue;
        };
        let is_used_elsewhere = is_used_elsewhere.get_or_insert_with(|| used_elsewhere(f));
        if defined(block).any(|v| is_used_elsewhere[v.index()]) {
            // A copy that is only a jump then is worth it: what `next` gives is tested so.
            if !is_settled(block, f.edge(edge)) {
                continue;
            }
            close(f, &[b.index()].into_iter().collect(), &dom);
        }
        let copy = f.clone_blocks(&[*b])[0];
        f.edge_mut(edge).target = copy;
        let at = f.order.iter().position(|x| x == b);
        f.order.insert(at.expect("a block of the function"), copy);
        return cost;
    }
    0
}

/// Whether `block` only branches, and the constants that `edge` passes decide where.
fn is_settled(block: &Block, edge: &Edge) -> bool {
    let Terminator::Branch {
        cmp, left, right, ..
    } = &block.terminator
    else {
        return false;
    };
    let passed = |x: &Operand| {
        let own = block.params.iter().position(|p| *x == Operand::Value(*p));
        own.map_or(*x, |k| edge.args[k])
    };
    block.instrs.is_empty() && fold(cmp.op(), &[passed(left), passed(right)]).is_some()
}

/// The values that a block defines.
fn defined(block: &Block) -> impl Iterator<Item = ValueId> + '_ {
    let params = block.params.iter().copied();
    params.chain(block.instrs.iter().flat_map(Instr::defs))
}

/// Whether an instruction of `block`, or its branch's test, uses `v`: then a
/// constant in its place folds. Not in a `print`, which runs the same with one:
/// where a copy saves its join's copy of the value, the lines are copied later
/// (CODEGEN.md G10).
fn computes(block: &Block, v: ValueId) -> bool {
    let v = Operand::Value(v);
    let folds = |i: &Instr| {
        let is_print = matches!(i, Instr::Mindustry { name, .. } if *name == "print");
        !is_print && i.uses().contains(&v)
    };
    block.instrs.iter().any(folds)
        || matches!(block.terminator, Terminator::Branch { left, right, .. } if v == left || v == right)
}

/// Whether each value is used in another block than its own.
fn used_elsewhere(f: &Function) -> Vec<bool> {
    let mut home = vec![None; f.value_count()];
    for (b, block) in f.each_block() {
        for v in defined(block) {
            home[v.index()] = Some(b);
        }
    }
    let mut is_used = vec![false; f.value_count()];
    for (b, block) in f.each_block() {
        let mut using = |x: Operand| {
            if let Operand::Value(v) = x
                && home[v.index()] != Some(b)
            {
                is_used[v.index()] = true;
            }
        };
        for i in &block.instrs {
            i.for_each_use(&mut using);
        }
        block.terminator.for_each_use(using);
    }
    is_used
}
