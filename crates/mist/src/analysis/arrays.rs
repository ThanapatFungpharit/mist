//! Which arrays may still be used after an instruction. A whole array has no SSA
//! liveness, so this is reachability of a later use that no write of all of it comes
//! before (CALLS.md §6).

use indexmap::{IndexMap, IndexSet};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::bits::BitSet;
use crate::ir::*;
use crate::numbers::Number;

/// For each instruction of a function, the arrays that may be used after it, in the
/// order in which the function first uses them.
pub struct ArrayLiveness {
    arrays: Vec<ArrayId>,
    /// By the number of the block and that of the instruction, numbers in `arrays`.
    after: Vec<Vec<BitSet>>,
}

impl ArrayLiveness {
    /// Of the arrays for which `counts`. Those in `returned` are used after each
    /// `return`.
    pub fn new(
        f: &Function,
        arrays: &Arrays,
        counts: impl Fn(ArrayId) -> bool,
        returned: &[ArrayId],
    ) -> ArrayLiveness {
        let mut element_of = FxHashMap::default();
        let mut named = IndexSet::new();
        for i in f.instrs() {
            i.for_each_array(|a| {
                let elements = i.defs().filter(|d| f[*d].ty == Scalar::ElemRef);
                element_of.extend(elements.map(|d| (d, a)));
                named.insert(a);
            });
        }
        let runs = Runs::new(f, arrays, &element_of);
        let mut found = IndexSet::new();
        // What each instruction uses, and then the terminator; and what each writes
        // all of.
        let mut uses: Vec<Vec<BitSet>> = vec![Vec::new(); f.block_count()];
        let mut fills: Vec<Vec<BitSet>> = vec![Vec::new(); f.block_count()];
        for (b, block) in f.each_block() {
            let mut add = |set: &mut BitSet, a: ArrayId| {
                if counts(a) {
                    set.insert(found.insert_full(a).0);
                }
            };
            for (n, i) in block.instrs.iter().enumerate() {
                let (mut used, mut filled) = (BitSet::new(), BitSet::new());
                match i {
                    Instr::Load { elem, .. } | Instr::Store { elem, .. } => {
                        match (element_of.get(elem), runs.0.get(&(b, n))) {
                            (Some(a), Some(true)) => add(&mut filled, *a),
                            (Some(_), Some(false)) => {}
                            (Some(a), None) => add(&mut used, *a),
                            // Of any array.
                            (None, _) => named.iter().for_each(|a| add(&mut used, *a)),
                        }
                    }
                    Instr::CopyArray {
                        dest,
                        dest_indices,
                        src,
                        ..
                    } => {
                        add(&mut used, *src);
                        let set = if dest_indices.is_empty() {
                            &mut filled
                        } else {
                            &mut used
                        };
                        add(set, *dest);
                    }
                    Instr::Call { dests, args, .. } => {
                        for a in args {
                            if let Arg::Array(a) = a {
                                add(&mut used, *a);
                            }
                        }
                        for d in dests {
                            if let Dest::Array(a) = d {
                                add(&mut filled, *a);
                            }
                        }
                    }
                    // Naming an element uses nothing: its loads and stores do.
                    Instr::Elem { .. }
                    | Instr::Slot { .. }
                    | Instr::Address { .. }
                    | Instr::Key { .. } => {}
                    _ => i.for_each_array(|a| add(&mut used, a)),
                }
                uses[b.index()].push(used);
                fills[b.index()].push(filled);
            }
            let mut used = BitSet::new();
            block.terminator.arrays().for_each(|a| add(&mut used, a));
            if let Terminator::Return(_) = block.terminator {
                returned.iter().for_each(|a| add(&mut used, *a));
            }
            uses[b.index()].push(used);
        }
        let mut liveness = ArrayLiveness {
            arrays: found.into_iter().collect(),
            after: vec![Vec::new(); f.block_count()],
        };
        if !liveness.arrays.is_empty() {
            liveness.flow(f, &uses, &fills);
        }
        liveness
    }

    /// Goes back over the blocks until what is used after each no longer grows.
    fn flow(&mut self, f: &Function, uses: &[Vec<BitSet>], fills: &[Vec<BitSet>]) {
        let mut before = vec![BitSet::new(); f.block_count()];
        let mut changed = true;
        while changed {
            changed = false;
            for b in f.order.iter().rev() {
                let k = b.index();
                let mut live = BitSet::new();
                for s in f[*b].successors() {
                    live.union_with(&before[s.index()]);
                }
                let (last, uses) = uses[k].split_last().expect("the terminator's");
                live.union_with(last);
                let mut after = Vec::with_capacity(uses.len());
                for (used, filled) in uses.iter().zip(&fills[k]).rev() {
                    after.push(live.clone());
                    live.subtract(filled);
                    live.union_with(used);
                }
                after.reverse();
                self.after[k] = after;
                changed |= before[k].union_with(&live);
            }
        }
    }

    /// Those that may be used after instruction `n` of the block `b`.
    pub fn after(&self, b: BlockId, n: usize) -> impl Iterator<Item = ArrayId> + '_ {
        let live = self.after[b.index()].get(n);
        let live = live.into_iter().flat_map(BitSet::iter);
        live.map(|k| self.arrays[k])
    }
}

/// The stores of a block that write every element of an array, such as those of
/// `[1, 2, 3]`, before anything uses it: nothing that it held before the first is needed.
/// Whether each is the first one, by its block and its number there.
struct Runs(FxHashMap<(BlockId, usize), bool>);

impl Runs {
    fn new(f: &Function, arrays: &Arrays, element_of: &FxHashMap<ValueId, ArrayId>) -> Runs {
        let places: FxHashMap<ValueId, Vec<Operand>> = (f.instrs())
            .filter_map(|i| Some((i.defs().next()?, constant_place(i)?)))
            .collect();
        let mut runs = FxHashMap::default();
        for (b, block) in f.each_block() {
            // What is written of each array so far, and by which stores.
            let mut open: IndexMap<ArrayId, (FxHashSet<&[Operand]>, Vec<usize>)> = IndexMap::new();
            for (n, i) in block.instrs.iter().enumerate() {
                match i {
                    Instr::Store { elem, .. } => {
                        let Some(a) = element_of.get(elem) else {
                            continue;
                        };
                        let Some(place) = places.get(elem) else {
                            open.shift_remove(a);
                            continue;
                        };
                        let (written, stores) = open.entry(*a).or_default();
                        written.insert(place);
                        stores.push(n);
                        if written.len() as u64 == arrays[*a].size() {
                            let (_, stores) = open.shift_remove(a).expect("the array's");
                            let first = stores[0];
                            runs.extend(stores.into_iter().map(|n| ((b, n), n == first)));
                        }
                    }
                    Instr::Load { elem, .. } => {
                        if let Some(a) = element_of.get(elem) {
                            open.shift_remove(a);
                        }
                    }
                    // What is written before a call must outlive it.
                    Instr::Call { .. } => open.clear(),
                    Instr::CopyArray { .. } => i.for_each_array(|a| {
                        open.shift_remove(&a);
                    }),
                    _ => {}
                }
            }
        }
        Runs(runs)
    }
}

/// Which element an element reference is, if constants say so: different ones for
/// different elements.
fn constant_place(i: &Instr) -> Option<Vec<Operand>> {
    let is_whole = |x: &Operand| match x {
        Operand::Const(Const::Number(n)) => n.is_integer(),
        _ => false,
    };
    match i {
        Instr::Elem { indices, .. } => indices.iter().all(is_whole).then(|| indices.clone()),
        Instr::Slot { index, .. } => Some(vec![Operand::Const(Const::Number(Number::Int(
            (*index).into(),
        )))]),
        Instr::Address { offset, .. } => is_whole(offset).then(|| vec![*offset]),
        Instr::Key { name, .. } => matches!(name, Operand::Const(_)).then(|| vec![*name]),
        _ => None,
    }
}
