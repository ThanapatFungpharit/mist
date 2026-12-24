//! Running loops on constants while compiling (OPTIMIZE.md O24).

use super::sccp::{Ended, run_loop};
use crate::analysis::dominators::{Dominators, Loop, loops};
use crate::ir::*;

/// The most instructions a loop runs here.
const MAX_STEPS: usize = 100_000;

/// Replaces each loop that computes on constants alone by what it ends with, the
/// outermost first. Returns whether it found one: another may start from what
/// it made.
pub fn run_constant_loops(f: &mut Function) -> bool {
    let mut has_run = false;
    // Without one, its blocks are gone, and the others' may have changed.
    while let Some((from, n, ended)) = find(f) {
        let edge = f[from].terminator.edges_mut().nth(n);
        *edge.expect("the edge into the loop") = ended.exit;
        f.substitute(&ended.values);
        f.reorder();
        has_run = true;
    }
    has_run
}

/// A loop to replace: the edge into it, by its block and number, and its end.
fn find(f: &Function) -> Option<(BlockId, usize, Ended)> {
    let dom = Dominators::new(f);
    let found = loops(f, &dom);
    found.iter().rev().find_map(|l| {
        let (from, n) = l.entry(f, &dom)?;
        let entry = f[from].terminator.edges().nth(n)?;
        let ended = run_loop(f, l, entry, MAX_STEPS)?;
        is_known(f, l, &ended).then_some((from, n, ended))
    })
}

/// Whether what is used of `l` after it is constant.
fn is_known(f: &Function, l: &Loop, ended: &Ended) -> bool {
    let mut is_inside = vec![false; f.value_count()];
    for b in l.blocks() {
        let defined = f[b].instrs.iter().flat_map(Instr::defs);
        for v in f[b].params.iter().copied().chain(defined) {
            is_inside[v.index()] = true;
        }
    }
    let mut is_known = true;
    let mut check = |x: Operand| {
        if let Operand::Value(v) = x {
            is_known &= !is_inside[v.index()] || ended.values.contains_key(&v);
        }
    };
    ended.exit.args.iter().copied().for_each(&mut check);
    for (_, block) in f.each_block().filter(|(b, _)| !l.contains(*b)) {
        block.instrs.iter().for_each(|i| i.for_each_use(&mut check));
        block.terminator.for_each_use(&mut check);
    }
    is_known
}
