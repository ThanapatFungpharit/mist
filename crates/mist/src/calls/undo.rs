//! Parameters that a recursive function undoes after a call, instead of saving them
//! before it (CALLS.md C10).
//!
//! Such a parameter's variable holds the parameter's value whenever the function calls
//! or returns. A call that passes `p - 1` for `p` so leaves `p - 1` in it, and adding 1
//! gives `p` back: one instruction, where a push and a pop take four or more. Only for a
//! function on no cycle but its own: another function would leave a value there that
//! this one knows nothing of.

use super::linear::reaches;
use super::steps::{Passed, Whole, passed, stepped};
use crate::analysis::dominators::Dominators;
use crate::analysis::frequency::BlockFrequencies;
use crate::analysis::liveness::Liveness;
use crate::analysis::names::color;
use crate::ir::*;
use crate::numbers::sum;

/// The scalar parameters of the recursive function `f`, by number, that cost fewer instructions
/// when their variables are kept so than when they are saved, a push and a pop taking
/// `pair` instructions.
pub(super) fn undone_params(
    f: &Function,
    whole: &Whole,
    pair: f64,
    is_tail: impl Fn(&Function, BlockId) -> bool,
) -> Vec<usize> {
    let dom = Dominators::new(f);
    let live = Liveness::new(f, &dom);
    let frequencies = BlockFrequencies::new(f);
    // Each call: how often it runs, how it passes the parameters, what it outlives.
    let mut calls = Vec::new();
    for b in &dom.rpo {
        let is_own = |i: &Instr| matches!(i, Instr::Call { function, .. } if *function == f.name);
        if !f[*b].instrs.iter().any(is_own) {
            continue;
        }
        let after = live.after_each(f, *b);
        for (n, i) in f[*b].instrs.iter().enumerate() {
            if let Instr::Call { args, .. } = i
                && is_own(i)
            {
                let is_tail = n + 1 == f[*b].instrs.len() && is_tail(f, *b);
                let runs = frequencies.runs[b.index()];
                calls.push((runs, passed(f, args), after[n].clone(), is_tail));
            }
        }
    }
    // A block's parameter in the same variable needs a copy once that is kept: how often
    // the edges run that give it the parameter `p`.
    let slots = color(f);
    let copies = |p: ValueId| {
        let edges = dom.rpo.iter().flat_map(|b| {
            let edges = f[*b].terminator.edges().enumerate();
            edges.map(move |(n, e)| (*b, n, e))
        });
        let runs = edges.map(|(b, n, e)| {
            let pairs = f[e.target].params.iter().zip(&e.args);
            let is_shared = |(q, x): (&ValueId, &Operand)| {
                *x == p.into() && slots[q.index()] == slots[p.index()]
            };
            let runs = frequencies.runs[b.index()] * frequencies.sides[b.index()][n];
            pairs.filter(|pair| is_shared(*pair)).count() as f64 * runs
        });
        sum(runs)
    };
    let is_cheaper = |k: usize| {
        let Dest::Value(p) = f.params[k] else {
            return false;
        };
        let can_undo = calls.iter().all(|(_, passed, _, is_tail)| match passed[k] {
            Passed::Same => true,
            Passed::Step(_) => !is_tail && whole.contains(f, p),
            Passed::Other => !is_tail,
        });
        let undoing = calls.iter().map(|(runs, passed, ..)| match passed[k] {
            Passed::Same => 0.0,
            Passed::Step(_) => *runs,
            Passed::Other => runs * pair,
        });
        let is_saved = calls
            .iter()
            .filter(|(_, _, live, is_tail)| live.contains(p.index()) && !is_tail);
        let saving = is_saved.map(|(runs, ..)| runs * pair);
        can_undo && slots[p.index()].is_some() && sum(undoing) + copies(p) < sum(saving)
    };
    (0..f.params.len()).filter(|k| is_cheaper(*k)).collect()
}

/// Computes a step such as `n - 1` again after a call that it outlives, where that lets
/// `n` be undone: in `f(n - 1) + f(n - 1)` nothing needs `n` after the first call, but
/// the step is a value to save. The undoing and the step are then one instruction, or
/// none (`Emitter::shifted_step`).
pub(super) fn step_again(f: &mut Function, whole: &Whole, pair: f64) {
    while let Some((b, n, v)) = outlives(f, whole, pair) {
        let made = f.instrs().find(|i| i.defs().any(|d| d == v));
        let mut again = made.expect("a step").clone();
        let new = f.add_value(Value { ..f[v] });
        again.for_each_def_mut(|d| *d = new);
        let sub: Substitution = bind(&[v], &[new.into()]);
        let dom = Dominators::new(f);
        for c in dom.rpo.iter().copied().filter(|c| dom.dominates(b, *c)) {
            let from = if c == b { n + 1 } else { 0 };
            for i in &mut f[c].instrs[from..] {
                i.map_uses(|x| replaced(&sub, x));
            }
            f[c].terminator.map_uses(|x| replaced(&sub, x));
        }
        f[b].instrs.insert(n + 1, again);
    }
}

/// A call of `f` itself, by its block and place, and a step from a whole parameter that
/// it outlives and that costs less computed again.
fn outlives(f: &Function, whole: &Whole, pair: f64) -> Option<(BlockId, usize, ValueId)> {
    let dom = Dominators::new(f);
    let live = Liveness::new(f, &dom);
    let frequencies = BlockFrequencies::new(f);
    let mut calls = Vec::new();
    for b in &dom.rpo {
        for (n, i) in f[*b].instrs.iter().enumerate() {
            if let Instr::Call { function, args, .. } = i
                && *function == f.name
            {
                calls.push((*b, n, passed(f, args)));
            }
        }
    }
    for (b, n, _) in &calls {
        let after = &live.after_each(f, *b)[*n];
        for v in after.iter().map(ValueId::from) {
            let Some((p, _)) = stepped(f, v.into()) else {
                continue;
            };
            let Some(k) = f.params.iter().position(|q| *q == Dest::Value(p)) else {
                continue;
            };
            // Undoing `p` after each call, and the step.
            let undoing = calls.iter().map(|(b, _, passed)| match passed[k] {
                Passed::Step(_) => frequencies.runs[b.index()],
                _ => 0.0,
            });
            let runs = frequencies.runs[b.index()];
            let is_cheaper = sum(undoing) + runs < pair * runs;
            let is_step = |(_, _, passed): &(BlockId, usize, Vec<Passed>)| {
                !matches!(passed[k], Passed::Other)
            };
            // After the call, each use of the step has the new one on every way to it.
            let is_after = dom.rpo.iter().all(|c| {
                let is_used = f[*c].instrs.iter().any(|i| i.uses().contains(&v.into()))
                    || f[*c].terminator.uses().contains(&v.into());
                !is_used || *c == *b || dom.dominates(*b, *c) || !reaches(f, *b, *c)
            });
            // A load or a store reads the index of an element made before the call.
            let is_index =
                |i: &Instr| matches!(i, Instr::Elem { .. }) && i.uses().contains(&v.into());
            if whole.contains(f, p)
                && is_cheaper
                && !f.instrs().any(is_index)
                && calls.iter().all(is_step)
                && is_after
                && !reaches(f, *b, *b)
            {
                return Some((*b, *n, v));
            }
        }
    }
    None
}
