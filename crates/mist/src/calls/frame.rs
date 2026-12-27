//! What a recursive function keeps in its part of the stack from one call to the next
//! (CALLS.md C12).
//!
//! `save_around_calls` says what each call must leave on the stack. Here each of those gets
//! a slot, and a `save` writes only what isn't in its slot already, and a `restore` reads
//! only what is used before the next `save`. The slots of a call have no gaps, so no call
//! takes more of the stack than what it keeps.

use rustc_hash::{FxHashMap, FxHashSet};

use crate::analysis::dominators::Dominators;
use crate::analysis::liveness::Liveness;
use crate::bits::BitSet;
use crate::intern::Name;
use crate::ir::*;

/// What a slot holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Item {
    Return,
    Value(ValueId),
}

/// What each slot is sure to hold, from the first: `None` where that isn't known.
type Slots = Vec<Option<Item>>;

/// Chooses the slots of what the function's `save`s keep, and what each `save` writes and
/// each `restore` reads. `uses_stack` are the functions that may use the stack.
pub(super) fn arrange(f: &mut Function, uses_stack: &FxHashSet<Name>) {
    let dom = Dominators::new(f);
    order_values(f, &dom);
    let written = to_write(f, &dom, uses_stack);
    let read = to_read(f, &dom, uses_stack, &written);
    for (moves, is_save) in [(written, true), (read, false)] {
        for ((b, n), moves) in moves {
            match &mut f[b].instrs[n] {
                Instr::Save { saved, .. } if is_save => saved.moves = moves,
                Instr::Restore(saved) if !is_save => saved.moves = moves,
                _ => unreachable!("a save or a restore"),
            }
        }
    }
}

/// Orders the values of each `save`, which gives them their slots: each stays where the
/// calls before had it, if that leaves no gap. Those that most calls keep come first.
fn order_values(f: &mut Function, dom: &Dominators) {
    let mut kept_by: FxHashMap<ValueId, usize> = FxHashMap::default();
    for i in f.instrs() {
        if let Instr::Save { saved, .. } = i {
            for v in &saved.values {
                *kept_by.entry(*v).or_default() += 1;
            }
        }
    }
    let mut place: FxHashMap<ValueId, usize> = FxHashMap::default();
    for b in &dom.rpo {
        for n in 0..f[*b].instrs.len() {
            let Instr::Save { saved, .. } = &f[*b].instrs[n] else {
                continue;
            };
            let mut slots: Vec<Option<ValueId>> = vec![None; saved.values.len()];
            let mut rest = Vec::new();
            for v in &saved.values {
                match place.get(v).and_then(|k| slots.get_mut(*k)) {
                    Some(slot @ None) => *slot = Some(*v),
                    _ => rest.push(*v),
                }
            }
            // The order they came in decides between equals.
            rest.sort_by_key(|v| std::cmp::Reverse(kept_by[v]));
            let mut rest = rest.into_iter();
            let values: Vec<ValueId> = (slots.into_iter())
                .map(|slot| slot.or_else(|| rest.next()).expect("a value for each slot"))
                .collect();
            for (k, v) in values.iter().enumerate() {
                place.entry(*v).or_insert(k);
            }
            for i in &mut f[*b].instrs[n..=n + 2] {
                if let Instr::Save { saved, .. } | Instr::Restore(saved) = i {
                    saved.values.clone_from(&values);
                }
            }
        }
    }
}

/// The items of `saved`, by slot.
fn items(saved: &Saved) -> impl Iterator<Item = Item> + '_ {
    std::iter::once(Item::Return).chain(saved.values.iter().map(|v| Item::Value(*v)))
}

/// By place, the slots that a `save` or `restore` moves.
type Moves = Vec<((BlockId, usize), Vec<usize>)>;

/// Whether `i` is a call after which nothing may be left on the stack: the function called
/// puts its own there.
fn clears(i: &Instr, is_saved: bool, uses_stack: &FxHashSet<Name>) -> bool {
    matches!(i, Instr::Call { function, .. } if !is_saved && uses_stack.contains(function))
}

/// The slots that each `save` writes: those that don't hold their item on every way there.
fn to_write(f: &Function, dom: &Dominators, uses_stack: &FxHashSet<Name>) -> Moves {
    let forget = |slots: &mut Slots, d: ValueId| {
        for slot in slots.iter_mut().filter(|s| **s == Some(Item::Value(d))) {
            *slot = None;
        }
    };
    let run = |b: BlockId, slots: &mut Slots, moves: &mut Moves| {
        f[b].params.iter().for_each(|p| forget(slots, *p));
        let mut is_saved = false;
        for (n, i) in f[b].instrs.iter().enumerate() {
            if let Instr::Save { saved, .. } = i {
                let missing = items(saved).enumerate();
                let missing = missing.filter(|(k, x)| slots.get(*k) != Some(&Some(*x)));
                moves.push(((b, n), missing.map(|(k, _)| k).collect()));
                *slots = items(saved).map(Some).collect();
                is_saved = true;
                continue;
            }
            if clears(i, is_saved, uses_stack) {
                slots.clear();
            }
            if !matches!(i, Instr::Restore(_)) {
                i.defs().for_each(|d| forget(slots, d));
            }
            is_saved = false;
        }
    };
    // What holds at the end of each block; `None` until it is reached.
    let mut after: Vec<Option<Slots>> = vec![None; f.block_count()];
    loop {
        let mut moves = Vec::new();
        let mut changed = false;
        for b in &dom.rpo {
            let mut before: Option<Slots> = (*b == f.entry()).then(Vec::new);
            for p in &dom.predecessors[b.index()] {
                let Some(slots) = &after[p.index()] else {
                    continue;
                };
                before = Some(match before {
                    None => slots.clone(),
                    Some(both) => (both.iter().zip(slots))
                        .map(|(x, y)| x.filter(|_| x == y))
                        .collect(),
                });
            }
            let mut slots = before.expect("a block that is reached");
            run(*b, &mut slots, &mut moves);
            if after[b.index()].as_ref() != Some(&slots) {
                after[b.index()] = Some(slots);
                changed = true;
            }
        }
        if !changed {
            return moves;
        }
    }
}

/// The slots that each `restore` reads: those whose item is used, or written to the stack
/// again, before the next `save` on some way from there.
fn to_read(f: &Function, dom: &Dominators, uses_stack: &FxHashSet<Name>, written: &Moves) -> Moves {
    let live = Liveness::new(f, dom);
    let written: FxHashMap<(BlockId, usize), &[usize]> = written
        .iter()
        .map(|(at, slots)| (*at, &slots[..]))
        .collect();
    // The number of the return address among the values.
    let address = f.value_count();
    let number = |x: Item| match x {
        Item::Return => address,
        Item::Value(v) => v.index(),
    };
    // All that a call may leave on the stack, which one that clears it has to give back.
    let all: BitSet = (f.instrs())
        .filter_map(|i| match i {
            Instr::Save { saved, .. } => Some(saved),
            _ => None,
        })
        .flat_map(items)
        .map(number)
        .collect();
    // The variable of a parameter that is kept holds it at each call and return (C10).
    let keep = |needed: &mut BitSet| needed.extend(f.kept_params.iter().map(|p| p.index()));
    let run = |b: BlockId, needed: &mut BitSet, moves: &mut Moves| {
        let block = &f[b];
        live.enter_terminator(f, &block.terminator, needed);
        if matches!(block.terminator, Terminator::Return(_)) {
            needed.insert(address);
            keep(needed);
        }
        for (n, i) in block.instrs.iter().enumerate().rev() {
            match i {
                Instr::Restore(saved) => {
                    let slots = items(saved).enumerate();
                    let slots = slots.filter(|(_, x)| needed.contains(number(*x)));
                    moves.push(((b, n), slots.map(|(k, _)| k).collect()));
                    *needed = BitSet::new();
                }
                Instr::Save { saved, .. } => {
                    let items: Vec<Item> = items(saved).collect();
                    needed.extend(written[&(b, n)].iter().map(|k| number(items[*k])));
                }
                _ => {
                    live.enter(f, i, needed);
                    let is_saved = n > 0 && matches!(block.instrs[n - 1], Instr::Save { .. });
                    if let Instr::Call { tail, .. } = i {
                        if is_saved || *tail {
                            keep(needed);
                        }
                        if *tail {
                            needed.insert(address);
                        }
                        if clears(i, is_saved, uses_stack) {
                            needed.union_with(&all);
                        }
                    }
                }
            }
        }
        block.params.iter().for_each(|p| {
            needed.remove(p.index());
        });
    };
    let mut before = vec![BitSet::new(); f.block_count()];
    loop {
        let mut moves = Vec::new();
        let mut changed = false;
        for b in dom.rpo.iter().rev() {
            let mut needed = BitSet::new();
            for e in f[*b].terminator.edges() {
                needed.union_with(&before[e.target.index()]);
                e.args.iter().for_each(|x| live.read(f, *x, &mut needed));
            }
            run(*b, &mut needed, &mut moves);
            if needed != before[b.index()] {
                before[b.index()] = needed;
                changed = true;
            }
        }
        if !changed {
            return moves;
        }
    }
}
