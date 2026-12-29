//! A static estimate of how often each block runs (CODEGEN.md G11).
//!
//! Code generation weighs its choices by how often lines run (loop layout,
//! tail duplication, the size report): DOCS §8.1 makes the instructions
//! executed the one objective. Nothing is known at compile time about the
//! world a program reads, so the estimate rests on the program's shape and on
//! what its values are likely to be (`guess`), in the manner of Wu and Larus,
//! "Static branch frequency and program profile analysis" (MICRO 1994):
//!
//! - **Edge probabilities.** A branch that ends a loop stays in it with
//!   `T / (T + 1)`, for a loop that runs `T` times: as many as it takes when it
//!   is run on its values' means, and `LOOP_TRIPS` where they aren't known. Any
//!   other branch has the chance that its test holds for values anywhere in
//!   their spreads. Where nothing is known of them, a branch out of a loop (a
//!   `break`) stays with `LOOP_EXIT_STAY`, two values are equal with `EQUAL`,
//!   and all else is even. An edge into a block that ends in `unreachable` is
//!   never taken.
//! - **Block frequencies** per call of the function: the entry runs once, each
//!   loop is solved innermost first for its header's *cyclic probability* `c`,
//!   the chance of coming back to it, so the header runs `1 / (1 - c)` times
//!   for each entry; then frequencies flow along the edges in reverse
//!   postorder, back edges left out.
//! - **Function frequencies** per run of the program: the entry function runs
//!   once, and each function as often as the blocks that call it, over the
//!   call graph from callers to callees. In a recursive cycle the calls from
//!   within are scaled so that it comes back to itself as a loop of
//!   `LOOP_TRIPS` trips does (`solve_cycle`): a function that only calls itself
//!   runs `LOOP_TRIPS` times as often as its calls from outside.
//!
//! `solve` gives the same block frequencies for any graph, by elimination:
//! code generation redirects edges (CODEGEN.md G11).
//!
//! The constants are fixed, never fitted to a benchmark: the estimate only has
//! to order the lines well, and `LOOP_TRIPS` keeps an unknown loop at the `10×`
//! of the estimate it replaces.

use indexmap::IndexMap;
use rustc_hash::FxHashMap;

use super::calls::CallGraph;
use super::dominators::{Dominators, Loop, loops};
use super::guess::Guesses;
use crate::graph::components;
use crate::intern::Name;
use crate::ir::*;
use crate::mlog::Cmp;
use crate::numbers::sum;

/// The times a loop whose trip count isn't known is taken to run.
pub const LOOP_TRIPS: f64 = 10.0;
/// The chance that a branch out of a loop other than its test stays in it (Wu
/// and Larus's loop exit heuristic).
pub const LOOP_EXIT_STAY: f64 = 0.8;
/// The chance that two values are equal when nothing is known of them (Wu and
/// Larus's opcode heuristic, which holds for 84% of such tests).
pub const EQUAL: f64 = 0.16;
/// The chance that a value passes the greatest or the least one so far, which it
/// then becomes: ever rarer, `1 / n` for the `n`th of values in no order.
pub const RECORD: f64 = 0.25;
/// The highest chance of coming back to a loop's header: a loop that never
/// leaves still runs a finite number of times by the estimate.
pub const MAX_CYCLIC: f64 = 1.0 - 1.0 / 10_000.0;

/// For each block, the chance of going on to each successor.
type Chances = Vec<Vec<(BlockId, f64)>>;

/// How often a function's blocks run for each call of it, by block.
pub struct BlockFrequencies {
    pub runs: Vec<f64>,
    /// For each block, the chance of going on to each successor.
    pub chances: Chances,
    /// For each block, the chance of each of its edges, two to one block apart.
    pub sides: Vec<[f64; 2]>,
}

impl BlockFrequencies {
    pub fn new(f: &Function) -> BlockFrequencies {
        let dom = Dominators::new(f);
        let found = loops(f, &dom);
        let (chances, sides) = chances(f, &dom, &found);
        let mut flow = Flow {
            dom: &dom,
            chances: &chances,
            cyclic: vec![0.0; f.block_count()],
        };
        for l in &found {
            let local = flow.from(l.header, |b| l.contains(b));
            let back = l.latches.iter().enumerate();
            let back = back.filter(|(n, p)| !l.latches[..*n].contains(p));
            let back = back.map(|(_, p)| local[p.index()] * flow.chance(*p, l.header));
            flow.cyclic[l.header.index()] = sum(back).min(MAX_CYCLIC);
        }
        let mut runs = flow.from(f.entry(), |_| true);
        let around = flow.cyclic[f.entry().index()];
        if around > 0.0 {
            let scale = 1.0 / (1.0 - around);
            runs.iter_mut().for_each(|x| *x *= scale);
        }
        BlockFrequencies {
            runs,
            chances,
            sides,
        }
    }
}

struct Flow<'a> {
    dom: &'a Dominators,
    chances: &'a [Vec<(BlockId, f64)>],
    /// The chance of coming back to each block that heads a loop.
    cyclic: Vec<f64>,
}

impl Flow<'_> {
    fn chance(&self, from: BlockId, to: BlockId) -> f64 {
        let chances = self.chances[from.index()].iter();
        chances
            .filter(|(b, _)| *b == to)
            .map(|(_, p)| *p)
            .next()
            .unwrap_or(0.0)
    }

    /// How often the blocks that `is_member` accepts run when `head` runs
    /// once.
    fn from(&self, head: BlockId, is_member: impl Fn(BlockId) -> bool) -> Vec<f64> {
        let mut runs = vec![0.0; self.cyclic.len()];
        runs[head.index()] = 1.0;
        for b in &self.dom.rpo {
            if *b == head || !is_member(*b) {
                continue;
            }
            let predecessors = &self.dom.predecessors[b.index()];
            let mut inflow = 0.0;
            for (n, p) in predecessors.iter().enumerate() {
                // Once each: the chances already add up two edges to one
                // block. A back edge is in the header's cyclic chance.
                if !predecessors[..n].contains(p) && !self.dom.dominates(*b, *p) {
                    inflow += runs[p.index()] * self.chance(*p, *b);
                }
            }
            runs[b.index()] = inflow / (1.0 - self.cyclic[b.index()]);
        }
        runs
    }
}

/// Which side of the branch at the end of `b`, on an order of `left` and `right`,
/// puts one in the place of the other, if one does: `if x > best { best = x; }`.
fn record(f: &Function, left: Operand, right: Operand, b: BlockId) -> Option<bool> {
    let Terminator::Branch {
        cmp,
        then,
        otherwise,
        ..
    } = &f[b].terminator
    else {
        return None;
    };
    if matches!(cmp, Cmp::Equal | Cmp::NotEqual) {
        return None;
    }
    // Each side as it arrives where they join: itself, or a block that goes on
    // there.
    let after = |e: &Edge| match &f[e.target].terminator {
        Terminator::Jump(next) => Some(next.clone()),
        _ => None,
    };
    let sides = [
        (Some(then.clone()), Some(otherwise.clone())),
        (after(then), Some(otherwise.clone())),
        (Some(then.clone()), after(otherwise)),
        (after(then), after(otherwise)),
    ];
    sides.into_iter().find_map(|(yes, no)| {
        let (yes, no) = (yes?, no?);
        if yes.target != no.target {
            return None;
        }
        // The value kept is the one that was there; the new one comes from the
        // other side.
        let both = yes.args.iter().zip(&no.args);
        let mut both = both.filter(|(y, n)| y != n);
        both.find_map(|(y, n)| {
            let is_swap = (*y, *n) == (left, right) || (*y, *n) == (right, left);
            let is_old = |x: &Operand| {
                let mut params = f.each_block().flat_map(|(_, block)| &block.params);
                x.value().is_some_and(|v| params.any(|p| *p == v))
            };
            match (is_swap, is_old(y), is_old(n)) {
                (true, false, true) => Some(true),
                (true, true, false) => Some(false),
                _ => None,
            }
        })
    })
}

/// The chance of a branch's first side: what trial runs counted, with the guess as one
/// more time through it, until it has gone each way once: a guess of 100 laps isn't
/// forgotten for a loop that the runs went through three times.
fn blend(guess: f64, tried: Tried) -> f64 {
    // What they know of a test at times, such as on the first lap, isn't typical of it.
    if tried.ways == [0, 0] || tried.is_vague {
        return guess;
    }
    let [yes, no] = tried.ways.map(f64::from);
    let rare = guess.min(1.0 - guess);
    let times = if rare > 0.0 { 1.0 / rare } else { 1.0 };
    let first = (yes + guess * times) / (yes + no + times);
    first.clamp(1.0 - MAX_CYCLIC, MAX_CYCLIC)
}

/// For each block, the chance of going to each successor, and of each edge.
fn chances(f: &Function, dom: &Dominators, found: &[Loop]) -> (Chances, Vec<[f64; 2]>) {
    // The innermost loop of each block, by its place in `found`.
    let mut innermost: Vec<Option<usize>> = vec![None; f.block_count()];
    for (k, l) in found.iter().enumerate().rev() {
        for b in l.blocks() {
            innermost[b.index()] = Some(k);
        }
    }
    let guesses = Guesses::new(f, dom, found);
    // The chance of a two-way branch's first side.
    let first = |b: BlockId, cmp: Cmp, left: Operand, right: Operand, then: BlockId, other| {
        let guessed = guesses.chance(b, cmp, left, right);
        // The innermost loop that one side leaves and the other doesn't.
        let mut around = innermost[b.index()];
        while let Some(k) = around {
            let l = &found[k];
            if l.contains(then) != l.contains(other) {
                let is_end = |b: BlockId| {
                    l.latches.contains(&b)
                        || (guesses.ends.get(&l.header)).is_some_and(|e| e.blocks.contains(&b))
                };
                // Not the header's where the test at the end tells when the loop ends.
                let is_test = is_end(b)
                    || b == l.header
                        && !(f.rotated.contains(&b)
                            && guesses.leaving.keys().any(|x| *x != b && is_end(*x)));
                let stay = if let Some(leaving) = guesses.leaving.get(&b) {
                    (leaving.stays / (leaving.stays + 1.0)).min(MAX_CYCLIC)
                } else if is_test {
                    LOOP_TRIPS / (LOOP_TRIPS + 1.0)
                } else if let Some(first) = guessed {
                    return first;
                } else {
                    LOOP_EXIT_STAY
                };
                return if l.contains(then) { stay } else { 1.0 - stay };
            }
            around = (k + 1..found.len()).find(|n| l.is_inside(&found[*n]));
        }
        // A first test, before a loop that has it at the end of its laps: it goes in as
        // often as a loop with the test at its start would.
        for (into, past, is_then) in [(then, other, true), (other, then, false)] {
            // What the loop needs may be computed on the way in.
            let next = match &f[into].terminator {
                Terminator::Jump(next) if dom.predecessors[into.index()].len() == 1 => next.target,
                _ => into,
            };
            let ends = guesses.ends.get(&into).or_else(|| guesses.ends.get(&next));
            if let Some(ends) = ends.filter(|ends| ends.out == past && !ends.blocks.contains(&b)) {
                let laps = ends.laps.map_or(LOOP_TRIPS, |laps| laps + 1.0);
                let enter = (laps / (laps + 1.0)).min(MAX_CYCLIC);
                return if is_then { enter } else { 1.0 - enter };
            }
        }
        // Whatever the values are, those before were as likely to be the best.
        if let Some(is_then) = record(f, left, right, b) {
            return if is_then { RECORD } else { 1.0 - RECORD };
        }
        guessed.unwrap_or(match cmp {
            _ if matches!(right, Operand::Const(Const::Bool(_))) => 0.5,
            Cmp::Equal => EQUAL,
            Cmp::NotEqual => 1.0 - EQUAL,
            _ => 0.5,
        })
    };
    let mut out = vec![Vec::new(); f.block_count()];
    let mut sides = vec![[1.0, 0.0]; f.block_count()];
    for b in &dom.rpo {
        let targets: Vec<BlockId> = f[*b].successors().collect();
        let shares = match targets[..] {
            [then, other] => {
                let Terminator::Branch {
                    cmp, left, right, ..
                } = &f[*b].terminator
                else {
                    unreachable!("two ways without a test");
                };
                let guess = first(*b, *cmp, *left, *right, then, other);
                let tried = f.tried.get(b.index()).copied().unwrap_or_default();
                let first = blend(guess, tried);
                [first, 1.0 - first]
            }
            _ => [1.0, 0.0],
        };
        sides[b.index()] = shares;
        // Never into a block that can't be reached.
        let live = targets.iter().zip(shares).map(|(s, share)| {
            let is_dead = matches!(f[*s].terminator, Terminator::Unreachable);
            (*s, if is_dead { 0.0 } else { share })
        });
        let total = sum(live.clone().map(|(_, p)| p));
        // Both ways stop the program: one of them runs.
        let both = total == 0.0;
        let live = live.zip(shares);
        let live = live.map(|((s, p), share)| (s, if both { share } else { p }));
        let total = if both { 1.0 } else { total };
        let chances: &mut Vec<(BlockId, f64)> = &mut out[b.index()];
        for (s, p) in live {
            match chances.iter_mut().find(|(b, _)| *b == s) {
                Some((_, sum)) => *sum += p / total,
                None => chances.push((s, p / total)),
            }
        }
    }
    (out, sides)
}

/// How often everything runs for each run of the program, by function name;
/// the entry function's is empty.
pub struct Frequencies {
    /// How often each function is called.
    pub calls: IndexMap<Name, f64>,
    pub blocks: IndexMap<Name, BlockFrequencies>,
}

impl Frequencies {
    pub fn new(program: &Program) -> Frequencies {
        let functions: IndexMap<Name, &Function> = ([(Name::default(), &program.main)].into_iter())
            .chain(program.functions.iter().map(|(name, f)| (*name, f)))
            .collect();
        let blocks: IndexMap<Name, BlockFrequencies> = (functions.iter())
            .map(|(name, f)| (*name, BlockFrequencies::new(f)))
            .collect();
        // How often each function calls each other one, for each call of it.
        let made: FxHashMap<Name, IndexMap<Name, f64>> = (functions.iter())
            .map(|(name, f)| {
                let mut made = IndexMap::new();
                for (b, block) in f.each_block() {
                    for i in &block.instrs {
                        if let Instr::Call { function, .. } = i {
                            *made.entry(*function).or_insert(0.0) += blocks[name].runs[b.index()];
                        }
                    }
                }
                (*name, made)
            })
            .collect();
        let graph = CallGraph::new(program);
        let mut calls: IndexMap<Name, f64> = functions.keys().map(|n| (*n, 0.0)).collect();
        calls[0] = 1.0;
        // `postorder` puts callees first, each cycle's members together: walk
        // it backwards, callers first. A cycle has its calls from outside by
        // the time its first member comes.
        let order: Vec<Name> = ([Name::default()].into_iter())
            .chain(graph.postorder.iter().rev().copied())
            .collect();
        let mut rest = &order[..];
        while let Some(name) = rest.first() {
            let size = (rest.iter().skip(1))
                .take_while(|n| graph.is_same_cycle(*name, **n))
                .count()
                + 1;
            let (cycle, others) = rest.split_at(size);
            rest = others;
            if graph.recursive.contains(name) {
                let outside: Vec<f64> = cycle.iter().map(|n| calls[n]).collect();
                for (n, solved) in cycle.iter().zip(solve_cycle(cycle, &outside, &made)) {
                    calls[n] = solved;
                }
            }
            for n in cycle {
                for (callee, w) in &made[n] {
                    if !cycle.contains(callee) {
                        calls[callee] += calls[n] * w;
                    }
                }
            }
        }
        Frequencies { calls, blocks }
    }
}

/// How often each function of a recursive cycle runs, given its calls from
/// outside: the calls within the cycle, scaled so that it comes back to itself
/// with the chance `(T - 1) / T` of a loop of `T = LOOP_TRIPS` trips. A
/// function that only calls itself runs `T` times as often as its calls from
/// outside.
fn solve_cycle(
    cycle: &[Name],
    outside: &[f64],
    made: &FxHashMap<Name, IndexMap<Name, f64>>,
) -> Vec<f64> {
    let within: Vec<Vec<f64>> = (cycle.iter())
        .map(|a| {
            let calls = cycle.iter().map(|b| made[a].get(b));
            calls.map(|w| w.copied().unwrap_or(0.0)).collect()
        })
        .collect();
    // The cycle's growth per call (its matrix's spectral radius), by power
    // iteration on `I + within`, which converges even when the calls go round
    // in a ring.
    let greatest = |v: &[f64]| v.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let mut v = vec![1.0; cycle.len()];
    let mut radius = 0.0;
    for _ in 0..200 {
        let w: Vec<f64> = (0..v.len())
            .map(|j| v[j] + sum(v.iter().zip(&within).map(|(x, row)| x * row[j])))
            .collect();
        let top = greatest(&w);
        if top <= 0.0 {
            break;
        }
        radius = top / greatest(&v) - 1.0;
        v = w.iter().map(|x| x / top).collect();
    }
    let scale = if radius > 1e-12 {
        (1.0 - 1.0 / LOOP_TRIPS) / radius
    } else {
        1.0
    };
    let scaled: Vec<Vec<(usize, f64)>> = (within.iter())
        .map(|row| {
            let entries = row.iter().map(|p| p * scale).enumerate();
            entries.filter(|(_, p)| *p != 0.0).collect()
        })
        .collect();
    solve_linear(&scaled, outside)
}

/// How often each node of `order` runs when `entry` runs `runs` times and
/// control goes by `chances`, exactly: each node runs as often as the flow
/// into it. The graph may be any shape (code generation redirects edges, G11):
/// its strongly connected components are solved in turn, each by elimination. A
/// component that never leaves runs as a loop at `MAX_CYCLIC` does: the edges back
/// to where it is entered lose that share, so its length doesn't matter.
///
/// Nodes are numbers below `chances.len()`; the result is by node, 0 for one
/// not in `order`.
pub fn solve(order: &[usize], chances: &[Vec<(usize, f64)>], entry: usize, runs: f64) -> Vec<f64> {
    const OUTSIDE: usize = usize::MAX;
    // By place in `order`.
    let mut place = vec![OUTSIDE; chances.len()];
    for (k, n) in order.iter().enumerate() {
        place[*n] = k;
    }
    let successors: Vec<Vec<usize>> = (order.iter())
        .map(|n| {
            // An edge never taken joins nothing.
            let taken = chances[*n].iter().filter(|(_, p)| *p > 0.0);
            let places = taken.map(|(s, _)| place[*s]);
            places.filter(|s| *s != OUTSIDE).collect()
        })
        .collect();
    let mut inflow = vec![0.0; chances.len()];
    inflow[entry] = runs;
    let mut out = vec![0.0; chances.len()];
    // The number of each node within the component being solved.
    let mut member = vec![OUTSIDE; chances.len()];
    for component in components(&successors).iter().rev() {
        let nodes: Vec<usize> = component.iter().rev().map(|k| order[*k]).collect();
        for (k, n) in nodes.iter().enumerate() {
            member[*n] = k;
        }
        let mut leaves = 0.0;
        let mut inner: Vec<Vec<(usize, f64)>> = Vec::with_capacity(nodes.len());
        for n in &nodes {
            let mut row = Vec::new();
            for (s, p) in &chances[*n] {
                if member[*s] == OUTSIDE {
                    leaves += p;
                } else {
                    row.push((member[*s], *p));
                }
            }
            inner.push(row);
        }
        let outside: Vec<f64> = nodes.iter().map(|n| inflow[*n]).collect();
        let is_cycle = nodes.len() > 1 || inner[0].iter().any(|(_, p)| *p != 0.0);
        let solved = if is_cycle {
            if leaves <= 1e-12 {
                // It never leaves: as a loop at the cap. All its nodes reach the
                // ones it is entered at, so every round loses its share there.
                for (to, p) in inner.iter_mut().flatten() {
                    if outside[*to] > 0.0 {
                        *p *= MAX_CYCLIC;
                    }
                }
            }
            solve_linear(&inner, &outside)
        } else {
            outside
        };
        for (n, runs) in nodes.iter().zip(solved) {
            out[*n] = runs;
            for (s, p) in &chances[*n] {
                if member[*s] == OUTSIDE && place[*s] != OUTSIDE {
                    inflow[*s] += runs * p;
                }
            }
        }
        for n in &nodes {
            member[*n] = OUTSIDE;
        }
    }
    out
}

/// One row of a matrix: its entries that may not be 0, by column.
type Row = Vec<(usize, f64)>;

fn entry(row: &Row, column: usize) -> f64 {
    let found = row.binary_search_by_key(&column, |(j, _)| *j);
    found.map_or(0.0, |n| row[n].1)
}

/// The `x` with `x = outside + innerᵀ x`, by Gaussian elimination; 0 where it
/// has no solution. Each row of `inner` is given by its entries that aren't 0,
/// one a column.
///
/// A block goes on to one or two others, so nearly all entries are 0 and stay
/// so: only the others are kept and worked on, in the order and with the
/// arithmetic of elimination on full rows, so the result is the same to the
/// last bit.
pub fn solve_linear(inner: &[Vec<(usize, f64)>], outside: &[f64]) -> Vec<f64> {
    let size = outside.len();
    let mut rows: Vec<Row> = (0..size).map(|n| vec![(n, 1.0)]).collect();
    for (j, entries) in inner.iter().enumerate() {
        for (n, p) in entries {
            let row = &mut rows[*n];
            match row.binary_search_by_key(&j, |(j, _)| *j) {
                Ok(at) => row[at].1 -= p,
                Err(at) => row.insert(at, (j, 0.0 - p)),
            }
        }
    }
    // The rows that have an entry in each column; the row at each place, and
    // the place of each row, as pivots swap them.
    let mut having: Vec<Vec<usize>> = vec![Vec::new(); size + 1];
    for (n, x) in outside.iter().enumerate() {
        rows[n].push((size, *x));
        for (j, _) in &rows[n] {
            having[*j].push(n);
        }
    }
    let mut at: Vec<usize> = (0..size).collect();
    let mut place = at.clone();
    for c in 0..size {
        // The largest entry, the first of equal ones.
        let mut best = c;
        let mut greatest = entry(&rows[at[c]], c).abs();
        for r in &having[c] {
            let (n, x) = (place[*r], entry(&rows[*r], c).abs());
            if n > c && (x > greatest || (x >= greatest && n < best)) {
                (best, greatest) = (n, x);
            }
        }
        at.swap(c, best);
        (place[at[c]], place[at[best]]) = (c, best);
        if greatest < 1e-12 {
            continue;
        }
        let pivot = std::mem::take(&mut rows[at[c]]);
        let by = entry(&pivot, c);
        for r in std::mem::take(&mut having[c]) {
            let x = entry(&rows[r], c);
            if r != at[c] && x != 0.0 {
                let row = std::mem::take(&mut rows[r]);
                rows[r] = subtract(&row, &pivot, x / by, |j| {
                    // Column `c` is done with.
                    if j != c {
                        having[j].push(r);
                    }
                });
            }
        }
        rows[at[c]] = pivot;
    }
    (0..size)
        .map(|n| {
            let row = &rows[at[n]];
            let by = entry(row, n);
            if by.abs() >= 1e-12 {
                (entry(row, size) / by).max(0.0)
            } else {
                0.0
            }
        })
        .collect()
}

/// `row - factor * pivot`, calling `added` with each column that `row` had no
/// entry in.
fn subtract(row: &Row, pivot: &Row, factor: f64, mut added: impl FnMut(usize)) -> Row {
    let mut out = Vec::with_capacity(row.len() + pivot.len());
    let mut left = row.iter().copied().peekable();
    for (j, y) in pivot.iter().filter(|(_, y)| *y != 0.0) {
        while let Some(x) = left.next_if(|(k, _)| k < j) {
            out.push(x);
        }
        let x = left.next_if(|(k, _)| k == j).map(|(_, x)| x);
        if x.is_none() {
            added(*j);
        }
        out.push((*j, x.unwrap_or(0.0) - factor * y));
    }
    out.extend(left);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Random;

    /// Elimination on full rows.
    fn dense(inner: &[Vec<f64>], outside: &[f64]) -> Vec<f64> {
        let size = outside.len();
        let mut a: Vec<Vec<f64>> = (0..size)
            .map(|i| {
                let row = (0..size).map(|j| f64::from(i == j) - inner[j][i]);
                row.chain([outside[i]]).collect()
            })
            .collect();
        for c in 0..size {
            let pivot = (c..size).fold(c, |best, i| {
                if a[i][c].abs() > a[best][c].abs() {
                    i
                } else {
                    best
                }
            });
            a.swap(c, pivot);
            if a[c][c].abs() < 1e-12 {
                continue;
            }
            let of_pivot = a[c].clone();
            for i in (0..size).filter(|i| *i != c) {
                let factor = a[i][c] / of_pivot[c];
                if factor != 0.0 {
                    for (x, p) in a[i].iter_mut().zip(&of_pivot) {
                        *x -= factor * p;
                    }
                }
            }
        }
        (0..size)
            .map(|i| {
                if a[i][i].abs() >= 1e-12 {
                    (a[i][size] / a[i][i]).max(0.0)
                } else {
                    0.0
                }
            })
            .collect()
    }

    #[test]
    fn skipping_zeros_solves_to_the_same_bits() {
        let mut random = Random::new(5);
        for _ in 0..400 {
            let size = 1 + random.below(29);
            let mut inner = vec![vec![0.0; size]; size];
            for row in &mut inner {
                for _ in 0..random.below(4) {
                    // Whole shares too: they make pivots that swap, tie or
                    // vanish.
                    let share = random.share();
                    row[random.below(size)] += random.choose(&[1.0, 0.5, -0.5, share]);
                }
            }
            let outside: Vec<f64> = (0..size)
                .map(|_| {
                    let any = random.share() * 100.0;
                    random.choose(&[0.0, 1.0, any])
                })
                .collect();
            let sparse: Vec<Vec<(usize, f64)>> = (inner.iter())
                .map(|row| {
                    (row.iter().copied().enumerate())
                        .filter(|(_, p)| *p != 0.0)
                        .collect()
                })
                .collect();
            assert_eq!(solve_linear(&sparse, &outside), dense(&inner, &outside));
        }
    }

    /// A loop that never leaves runs 10,000 times, however long its body is.
    #[test]
    fn an_endless_loop_runs_as_often_whatever_its_length() {
        for size in [2, 3, 50, 400] {
            let next = |n| if n + 1 == size { 1 } else { n + 1 };
            let chances: Vec<Vec<(usize, f64)>> = (0..size).map(|n| vec![(next(n), 1.0)]).collect();
            let order: Vec<usize> = (0..size).collect();
            let runs = solve(&order, &chances, 0, 1.0);
            assert!((runs[0] - 1.0).abs() < 1e-9);
            for (n, runs) in runs.iter().enumerate().skip(1) {
                assert!((runs - 10_000.0).abs() < 1e-3, "{size}, node {n}: {runs}");
            }
        }
    }

    /// Whatever the shape of the graph (code generation redirects edges), each
    /// node runs as often as the flow into it.
    #[test]
    fn the_solution_conserves_flow_on_any_graph() {
        let mut random = Random::new(11);
        for _ in 0..400 {
            let size = 1 + random.below(20);
            let mut chances = vec![Vec::new(); size];
            // The last node leaves, and any other may get there.
            for (n, row) in chances.iter_mut().enumerate().take(size - 1) {
                let (share, to) = (0.9 * random.share(), random.below(size));
                row.push((n + 1, 1.0 - share));
                if to != n + 1 {
                    row.push((to, share));
                }
            }
            let order: Vec<usize> = (0..size).collect();
            let runs = solve(&order, &chances, 0, 2.0);
            let mut inflow = vec![0.0; size];
            inflow[0] = 2.0;
            for (row, runs) in chances.iter().zip(&runs) {
                for (to, share) in row {
                    inflow[*to] += runs * share;
                }
            }
            for (runs, inflow) in runs.iter().zip(&inflow) {
                assert!((runs - inflow).abs() <= 1e-6 * inflow.max(1.0));
            }
        }
    }
}
