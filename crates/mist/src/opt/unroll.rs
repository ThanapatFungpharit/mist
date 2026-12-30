//! Copying the bodies of loops (OPTIMIZE.md O12, O19).

use rustc_hash::{FxHashMap, FxHashSet};

use super::sccp::lap;
use crate::analysis::dominators::{Dominators, Loop, loops};
use crate::analysis::fold::is_constant;
use crate::analysis::trips::trip_count;
use crate::bits::BitSet;
use crate::ir::*;

/// The IR instructions of a loop, each block's terminator among them.
pub(super) fn size(f: &Function, l: &Loop) -> usize {
    l.blocks().map(|b| f[b].instrs.len() + 1).sum()
}

/// Unrolls one loop of `f` with a constant trip count whose copies cost at
/// most `budget` IR instructions, innermost first (O12). Returns the
/// instructions added, 0 when nothing was unrolled.
///
/// A trade of size for speed (DOCS §8.1): the copies run no test, no counter
/// step and no back jump, and with the counter a constant in each copy,
/// constant folding, load and store elimination and storage selection see
/// constant indices. The compiler shrinks the budget when the program would not
/// fit a processor.
///
/// The loop is *peeled* `n` times: copy `k` of its blocks takes the place of
/// iteration `k`, its back edges going to copy `k + 1`, and the last copy's
/// back edges going to the original loop. Everything else, `break` and
/// `continue` included, keeps its meaning, because each copy is the loop's own
/// code. The counter enters each copy as a constant, so sparse conditional
/// constant propagation folds every test, and the original loop, whose test now
/// fails on entry, becomes unreachable.
pub fn unroll(f: &mut Function, budget: usize) -> usize {
    let dom = Dominators::new(f);
    for l in loops(f, &dom) {
        let Some(n) = trip_count(f, &dom, &l).filter(|n| *n > 0) else {
            continue;
        };
        let cost = n * size(f, &l);
        if cost > budget {
            continue;
        }
        let entry = l.entry(f, &dom).expect("a loop with a trip count");
        close(f, l.numbers(), &dom);
        let copies = Copies::new(f, &l, n);
        f.edge_mut(entry).target = copies.header;
        let at = f.order.iter().position(|b| *b == copies.originals[0]);
        let at = at.expect("a block of the function");
        f.order.splice(at..at, copies.blocks);
        return cost;
    }
    0
}

/// Copies of a loop, each going on to the next, and the last to the loop
/// itself.
pub(super) struct Copies {
    /// The loop's own blocks, in the function's order.
    pub originals: Vec<BlockId>,
    /// The first copy's header.
    pub header: BlockId,
    /// Every copy's blocks, a copy after the other, each in the order of
    /// `originals`.
    pub blocks: Vec<BlockId>,
}

impl Copies {
    pub fn new(f: &mut Function, l: &Loop, n: usize) -> Copies {
        let originals: Vec<BlockId> = f.order.iter().copied().filter(|b| l.contains(*b)).collect();
        let copies: Vec<Vec<BlockId>> = (0..n).map(|_| f.clone_blocks(&originals)).collect();
        let header = originals.iter().position(|b| *b == l.header);
        let header = header.expect("the loop's header");
        for (k, blocks) in copies.iter().enumerate() {
            let next = copies.get(k + 1).map_or(l.header, |copy| copy[header]);
            let to: FxHashMap<BlockId, BlockId> = (originals.iter().copied())
                .zip(blocks.iter().copied())
                .chain([(l.header, next)])
                .collect();
            for b in blocks {
                for e in f[*b].terminator.edges_mut() {
                    e.target = to.get(&e.target).copied().unwrap_or(e.target);
                }
            }
        }
        Copies {
            originals,
            header: copies[0][header],
            blocks: copies.concat(),
        }
    }
}

/// The blocks outside of those of `region` where a value defined in it can arrive from
/// more than one copy of the region, or along more than one way out of it: the blocks
/// it exits to, and their iterated dominance frontier.
fn exit_joins(f: &Function, region: &BitSet, dom: &Dominators) -> FxHashSet<BlockId> {
    let mut frontier: Vec<Vec<BlockId>> = vec![Vec::new(); f.block_count()];
    for b in &dom.rpo {
        let predecessors = &dom.predecessors[b.index()];
        if predecessors.len() < 2 {
            continue;
        }
        for p in predecessors {
            let mut x = Some(*p);
            while let Some(above) = x.filter(|x| Some(*x) != dom.parent(*b)) {
                frontier[above.index()].push(*b);
                x = dom.parent(above);
            }
        }
    }
    let is_outside = |b: &BlockId| !region.contains(b.index());
    let mut work: Vec<BlockId> = (region.iter())
        .flat_map(|b| f[BlockId::from(b)].successors())
        .filter(is_outside)
        .collect();
    let mut joins = FxHashSet::default();
    while let Some(b) = work.pop() {
        if joins.insert(b) {
            work.extend(frontier[b.index()].iter().copied().filter(is_outside));
        }
    }
    joins
}

/// The parameters that carry values out of a region.
struct Closing<'a> {
    region: &'a BitSet,
    dom: &'a Dominators,
    joins: FxHashSet<BlockId>,
    /// The parameter that holds each value from each join on.
    passed: FxHashMap<(BlockId, ValueId), ValueId>,
    /// The parameters that no edge passes yet.
    work: Vec<(BlockId, ValueId)>,
}

impl Closing<'_> {
    /// What holds `v` in `b`: the parameter of the nearest join that dominates
    /// `b`. There is one below `v`'s own block, as every way out of the
    /// region starts at a join.
    fn at(&mut self, f: &mut Function, b: BlockId, v: ValueId) -> ValueId {
        let mut x = b;
        while !self.joins.contains(&x) {
            if self.region.contains(x.index()) {
                return v;
            }
            x = self.dom.parent(x).expect("a join above");
        }
        *self.passed.entry((x, v)).or_insert_with(|| {
            self.work.push((x, v));
            f.add_value(f[v])
        })
    }
}

/// Makes every value defined in `region`, a loop or one block, and used outside it
/// reach its uses through parameters of the blocks it exits to, so that copies of
/// it can each pass their own. Where ways out of it join again, as after a `break`
/// that does something first, the joining block gets a parameter too. `f` has no
/// unreachable blocks.
pub(super) fn close(f: &mut Function, region: &BitSet, dom: &Dominators) {
    let mut is_inside = vec![false; f.value_count()];
    for b in region.iter() {
        let block = &f[BlockId::from(b)];
        let defined = block.instrs.iter().flat_map(Instr::defs);
        for v in defined.chain(block.params.iter().copied()) {
            is_inside[v.index()] = true;
        }
    }
    let mut needs: Vec<(BlockId, Vec<ValueId>)> = Vec::new();
    for b in dom.rpo.iter().filter(|b| !region.contains(b.index())) {
        let mut used = Vec::new();
        for_each_use(&f[*b], |x| {
            if let Operand::Value(v) = x
                && is_inside[v.index()]
                && !used.contains(&v)
            {
                used.push(v);
            }
        });
        if !used.is_empty() {
            needs.push((*b, used));
        }
    }
    if needs.is_empty() {
        return;
    }
    let mut closing = Closing {
        region,
        dom,
        joins: exit_joins(f, region, dom),
        passed: FxHashMap::default(),
        work: Vec::new(),
    };
    for (b, used) in needs {
        let sub: Substitution = (used.into_iter())
            .map(|v| (v, closing.at(f, b, v).into()))
            .collect();
        let block = &mut f[b];
        for i in &mut block.instrs {
            i.map_uses(|x| replaced(&sub, x));
        }
        block.terminator.map_uses(|x| replaced(&sub, x));
    }
    while let Some((b, v)) = closing.work.pop() {
        let param = closing.passed[&(b, v)];
        f[b].params.push(param);
        let mut predecessors = dom.predecessors[b.index()].clone();
        predecessors.dedup();
        for p in predecessors {
            for n in 0..f[p].terminator.edges().count() {
                if f.edge((p, n)).target == b {
                    let x = closing.at(f, p, v);
                    f.edge_mut((p, n)).args.push(x.into());
                }
            }
        }
    }
}

fn for_each_use(block: &Block, mut f: impl FnMut(Operand)) {
    for i in &block.instrs {
        i.for_each_use(&mut f);
    }
    block.terminator.for_each_use(f);
}

/// The most IR instructions repeating one loop's body may add, to copy nothing
/// and to make constants of values that cycle.
const MAX_SHIFT: usize = 64;
const MAX_CYCLED: usize = 200;

/// After how many passes each value the loop hands from one of its variables to
/// another is back where it started: 2 for `a, b = b, a % b`, 3 for
/// `a, b, c = b, c, a + b + c`, and 1 when none is handed on.
pub(super) fn period(f: &Function, l: &Loop) -> usize {
    let params = &f[l.header].params;
    let edges: Vec<&Edge> = (l.latches.iter())
        .flat_map(|p| f[*p].terminator.edges())
        .filter(|e| e.target == l.header)
        .collect();
    // The parameter that each one's next value comes from, if every pass hands
    // it the same other one.
    let after: Vec<Option<usize>> = (0..params.len())
        .map(|k| {
            let arg = edges[0].args[k];
            let from = params.iter().position(|p| arg == Operand::Value(*p))?;
            (from != k && edges.iter().all(|e| e.args[k] == arg)).then_some(from)
        })
        .collect();
    let mut period = 1;
    for k in 0..params.len() {
        // It takes the next one's value, and so on: until a value the pass
        // computes, or around.
        let (mut length, mut x) = (1, k);
        while let Some(next) = after[x]
            && length <= params.len()
        {
            x = next;
            if x == k {
                break;
            }
            length += 1;
        }
        let is_kept = (edges.iter()).all(|e| e.args[x] == Operand::Value(params[x]));
        if after[k].is_some() && length <= params.len() && !is_kept {
            period = least_common_multiple(period, length);
        }
    }
    period
}

pub(super) fn least_common_multiple(a: usize, b: usize) -> usize {
    let (mut x, mut y) = (a, b);
    while y != 0 {
        (x, y) = (y, x % y);
    }
    (a / x).saturating_mul(b)
}

/// The most laps after which values are looked for to be back where they were.
const MAX_CYCLE: usize = 16;

/// How a loop's values repeat from lap to lap.
pub(super) struct Cycle {
    /// The laps after which they are back where they started.
    pub laps: usize,
    /// The operations and tests settled on each lap, on average, once the body is
    /// written that many times.
    pub saved: f64,
}

/// The cycle of the header's parameters that start as constants and come back to
/// them, as `up = not up` does after two laps and `k = (k + 1) % 3` after three.
pub(super) fn cycle(f: &Function, l: &Loop, entry: (BlockId, usize)) -> Option<Cycle> {
    let start = f.edge(entry).args.iter();
    let mut state: Vec<Option<Operand>> = start.map(|x| is_constant(*x).then_some(*x)).collect();
    // Without those found not to come back, the others may not either.
    'simulated: while state.iter().any(Option::is_some) {
        let mut seen = vec![state.clone()];
        let mut settled = 0;
        for laps in 1..=MAX_CYCLE {
            let mut lap = lap(f, l, &seen[laps - 1]);
            settled += lap.settled;
            let mut is_lost = false;
            for (known, next) in state.iter_mut().zip(&mut lap.next) {
                if known.is_none() {
                    *next = None;
                } else if next.is_none() {
                    *known = None;
                    is_lost = true;
                }
            }
            if is_lost {
                continue 'simulated;
            }
            if lap.next == state {
                let saved = settled as f64 / laps as f64;
                return (laps > 1 && settled > 0).then_some(Cycle { laps, saved });
            }
            seen.push(lap.next);
        }
        let before = state.clone();
        for (k, known) in state.iter_mut().enumerate() {
            if !seen[1..].iter().any(|then| then[k] == *known) {
                *known = None;
            }
        }
        if state == before {
            return None;
        }
    }
    None
}

/// Repeats the body of each innermost loop that hands values from one variable
/// to another, so that no pass has to copy them: in the copies, the variables
/// trade places instead (O19). With `cycles`, also of those whose values come back
/// to where they were, which are then constants in each copy (O21). Returns the IR
/// instructions added. `f` has no unreachable blocks.
pub fn repeat_shifting(f: &mut Function, budget: usize, cycles: bool) -> usize {
    let mut total = 0;
    let mut dom = Dominators::new(f);
    let found = loops(f, &dom);
    for l in &found {
        if (found.iter()).any(|other| other.header != l.header && l.contains(other.header)) {
            continue;
        }
        let size = size(f, l);
        let room = budget.saturating_sub(total);
        let fits = |n: usize, most: usize| (n - 1).saturating_mul(size) <= most.min(room);
        let shift = Some(period(f, l)).filter(|n| fits(*n, MAX_SHIFT));
        let entry = l.entry(f, &dom).filter(|_| cycles && fits(2, MAX_CYCLED));
        let cycle = entry.and_then(|entry| cycle(f, l, entry));
        let cycle = cycle.map(|c| c.laps).filter(|n| fits(*n, MAX_CYCLED));
        let n = match (shift.unwrap_or(1), cycle) {
            (a, None) => a,
            (a, Some(b)) => Some(least_common_multiple(a, b))
                .filter(|n| fits(*n, MAX_CYCLED))
                .unwrap_or(b),
        };
        if n == 1 {
            continue;
        }
        let n = n - 1;
        let cost = n * size;
        if total > 0 {
            // The loops before this one changed the blocks around it; its own
            // are the same.
            dom = Dominators::new(f);
        }
        close(f, l.numbers(), &dom);
        // The copies go in the loop's back edges.
        let copies = Copies::new(f, l, n);
        for b in &l.latches {
            for e in f[*b].terminator.edges_mut() {
                if e.target == l.header {
                    e.target = copies.header;
                }
            }
        }
        let last = copies.originals.last();
        let at = f.order.iter().position(|b| Some(b) == last);
        let at = at.expect("a block of the function") + 1;
        f.order.splice(at..at, copies.blocks);
        total += cost;
    }
    total
}
