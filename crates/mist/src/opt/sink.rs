//! Computing a value only on the paths that use it (OPTIMIZE.md O23).

use rustc_hash::FxHashMap;

use super::Context;
use crate::analysis::dominators::{Dominators, Loop, loops};
use crate::analysis::frequency::BlockFrequencies;
use crate::bits::BitSet;
use crate::ir::*;

/// The most places one operation is computed in.
const MAX_PLACES: usize = 6;
/// The least share of its runs that moving an operation must save.
const LEAST_SAVED: f64 = 0.01;

/// Moves each operation down to the nearest block that dominates its uses, where
/// that runs less often. It never grows the program.
pub fn sink(f: &mut Function, _: &Context) -> bool {
    move_down(f, 1, usize::MAX).0
}

/// [`sink`], also computing an operation in several places, of which every path
/// meets one at most. Returns the IR instructions added, at most `budget`, and
/// whether anything moved.
pub fn sink_copies(f: &mut Function, budget: usize) -> (usize, bool) {
    let (moved, added) = move_down(f, MAX_PLACES, budget);
    (added, moved)
}

/// Whether `i` only computes: it runs nowhere for its own sake.
fn is_movable(i: &Instr) -> bool {
    match i {
        Instr::Op { .. } | Instr::TextRead { .. } => true,
        Instr::Mindustry { effect, name, .. } => *effect == Effect::Pure && *name != "link",
        _ => false,
    }
}

struct Sinking<'a> {
    dom: &'a Dominators,
    loops: &'a [Loop],
    runs: Vec<f64>,
    /// The blocks each value is used in, its terminator's uses among them.
    uses: Vec<Vec<BlockId>>,
    most: usize,
    /// The blocks reached from one without coming back through another.
    reached: FxHashMap<(BlockId, BlockId), BitSet>,
}

fn move_down(f: &mut Function, most: usize, budget: usize) -> (bool, usize) {
    if f.order.len() < 2 {
        return (false, 0);
    }
    let dom = Dominators::new(f);
    let found = loops(f, &dom);
    let mut uses = vec![Vec::new(); f.value_count()];
    for b in &dom.rpo {
        let mut add = |x: Operand| {
            if let Operand::Value(v) = x
                && uses[v.index()].last() != Some(b)
            {
                uses[v.index()].push(*b);
            }
        };
        f[*b].instrs.iter().for_each(|i| i.for_each_use(&mut add));
        f[*b].terminator.for_each_use(add);
    }
    let mut sinking = Sinking {
        runs: BlockFrequencies::new(f).runs,
        dom: &dom,
        loops: &found,
        uses,
        most,
        reached: FxHashMap::default(),
    };
    let (mut moved, mut added) = (false, 0);
    // What uses a value moves before it, so that a chain moves whole.
    for b in dom.rpo.iter().rev() {
        for n in (0..f[*b].instrs.len()).rev() {
            let i = &f[*b].instrs[n];
            if !is_movable(i) {
                continue;
            }
            let defs: Vec<ValueId> = i.defs().collect();
            let Some(places) = sinking.places(f, &defs, *b) else {
                continue;
            };
            if places.len() - 1 > budget - added {
                continue;
            }
            added += places.len() - 1;
            moved = true;
            let i = f[*b].instrs.remove(n);
            sinking.put(f, &i, *b, &places);
        }
    }
    (moved, added)
}

impl Sinking<'_> {
    /// Where to compute `defs` instead of in `b`, if that runs less often.
    fn places(&mut self, f: &Function, defs: &[ValueId], b: BlockId) -> Option<Vec<BlockId>> {
        let mut uses: Vec<BlockId> = Vec::new();
        for v in defs {
            for u in &self.uses[v.index()] {
                if !uses.contains(u) {
                    uses.push(*u);
                }
            }
        }
        if uses.is_empty() || uses.contains(&b) {
            return None;
        }
        let places = self.below(f, &uses, b, b);
        let before = self.runs[b.index()];
        let is_better = self.total(&places) < before * (1.0 - LEAST_SAVED);
        (is_better && !places.contains(&b)).then_some(places)
    }

    fn total(&self, places: &[BlockId]) -> f64 {
        places.iter().map(|p| self.runs[p.index()]).sum()
    }

    /// The lowest places in `at`'s subtree for what is computed in `from` and used
    /// in `uses`, all there.
    fn below(
        &mut self,
        f: &Function,
        uses: &[BlockId],
        at: BlockId,
        from: BlockId,
    ) -> Vec<BlockId> {
        if uses.contains(&at) {
            return vec![at];
        }
        // The uses under each child of `at` in the dominator tree.
        let mut under: Vec<(BlockId, Vec<BlockId>)> = Vec::new();
        for u in uses {
            let mut child = *u;
            while self.dom.parent(child) != Some(at) {
                child = self.dom.parent(child).expect("a use below");
            }
            match under.iter_mut().find(|(c, _)| *c == child) {
                Some((_, own)) => own.push(*u),
                None => under.push((child, vec![*u])),
            }
        }
        let mut places = Vec::new();
        for (child, own) in under {
            // Not into a loop: there it would run on every lap.
            let enters = |l: &Loop| l.contains(child) && !l.contains(from);
            if self.loops.iter().any(enters) {
                return vec![at];
            }
            places.extend(self.below(f, &own, child, from));
        }
        let is_apart = |sinking: &mut Self| {
            places.iter().all(|p| {
                let reached = sinking.reached_from(f, *p, from);
                !places.iter().any(|q| p != q && reached.contains(q.index()))
            })
        };
        let is_better = places.len() == 1
            || places.len() <= self.most
                && self.total(&places) < self.runs[at.index()]
                && is_apart(self);
        if is_better { places } else { vec![at] }
    }

    /// The blocks that can run after `p` before `from` does again.
    fn reached_from(&mut self, f: &Function, p: BlockId, from: BlockId) -> &BitSet {
        self.reached.entry((p, from)).or_insert_with(|| {
            let mut seen = BitSet::new();
            let mut work: Vec<BlockId> = f[p].successors().collect();
            while let Some(b) = work.pop() {
                if b != from && seen.insert(b.index()) {
                    work.extend(f[b].successors());
                }
            }
            seen
        })
    }

    /// Puts a copy of `i`, from `b`, at the start of each of `places`.
    fn put(&mut self, f: &mut Function, i: &Instr, b: BlockId, places: &[BlockId]) {
        let defs: Vec<ValueId> = i.defs().collect();
        for (n, place) in places.iter().enumerate() {
            let mut copy = i.clone();
            if n > 0 {
                let mut sub = Substitution::default();
                copy.for_each_def_mut(|v| {
                    let new = f.add_value(f[*v]);
                    sub.insert(*v, new.into());
                    *v = new;
                });
                for v in &defs {
                    let (own, others) = (self.uses[v.index()].iter())
                        .partition(|u| self.dom.dominates(*place, **u));
                    self.uses[v.index()] = others;
                    self.uses.push(own);
                }
                for u in self.uses[self.uses.len() - defs.len()..].concat() {
                    let block = &mut f[u];
                    for i in &mut block.instrs {
                        i.map_uses(|x| replaced(&sub, x));
                    }
                    block.terminator.map_uses(|x| replaced(&sub, x));
                }
            }
            f[*place].instrs.insert(0, copy);
        }
        // What it reads is now read there, and in `b` only by what is left.
        i.for_each_use(|x| {
            let Operand::Value(v) = x else {
                return;
            };
            let mut is_left = false;
            let mut find = |y: Operand| is_left |= x == y;
            f[b].instrs.iter().for_each(|i| i.for_each_use(&mut find));
            f[b].terminator.for_each_use(&mut find);
            let uses = &mut self.uses[v.index()];
            uses.retain(|u| is_left || *u != b);
            for place in places {
                if !uses.contains(place) {
                    uses.push(*place);
                }
            }
        });
    }
}
