//! Which values are live where (STORAGE.md §7).
//!
//! Element references get no name: at run time a `load` or `store` reads the
//! offset or key operand of the `address` or `key` that made the reference, so
//! a use of a reference counts as a use of that operand, which stays live until
//! the last use.

use rustc_hash::FxHashMap;

use super::dominators::Dominators;
use crate::bits::BitSet;
use crate::ir::*;

/// Whether MLOG has a variable for `v`.
pub fn is_named(f: &Function, v: ValueId) -> bool {
    f[v].ty != Scalar::ElemRef
}

/// The values, by number, that are live around each block, by block.
pub struct Liveness {
    /// Values live on entry to a block, not counting its parameters.
    pub live_in: Vec<BitSet>,
    pub live_out: Vec<BitSet>,
    /// For each element reference, the values MLOG reads when it is used: the
    /// offset of an `address` and the block holding it, if a value, or the key
    /// of a `key`.
    carriers: FxHashMap<ValueId, Vec<ValueId>>,
}

impl Liveness {
    pub fn new(f: &Function, dom: &Dominators) -> Liveness {
        let mut live = Liveness {
            live_in: vec![BitSet::new(); f.block_count()],
            live_out: vec![BitSet::new(); f.block_count()],
            carriers: carriers(f),
        };
        let mut changed = true;
        while changed {
            changed = false;
            for b in dom.rpo.iter().rev() {
                let mut out = BitSet::new();
                for e in f[*b].terminator.edges() {
                    out.union_with(&live.live_in[e.target.index()]);
                    let passed = e.args.iter().filter_map(|a| a.value());
                    out.extend(passed.filter(|v| is_named(f, *v)).map(ValueId::index));
                }
                let before = live.before(f, &f[*b], &out);
                let k = b.index();
                if out != live.live_out[k] || before != live.live_in[k] {
                    live.live_out[k] = out;
                    live.live_in[k] = before;
                    changed = true;
                }
            }
        }
        live
    }

    /// The values live before `block`, with `out` live after it.
    fn before(&self, f: &Function, block: &Block, out: &BitSet) -> BitSet {
        let mut live = out.clone();
        self.enter_terminator(f, &block.terminator, &mut live);
        for i in block.instrs.iter().rev() {
            self.enter(f, i, &mut live);
        }
        for p in &block.params {
            live.remove(p.index());
        }
        live
    }

    /// The values live just after each instruction of `b`.
    pub fn after_each(&self, f: &Function, b: BlockId) -> Vec<BitSet> {
        let block = &f[b];
        let mut live = self.live_out[b.index()].clone();
        self.enter_terminator(f, &block.terminator, &mut live);
        let mut after = Vec::with_capacity(block.instrs.len());
        for i in block.instrs.iter().rev() {
            after.push(live.clone());
            self.enter(f, i, &mut live);
        }
        after.reverse();
        after
    }

    /// Goes back over `i`: from what is live after it to what is before.
    pub fn enter(&self, f: &Function, i: &Instr, live: &mut BitSet) {
        for d in i.defs() {
            live.remove(d.index());
        }
        i.for_each_use(|x| self.read(f, x, live));
    }

    pub fn enter_terminator(&self, f: &Function, t: &Terminator, live: &mut BitSet) {
        match t {
            Terminator::Branch { left, right, .. } => {
                self.read(f, *left, live);
                self.read(f, *right, live);
            }
            Terminator::Return(_) => t.for_each_use(|x| self.read(f, x, live)),
            // What an edge passes is live at the end already.
            Terminator::Jump(_) | Terminator::End | Terminator::Unreachable => {}
        }
    }

    /// Reads `x`, as an operand.
    pub fn read(&self, f: &Function, x: Operand, live: &mut BitSet) {
        let Some(v) = x.value() else {
            return;
        };
        if is_named(f, v) {
            live.insert(v.index());
        } else if let Some(carriers) = self.carriers.get(&v) {
            live.extend(carriers.iter().map(|v| v.index()));
        }
    }
}

fn carriers(f: &Function) -> FxHashMap<ValueId, Vec<ValueId>> {
    let mut found = FxHashMap::default();
    for i in f.instrs() {
        match i {
            Instr::Address { dest, .. } => {
                found.insert(*dest, i.uses().iter().filter_map(|x| x.value()).collect());
            }
            Instr::Key {
                dest,
                name: Operand::Value(name),
                ..
            } => {
                found.insert(*dest, vec![*name]);
            }
            _ => {}
        }
    }
    found
}
