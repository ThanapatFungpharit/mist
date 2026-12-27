//! Stores that nothing reads.

use rustc_hash::FxHashMap;

use super::elements::{Elements, Index, Usage, array_params, whole_arrays};
use crate::analysis::dominators::Dominators;
use crate::analysis::summary::may_stop;
use crate::bits::BitSet;
use crate::ir::*;

/// What a backward walk knows at a point: what, on every path from it, is
/// written before anything could read it.
#[derive(Clone, Default, PartialEq)]
struct Overwritten {
    /// The arrays of which every element is overwritten, or the function ends
    /// while they are still its own.
    arrays: BitSet,
    /// The elements, those of `arrays` included.
    elements: BitSet,
}

struct Walk<'a> {
    elements: &'a Elements,
    array_of: FxHashMap<ValueId, ArrayId>,
    /// The elements that each value is an index of.
    indexed_by: FxHashMap<ValueId, BitSet>,
    /// The arrays that aren't parameters.
    own: BitSet,
    /// What is known at the start of each block.
    before: Vec<Overwritten>,
}

/// Removes the stores whose element, on every path from them, is written again
/// before anything could read it (OPTIMIZE.md O5).
///
/// A backward data flow, the greatest fixed point over the stored elements: a
/// `store` to a known element makes it overwritten; a `load` that may alias, a
/// `copy_array` from the array, a call given the array, or any other use of an
/// element reference makes it read. A whole-array `copy_array` into an array
/// overwrites all of it. Where the function ends, an array of its own (not a
/// parameter, and not returned there) is gone: the next run initializes it
/// again, so all of it counts as overwritten. Elements name indices by SSA
/// values, and a value defined in a loop holds another number on the next
/// iteration, so the walk forgets an element when it passes the definition of
/// one of its indices (a block parameter, at the start of its block): from a
/// store to the next store of the same element, no index changes.
pub fn overwritten_elements(f: &mut Function, elements: &Elements) -> bool {
    let has_stores = f
        .instrs()
        .any(|i| matches!(i, Instr::Store { elem, .. } if elements.named_by(*elem).is_some()));
    if !has_stores {
        return false;
    }
    let mut walk = Walk::new(f, elements);
    let mut order = walk.order(f);
    let mut changed = true;
    while changed {
        changed = false;
        for b in &order {
            let mut fact = walk.after(f, *b);
            walk.back(&f[*b], &mut fact, None);
            if fact != walk.before[b.index()] {
                walk.before[b.index()] = fact;
                changed = true;
            }
        }
    }
    let mut removed = false;
    order.retain(|b| {
        let mut dead = BitSet::new();
        let mut fact = walk.after(f, *b);
        walk.back(&f[*b], &mut fact, Some(&mut dead));
        remove(&mut f[*b], &dead);
        removed |= !dead.is_empty();
        true
    });
    removed
}

/// Removes the instructions at some places of a block.
fn remove(block: &mut Block, places: &BitSet) {
    if !places.is_empty() {
        let mut n = 0..;
        block
            .instrs
            .retain(|_| !places.contains(n.next().expect("endless")));
    }
}

impl<'a> Walk<'a> {
    fn new(f: &Function, elements: &'a Elements) -> Walk<'a> {
        let array_of = Usage::of(f).array_of;
        let mut arrays: BitSet = array_params(f).map(ArrayId::index).collect();
        for i in f.instrs() {
            match i {
                Instr::Elem { array, .. } => {
                    arrays.insert(array.index());
                }
                Instr::CopyArray { dest, src, .. } => arrays.extend([dest.index(), src.index()]),
                Instr::Call { args, dests, .. } => {
                    arrays.extend(whole_arrays(args));
                    arrays.extend(filled_arrays(dests));
                }
                _ => {}
            }
        }
        let mut indexed_by: FxHashMap<ValueId, BitSet> = FxHashMap::default();
        for k in 0..elements.len() {
            for index in &elements.key(k).indices {
                if let Index::Value(v) = index {
                    indexed_by.entry(*v).or_default().insert(k);
                }
            }
        }
        let mut own = arrays.clone();
        own.subtract(&array_params(f).map(ArrayId::index).collect());
        // At first everything is: a cycle that reads nothing keeps every fact.
        let all = Overwritten {
            arrays,
            elements: (0..elements.len()).collect(),
        };
        Walk {
            elements,
            array_of,
            indexed_by,
            own,
            before: vec![all; f.block_count()],
        }
    }

    /// The blocks in an order that mostly has successors first.
    fn order(&self, f: &Function) -> Vec<BlockId> {
        let dom = Dominators::new(f);
        let unreachable = f.order.iter().filter(|b| !dom.is_reachable(**b));
        dom.rpo.iter().rev().chain(unreachable).copied().collect()
    }

    /// What is known at the end of `b`.
    fn after(&self, f: &Function, b: BlockId) -> Overwritten {
        let block = &f[b];
        let mut successors = block.successors().map(|s| &self.before[s.index()]);
        let mut fact = if let Some(first) = successors.next() {
            let mut fact = first.clone();
            for other in successors {
                fact.arrays.intersect_with(&other.arrays);
                fact.elements.intersect_with(&other.elements);
            }
            fact
        } else {
            let mut fact = Overwritten::default();
            for a in self.own.iter() {
                self.overwrite(&mut fact, ArrayId::from(a));
            }
            if let Terminator::Return(values) = &block.terminator {
                for a in whole_arrays(values) {
                    self.read_array(&mut fact, ArrayId::from(a));
                }
            }
            fact
        };
        block.terminator.for_each_use(|x| self.refer(&mut fact, x));
        fact
    }

    /// Goes back over a block from its end, noting the places of the stores
    /// that are dead.
    fn back(&self, block: &Block, fact: &mut Overwritten, mut dead: Option<&mut BitSet>) {
        for (n, i) in block.instrs.iter().enumerate().rev() {
            match i {
                Instr::Store { elem, value } => {
                    if let Some(k) = self.elements.named_by(*elem)
                        && !fact.elements.insert(k)
                        && let Some(dead) = &mut dead
                    {
                        dead.insert(n);
                    }
                    self.refer(fact, *value);
                }
                Instr::Load { elem, .. } => match self.elements.named_by(*elem) {
                    Some(k) => self.read(fact, k),
                    None => self.refer(fact, (*elem).into()),
                },
                Instr::CopyArray {
                    dest,
                    dest_indices,
                    src,
                    ..
                } => {
                    if dest_indices.is_empty() {
                        self.overwrite(fact, *dest);
                    }
                    self.read_array(fact, *src);
                    i.for_each_use(|x| self.refer(fact, x));
                }
                Instr::Call { args, dests, .. } => {
                    for a in whole_arrays(args).chain(filled_arrays(dests)) {
                        self.read_array(fact, ArrayId::from(a));
                    }
                    i.for_each_use(|x| self.refer(fact, x));
                }
                _ => i.for_each_use(|x| self.refer(fact, x)),
            }
            for d in i.defs() {
                self.redefine(fact, d);
            }
        }
        for p in &block.params {
            self.redefine(fact, *p);
        }
    }

    fn overwrite(&self, fact: &mut Overwritten, a: ArrayId) {
        fact.arrays.insert(a.index());
        if let Some(elements) = self.elements.of(a) {
            fact.elements.union_with(elements);
        }
    }

    /// Something may read element `k`.
    fn read(&self, fact: &mut Overwritten, k: usize) {
        let a = self.elements.array(k);
        if fact.arrays.contains(a.index()) {
            self.read_array(fact, a);
        } else {
            for other in self.elements.aliases(k) {
                fact.elements.remove(other);
            }
        }
    }

    fn read_array(&self, fact: &mut Overwritten, a: ArrayId) {
        fact.arrays.remove(a.index());
        if let Some(elements) = self.elements.of(a) {
            fact.elements.subtract(elements);
        }
    }

    /// Something other than a `store` or a known `load` uses the operand.
    fn refer(&self, fact: &mut Overwritten, x: Operand) {
        if let Some(a) = x.value().and_then(|v| self.array_of.get(&v)) {
            self.read_array(fact, *a);
        }
    }

    /// Passing the definition of `v` backward: it may hold another value after
    /// it, so the elements it is an index of say nothing.
    fn redefine(&self, fact: &mut Overwritten, v: ValueId) {
        if let Some(elements) = self.indexed_by.get(&v) {
            for k in elements.iter() {
                if !fact.arrays.contains(self.elements.array(k).index()) {
                    fact.elements.remove(k);
                }
            }
        }
    }
}

/// The numbers of the arrays among a call's results.
fn filled_arrays(dests: &[Dest]) -> impl Iterator<Item = usize> + '_ {
    dests.iter().filter_map(|d| match d {
        Dest::Array(a) => Some(a.index()),
        Dest::Value(_) => None,
    })
}

/// Keeps the instructions of a function that `is_kept` accepts. Whether any
/// went.
fn retain(f: &mut Function, is_kept: impl Fn(&Function, &Instr) -> bool) -> bool {
    let mut removed = false;
    for k in 0..f.order.len() {
        let b = f.order[k];
        let mut instrs = std::mem::take(&mut f[b].instrs);
        let before = instrs.len();
        instrs.retain(|i| is_kept(f, i));
        removed |= instrs.len() != before;
        f[b].instrs = instrs;
    }
    removed
}

/// Removes the stores to arrays nothing reads.
pub fn unread_arrays(f: &mut Function, arrays: &Arrays) -> bool {
    let usage = Usage::of(f);
    let is_read =
        |a: ArrayId| usage.loaded.contains(a.index()) || usage.escaping.contains(a.index());
    retain(f, |f, i| match i {
        Instr::Store { elem, .. } => usage.array_of.get(elem).is_none_or(|a| is_read(*a)),
        Instr::CopyArray { dest, .. } => is_read(*dest) || may_stop(f, arrays, i),
        _ => true,
    })
}

/// Removes stores to constant elements of an array of the function's own that
/// no load can read: every load of it is at constant indices.
pub fn unread_elements(f: &mut Function, elements: &Elements) -> bool {
    let usage = Usage::of(f);
    let mut loaded = BitSet::new();
    // The arrays that some load reads at an index known only at run time.
    let mut anywhere = usage.escaping;
    for i in f.instrs() {
        if let Instr::Load { elem, .. } = i
            && let Some(a) = usage.array_of.get(elem)
        {
            match elements.named_by(*elem) {
                Some(k) if elements.key(k).is_constant() => loaded.insert(k),
                _ => anywhere.insert(a.index()),
            };
        }
    }
    retain(f, |_, i| match i {
        Instr::Store { elem, .. } => elements.named_by(*elem).is_none_or(|k| {
            !elements.key(k).is_constant()
                || loaded.contains(k)
                || anywhere.contains(elements.array(k).index())
        }),
        _ => true,
    })
}
