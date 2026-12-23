//! Copying the bodies of loops (OPTIMIZE.md O12, O19).

use rustc_hash::{FxHashMap, FxHashSet};

use crate::analysis::dominators::{Dominators, Loop, loops};
use crate::analysis::trips::trip_count;
use crate::ir::*;

fn size(f: &Function, l: &Loop) -> usize {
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
        close(f, &l, &dom);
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
struct Copies {
    /// The loop's own blocks, in the function's order.
    originals: Vec<BlockId>,
    /// The first copy's header.
    header: BlockId,
    blocks: Vec<BlockId>,
}

impl Copies {
    fn new(f: &mut Function, l: &Loop, n: usize) -> Copies {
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

/// The blocks outside `l` where a value defined in it can arrive from more than
/// one copy of the loop, or along more than one way out of it: the blocks the
/// loop exits to, and their iterated dominance frontier.
fn exit_joins(f: &Function, l: &Loop, dom: &Dominators) -> FxHashSet<BlockId> {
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
    let is_outside = |b: &BlockId| !l.contains(*b);
    let mut work: Vec<BlockId> = (l.blocks())
        .flat_map(|b| f[b].successors())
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

/// The parameters that carry values out of a loop.
struct Closing<'a> {
    l: &'a Loop,
    dom: &'a Dominators,
    joins: FxHashSet<BlockId>,
    /// The parameter that holds each value from each join on.
    passed: FxHashMap<(BlockId, ValueId), ValueId>,
    /// The parameters that no edge passes yet.
    work: Vec<(BlockId, ValueId)>,
}

impl Closing<'_> {
    /// What holds `v` in `b`: the parameter of the nearest join that dominates
    /// `b`. There is one below `v`'s own block, as every way out of the loop
    /// starts at a join.
    fn at(&mut self, f: &mut Function, b: BlockId, v: ValueId) -> ValueId {
        let mut x = b;
        while !self.joins.contains(&x) {
            if self.l.contains(x) {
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

/// Makes every value defined in the loop and used outside it reach its uses
/// through parameters of the blocks the loop exits to, so that copies of the
/// loop can each pass their own. Where ways out of the loop join again, as
/// after a `break` that does something first, the joining block gets a
/// parameter too. `f` has no unreachable blocks.
fn close(f: &mut Function, l: &Loop, dom: &Dominators) {
    let mut is_inside = vec![false; f.value_count()];
    for b in l.blocks() {
        let block = &f[b];
        let defined = block.instrs.iter().flat_map(Instr::defs);
        for v in defined.chain(block.params.iter().copied()) {
            is_inside[v.index()] = true;
        }
    }
    let mut needs: Vec<(BlockId, Vec<ValueId>)> = Vec::new();
    for b in dom.rpo.iter().filter(|b| !l.contains(**b)) {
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
        l,
        dom,
        joins: exit_joins(f, l, dom),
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

/// The most IR instructions repeating one loop's body may add.
const MAX_SHIFT: usize = 64;

/// After how many passes each value the loop hands from one of its variables to
/// another is back where it started: 2 for `a, b = b, a % b`, 3 for
/// `a, b, c = b, c, a + b + c`, and 1 when none is handed on.
fn period(f: &Function, l: &Loop) -> usize {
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

fn least_common_multiple(a: usize, b: usize) -> usize {
    let (mut x, mut y) = (a, b);
    while y != 0 {
        (x, y) = (y, x % y);
    }
    (a / x).saturating_mul(b)
}

/// Repeats the body of each innermost loop that hands values from one variable
/// to another, so that no pass has to copy them: in the copies, the variables
/// trade places instead (O19). Returns the IR instructions added. `f` has no
/// unreachable blocks.
pub fn repeat_shifting(f: &mut Function, budget: usize) -> usize {
    let mut total = 0;
    let mut dom = Dominators::new(f);
    let found = loops(f, &dom);
    for l in &found {
        if (found.iter()).any(|other| other.header != l.header && l.contains(other.header)) {
            continue;
        }
        let n = period(f, l) - 1;
        let cost = n.saturating_mul(size(f, l));
        if n == 0 || cost > MAX_SHIFT.min(budget.saturating_sub(total)) {
            continue;
        }
        if total > 0 {
            // The loops before this one changed the blocks around it; its own
            // are the same.
            dom = Dominators::new(f);
        }
        close(f, l, &dom);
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
