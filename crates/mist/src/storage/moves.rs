//! Array move elimination (STORAGE.md §2, M1; IR.md §4.3).
//!
//! `let b = a;`, an array returned from a call, and `g[i] = [5, 6]` lower to
//! `copy_array`. A copy costs a read and a write per element in every strategy,
//! so a copy is removed by making the two arrays one where nothing can tell
//! them apart.

use rustc_hash::{FxHashMap, FxHashSet};

use crate::analysis::dominators::Dominators;
use crate::analysis::summary::indices_in_bounds;
use crate::bits::BitSet;
use crate::ir::*;

/// Removes `copy_array`s by merging arrays. Returns whether `f` changed.
pub fn eliminate_moves(f: &mut Function, arrays: &Arrays) -> bool {
    let mut changed = false;
    while f.instrs().any(|i| matches!(i, Instr::CopyArray { .. })) {
        let Some(change) = Moves::new(f).and_then(|moves| moves.find(arrays)) else {
            break;
        };
        change.apply(f);
        changed = true;
    }
    changed
}

/// A `copy_array` that can go: instruction `at` of `block`.
struct Change {
    block: BlockId,
    at: usize,
    kind: Kind,
}

enum Kind {
    /// The two arrays become one.
    Merge { old: ArrayId, new: ArrayId },
    /// The source's elements, all selected from instruction `first` of the
    /// block on, are the destination's.
    Retarget {
        first: usize,
        src: ArrayId,
        dest: ArrayId,
        prefix: Vec<Operand>,
        prefix_checked: bool,
        is_unsafe: bool,
    },
}

impl Change {
    fn apply(self, f: &mut Function) {
        f[self.block].instrs.remove(self.at);
        match self.kind {
            Kind::Merge { old, new } => {
                let rename = |a: &mut ArrayId| {
                    if *a == old {
                        *a = new;
                    }
                };
                for k in 0..f.order.len() {
                    let b = f.order[k];
                    for i in &mut f[b].instrs {
                        i.for_each_array_mut(rename);
                    }
                    if let Terminator::Return(values) = &mut f[b].terminator {
                        for v in values {
                            if let Arg::Array(a) = v {
                                rename(a);
                            }
                        }
                    }
                }
            }
            Kind::Retarget {
                first,
                src,
                dest,
                prefix,
                prefix_checked,
                is_unsafe: is_copy_unsafe,
            } => {
                for i in &mut f[self.block].instrs[first..self.at] {
                    if let Instr::Elem {
                        array,
                        indices,
                        checked,
                        is_unsafe,
                        ..
                    } = i
                        && *array == src
                    {
                        *array = dest;
                        indices.splice(0..0, prefix.iter().copied());
                        // Unchecked only if neither part needs a check (S20).
                        *is_unsafe = (*is_unsafe || (is_copy_unsafe && prefix_checked))
                            && !(*checked || (prefix_checked && !is_copy_unsafe));
                        *checked = !*is_unsafe && (*checked || prefix_checked);
                    }
                }
            }
        }
    }
}

/// Where a function uses its arrays.
struct Moves<'a> {
    f: &'a Function,
    dom: Dominators,
    /// The blocks and instructions that read or write each array, the
    /// terminator's number being the one past the last.
    accesses: FxHashMap<ArrayId, Vec<(BlockId, usize)>>,
    params: FxHashSet<ArrayId>,
}

impl<'a> Moves<'a> {
    /// `None` if a load or store uses an element reference not made by an
    /// `elem`: then accesses can't be attributed to arrays.
    fn new(f: &'a Function) -> Option<Moves<'a>> {
        let mut array_of = FxHashMap::default();
        for i in f.instrs() {
            if let Instr::Elem { dest, array, .. } = i {
                array_of.insert(*dest, *array);
            }
        }
        let dom = Dominators::new(f);
        let mut accesses: FxHashMap<ArrayId, Vec<(BlockId, usize)>> = FxHashMap::default();
        for b in &dom.rpo {
            let block = &f[*b];
            let mut at = |a: ArrayId, n: usize| accesses.entry(a).or_default().push((*b, n));
            for (n, i) in block.instrs.iter().enumerate() {
                if let Instr::Load { elem, .. } | Instr::Store { elem, .. } = i {
                    at(*array_of.get(elem)?, n);
                }
                i.for_each_array(|a| at(a, n));
            }
            for a in block.terminator.arrays() {
                at(a, block.instrs.len());
            }
        }
        Some(Moves {
            f,
            dom,
            accesses,
            params: f.array_params().collect(),
        })
    }

    fn accesses(&self, a: ArrayId) -> &[(BlockId, usize)] {
        self.accesses.get(&a).map_or(&[], Vec::as_slice)
    }

    /// The numbers of the blocks that can run after `b`.
    fn reachable_after(&self, b: BlockId) -> BitSet {
        let mut seen = BitSet::new();
        let mut work: Vec<BlockId> = self.f[b].successors().collect();
        while let Some(x) = work.pop() {
            if seen.insert(x.index()) {
                work.extend(self.f[x].successors());
            }
        }
        seen
    }

    fn can_merge(&self, b: BlockId, n: usize, old: ArrayId, new: ArrayId) -> bool {
        if old == new || self.params.contains(&old) || self.params.contains(&new) {
            return false;
        }
        let after = self.reachable_after(b);
        if after.contains(b.index()) {
            return false; // the copy is in a loop: it runs again
        }
        self.accesses(old).iter().all(|(x, m)| {
            if *x == b {
                *m >= n
            } else {
                self.dom.dominates(b, *x)
            }
        }) && (self.accesses(new).iter())
            .all(|(x, m)| !after.contains(x.index()) && (*x != b || *m <= n))
    }

    /// From which instruction of the block on `src` can be `dest` itself, whose
    /// elements `prefix` selects.
    fn can_retarget(
        &self,
        b: BlockId,
        n: usize,
        dest: ArrayId,
        prefix: &[Operand],
        src: ArrayId,
    ) -> Option<usize> {
        if self.params.contains(&src) || src == dest {
            return None;
        }
        let uses = self.accesses(src);
        if uses.iter().any(|(x, m)| *x != b || *m > n) {
            return None;
        }
        let first = uses.iter().map(|(_, m)| *m).min()?;
        let is_used = (self.accesses(dest).iter()).any(|(x, m)| *x == b && (first..n).contains(m));
        let between = &self.f[b].instrs[first..n];
        let is_blocked = between.iter().any(|i| {
            matches!(
                i,
                Instr::Call { .. } | Instr::Mindustry { .. } | Instr::CopyArray { .. }
            )
        });
        // The destination indices must be defined before the first access.
        let is_late = (between.iter().flat_map(Instr::defs)).any(|d| prefix.contains(&d.into()));
        (!is_used && !is_blocked && !is_late).then_some(first)
    }

    fn find(&self, arrays: &Arrays) -> Option<Change> {
        for b in &self.dom.rpo {
            for (n, i) in self.f[*b].instrs.iter().enumerate() {
                let Instr::CopyArray {
                    dest,
                    dest_indices,
                    src,
                    src_indices,
                    is_unsafe,
                } = i
                else {
                    continue;
                };
                if !src_indices.is_empty() {
                    continue;
                }
                let kind = if dest_indices.is_empty() {
                    if !self.can_merge(*b, n, *dest, *src) {
                        continue;
                    }
                    Kind::Merge {
                        old: *dest,
                        new: *src,
                    }
                } else {
                    let Some(first) = self.can_retarget(*b, n, *dest, dest_indices, *src) else {
                        continue;
                    };
                    Kind::Retarget {
                        first,
                        src: *src,
                        dest: *dest,
                        prefix_checked: !indices_in_bounds(
                            self.f,
                            dest_indices,
                            &arrays[*dest].dims,
                        ),
                        prefix: dest_indices.clone(),
                        is_unsafe: *is_unsafe,
                    }
                };
                return Some(Change {
                    block: *b,
                    at: n,
                    kind,
                });
            }
        }
        None
    }
}
