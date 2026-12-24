//! Store-to-load forwarding and redundant loads.
//!
//! A forward data-flow analysis tracks the elements whose value is known: after
//! `store e, v` it is `v`, after `x = load e` it is `x`. A store that may
//! alias, a `copy_array` into the array, or a call that may write the array
//! (its summary, O6) forgets it. Where control flow joins, an element stays
//! known only with the same value on every incoming path. A `load` of a known
//! element is replaced by its value.
//!
//! Why this is sound in SSA: a known element names its indices and its value by
//! SSA values. Every use of a value is dominated by its definition, so on the
//! first path into a loop no fact about a value defined in the loop exists yet,
//! and the join at the loop header drops facts from earlier iterations.

use rustc_hash::FxHashMap;

use super::elements::Elements;
use crate::analysis::dominators::Dominators;
use crate::analysis::summary::{Summaries, written_arrays};
use crate::ir::*;

/// The known value of each element.
type State = FxHashMap<usize, Operand>;

struct Forwarding<'a> {
    elements: Elements,
    dom: Dominators,
    summaries: &'a Summaries,
    /// What is known at the end of each block reached so far.
    after: Vec<Option<State>>,
}

pub fn forward(f: &mut Function, summaries: &Summaries) -> bool {
    let mut forwarding = Forwarding {
        elements: Elements::new(f),
        dom: Dominators::new(f),
        summaries,
        after: vec![None; f.block_count()],
    };
    if forwarding.elements.len() == 0 {
        return false;
    }
    let mut changed = true;
    while changed {
        changed = false;
        for k in 0..forwarding.dom.rpo.len() {
            let b = forwarding.dom.rpo[k];
            let mut state = forwarding.before(f, b);
            for i in &f[b].instrs {
                forwarding.run(i, &mut state);
            }
            let after = &mut forwarding.after[b.index()];
            if after.as_ref() != Some(&state) {
                *after = Some(state);
                changed = true;
            }
        }
    }

    let mut sub = Substitution::default();
    for b in &forwarding.dom.rpo {
        let mut state = forwarding.before(f, *b);
        f[*b].instrs.retain_mut(|i| {
            if !sub.is_empty() {
                i.map_uses(|x| replaced(&sub, x));
            }
            match (&*i, forwarding.run(i, &mut state)) {
                (Instr::Load { dest, .. }, Some(known)) => {
                    sub.insert(*dest, known);
                    false
                }
                _ => true,
            }
        });
    }
    f.substitute(&sub);
    !sub.is_empty()
}

impl Forwarding<'_> {
    /// What is known at the start of a block, by the ends of its predecessors
    /// reached so far.
    fn before(&self, f: &Function, b: BlockId) -> State {
        if b == f.entry() {
            return State::default();
        }
        let mut reached = (self.dom.predecessors[b.index()].iter())
            .filter_map(|p| self.after[p.index()].as_ref());
        let Some(mut state) = reached.next().cloned() else {
            return State::default();
        };
        for other in reached {
            state.retain(|k, v| other.get(k) == Some(v));
        }
        state
    }

    /// Applies `i` to what is known. For a `load` of an element whose value is
    /// known, gives that value.
    fn run(&self, i: &Instr, state: &mut State) -> Option<Operand> {
        match i {
            Instr::Store { elem, value } => {
                let Some(k) = self.elements.named_by(*elem) else {
                    state.clear();
                    return None;
                };
                for other in self.elements.aliases(k).iter() {
                    state.remove(&other);
                }
                if !matches!(value, Operand::Undef(_)) {
                    state.insert(k, *value);
                }
            }
            Instr::Load { dest, elem } => {
                let k = self.elements.named_by(*elem)?;
                let known = state.get(&k).copied();
                if known.is_none() {
                    state.insert(k, (*dest).into());
                }
                return known;
            }
            Instr::CopyArray { dest, .. } => self.forget(*dest, state),
            Instr::Call {
                dests,
                function,
                args,
                ..
            } => {
                for a in written_arrays(*function, dests, args, self.summaries) {
                    self.forget(a, state);
                }
            }
            _ => {}
        }
        None
    }

    fn forget(&self, a: ArrayId, state: &mut State) {
        if let Some(elements) = self.elements.of(a) {
            state.retain(|k, _| !elements.contains(*k));
        }
    }
}
