//! Tail duplication (CODEGEN.md G10, G11): `jump L always` is replaced by a copy
//! of the lines at `L` up to their own unconditional jump (or `end`, `stop`, a
//! return), saving the jump each time it runs. The copies cost lines, so they
//! are made while the program fits, chosen by a beam search over which jumps to
//! replace.

use std::ops::Range;

use rayon::prelude::*;
use rustc_hash::FxHashMap;

use super::copies::{substituted, temporary_copy};
use super::view::View;
use super::{Cleanup, score, weigh};
use crate::analysis::frequency::solve_linear;
use crate::codegen::line::{Code, Comparison, Item, Label, Line, Role, Weights};
use crate::numbers::{is_close, round_to};

/// The most lines a jump is replaced by.
const MAX_COPY: usize = 12;
/// The states the search keeps at each step. Widths 3, 4 and 6 run every
/// benchmark program in the same number of instructions.
const WIDTH: usize = 4;
/// A safeguard on the steps of the search.
const STEPS: usize = 1_000;

/// A `jump … always` that may be replaced by a copy.
#[derive(Clone, Debug)]
pub struct Candidate {
    /// How often it runs.
    weight: f64,
    pub line: usize,
    /// The lines copied.
    segment: Range<usize>,
    /// Whether the copy ends the path: otherwise it jumps on after it.
    is_closed: bool,
}

impl Candidate {
    /// The lines it adds.
    fn cost(&self) -> isize {
        self.segment.len() as isize - isize::from(self.is_closed)
    }
}

/// The jumps that may be replaced, the most executed first.
pub fn candidates(view: &View, weights: &Weights) -> Vec<Candidate> {
    let size = view.len();
    let mut found = Vec::new();
    for (n, weight) in weigh(view, weights).into_iter().enumerate() {
        let start = view.line(n).always().and_then(|label| view.at(label));
        let Some(start) = start.filter(|start| *start < size) else {
            continue;
        };
        let longest = start..size.min(start + MAX_COPY);
        let last = longest.clone().find(|m| view.line(*m).ends);
        let segment = last.map_or(longest, |last| start..last + 1);
        if segment.contains(&n) {
            continue;
        }
        let mut candidate = Candidate {
            weight,
            line: n,
            segment,
            is_closed: last.is_some(),
        };
        // Open: the copy jumps on to the line after the segment, as often as
        // the original fell through to it. Worth it only if some jump in the
        // segment leaves it, or if it takes the line that reads a copy made
        // right before the jump.
        if !candidate.is_closed {
            let leaves = |m| view.line(m).is_jump() || !view.line(m).targets().is_empty();
            let is_worth = candidate.segment.end < size && candidate.segment.clone().any(leaves);
            if !is_worth {
                let Some(segment) = consumer(view, n, start) else {
                    continue;
                };
                candidate.segment = segment;
            }
        }
        found.push(candidate);
    }
    found.sort_by(|a, b| b.weight.total_cmp(&a.weight).then(a.line.cmp(&b.line)));
    found
}

/// The lines from `start` to the first that reads `t`, when the jump at line `n`
/// comes right after `set t x` (an edge copy into a join's block parameter) and
/// that line is the last to read this `t`. Copied in place of the jump, the line
/// reads `x` by copy propagation and the `set` goes; once no jump is left to the
/// join, the predecessor that falls into it loses its copy the same way. The copy
/// runs the same lines as the jump did, so it never runs more.
fn consumer(view: &View, n: usize, start: usize) -> Option<Range<usize>> {
    if n == 0 || view.is_leader(n) {
        return None;
    }
    let (copied, source) = temporary_copy(view.line(n - 1))?;
    for m in start..(view.len() - 1).min(start + MAX_COPY) {
        let line = view.line(m);
        let leaves = line.ends || !line.targets().is_empty();
        let is_written = |x| line.written().any(|w| w == x);
        if line.uses.contains(&copied) {
            // The last read of this copy: dead past the line, or written by it.
            let is_last = is_written(copied) || !view.is_live_after(m, copied);
            let reads_source = substituted(line, |u| (u == copied).then_some(source)).is_some();
            return (!leaves && reads_source && is_last && m != n).then_some(start..m + 1);
        }
        if leaves || line.is_jump() || is_written(copied) || is_written(source) {
            return None;
        }
    }
    None
}

/// The candidates of `order` taken in turn while they fit `room`.
fn fill<'c>(order: impl IntoIterator<Item = &'c Candidate>, mut room: isize) -> Vec<&'c Candidate> {
    let mut chosen = Vec::new();
    for c in order {
        if c.cost() <= room {
            room -= c.cost();
            chosen.push(c);
        }
    }
    chosen
}

/// Distinct sets of candidates to duplicate together, the greedy rule (most
/// executed first) first: a state of the search has one successor for each. Only
/// when the copies don't all fit is there a choice to make.
pub fn selections(found: &[Candidate], room: isize) -> Vec<Vec<&Candidate>> {
    let greedy = fill(found, room);
    if greedy.is_empty() || greedy.len() == found.len() {
        // Every copy fits: any other choice is a part of this one.
        return Vec::from_iter(Some(greedy).filter(|g| !g.is_empty()));
    }
    // Lines saved for each line spent; a closed copy of one line is free.
    let density = |c: &Candidate| c.weight / (c.cost() as f64).max(0.5);
    let mut dense: Vec<&Candidate> = found.iter().collect();
    dense.sort_by(|a, b| density(b).total_cmp(&density(a)).then(a.line.cmp(&b.line)));
    let others = found.iter().filter(|c| c.line != greedy[0].line);
    let first = greedy[..1].to_vec();
    let options = [greedy.clone(), fill(dense, room), fill(others, room), first];
    let mut out: Vec<Vec<&Candidate>> = Vec::new();
    let mut seen: Vec<Vec<usize>> = Vec::new();
    for option in options {
        let mut lines: Vec<usize> = option.iter().map(|c| c.line).collect();
        lines.sort_unstable();
        if !lines.is_empty() && !seen.contains(&lines) {
            seen.push(lines);
            out.push(option);
        }
    }
    out
}

/// The share of line `m`'s runs that go on to the next line, for a copy: all of
/// them but at a jump, where it is the next line's weight over the jump's, at
/// most all. That is exact when nothing else jumps to the next line; when
/// something does, it is too much, and the copy takes flow the next line has
/// from elsewhere (CODEGEN.md G11). Taking only what is sure to fall through was
/// tried, and ran two benchmark programs slower.
fn falls(view: &View, m: usize, weight_of: &[f64]) -> f64 {
    let line = view.line(m);
    let Some(next) = weight_of.get(m + 1) else {
        return 1.0;
    };
    if !line.is_jump() && line.targets().is_empty() {
        1.0
    } else if weight_of[m] > 0.0 {
        (next / weight_of[m]).min(1.0)
    } else {
        0.0
    }
}

/// How often each chosen copy runs: as often as its jump would have, less what
/// the copies through that jump take on the way (a copy may end at another's
/// jump, and two at each other's), solved together.
fn flows(view: &View, chosen: &[&Candidate], weight_of: &[f64]) -> Vec<f64> {
    let at: FxHashMap<usize, usize> = (chosen.iter().enumerate())
        .map(|(k, c)| (c.line, k))
        .collect();
    // What each copy takes of each jump's flow, per run of the copy.
    let inner: Vec<Vec<(usize, f64)>> = (chosen.iter())
        .map(|c| {
            let mut row = Vec::new();
            let mut share = 1.0;
            for m in c.segment.clone() {
                if let Some(j) = at.get(&m)
                    && share != 0.0
                {
                    row.push((*j, -share));
                }
                share *= falls(view, m, weight_of);
            }
            row
        })
        .collect();
    let outside: Vec<f64> = chosen.iter().map(|c| weight_of[c.line]).collect();
    solve_linear(&inner, &outside)
}

/// The items of `view` with each chosen jump replaced by a copy of its target's
/// lines, the weights kept true (CODEGEN.md G11).
///
/// A copy runs as often as the jump did, and each of its lines as often as the
/// copy gets that far: past each conditional jump, as often as the original
/// falls through it. The lines it copies run that much less often, since the
/// jump no longer reaches them. Where a line's weight is no longer its label's,
/// it gets a label of its own. So the score stays the estimate of the
/// instructions the program runs: a closed copy saves its jump, an open one the
/// jump whenever it leaves early. A copied line never runs more often than its
/// original had left, so a copy never raises the estimate.
///
/// A chosen jump may end another's copied lines, whose copy then takes part of
/// its flow: that copy is made first, and the jump's own copy runs only as often
/// as what is left; copies that end at each other's jumps take their flows
/// together.
pub fn duplicated(view: &View, chosen: &[&Candidate], weights: &mut Weights) -> Vec<Item> {
    let weight_of = weigh(view, weights);
    // The weight each original line should have.
    let mut left = weight_of.clone();
    let flows = flows(view, chosen, &weight_of);
    let mut pending: Vec<usize> = (0..chosen.len()).collect();
    pending.sort_unstable_by_key(|k| chosen[*k].line);
    // For each line replaced, the copy: each line with its weight.
    let mut copies: FxHashMap<usize, Vec<(Item, f64)>> = FxHashMap::default();
    // The labels that open copies go on to, by the line after.
    let mut resume: FxHashMap<usize, Vec<Label>> = FxHashMap::default();
    while !pending.is_empty() {
        // A jump that no pending copy ends, if there is one.
        let is_free = |k: &usize| {
            let others = pending.iter().filter(|other| *other != k);
            (others.into_iter()).all(|other| chosen[*other].segment.end - 1 != chosen[*k].line)
        };
        let next = pending.iter().position(is_free).unwrap_or(0);
        let k = pending.remove(next);
        let c = chosen[k];
        let mut copy = Vec::with_capacity(c.segment.len() + 1);
        let mut running = flows[k].min(left[c.line]);
        for m in c.segment.clone() {
            // Never more than the original has left: where the weights aren't
            // consistent (a recursive function's calls), the copy takes what
            // there is, and the jump it replaces is saved.
            running = running.min(left[m]);
            copy.push((copied(view, m), running));
            left[m] -= running;
            running *= falls(view, m, &weight_of);
        }
        if !c.is_closed {
            let after = weights.label();
            copy.push((Line::jump(after, None).into(), running));
            resume.entry(c.segment.end).or_default().push(after);
        }
        copies.insert(c.line, copy);
    }
    let mut new = Vec::with_capacity(view.items.len() + chosen.len() * MAX_COPY);
    let mut current = 1.0;
    let mut n = 0;
    for item in &view.items {
        if let Item::Label(label) = item {
            current = weights.get(*label).unwrap_or(current);
            new.push(item.clone());
            continue;
        }
        for label in resume.get(&n).into_iter().flatten() {
            new.push(Item::Label(*label));
        }
        let mut place = |item: Item, weight: f64| {
            if !is_close(current, weight) {
                current = weight;
                new.push(Item::Label(weights.weighed(weight)));
            }
            new.push(item);
        };
        match copies.remove(&n) {
            Some(copy) => copy
                .into_iter()
                .for_each(|(item, weight)| place(item, weight)),
            None => place(item.clone(), left[n]),
        }
        n += 1;
    }
    new
}

/// A copy of line `m`: the same line, but for its role.
fn copied(view: &View, m: usize) -> Item {
    let line = view.shared_line(m);
    if line.role == Role::None {
        Item::Line(line.clone())
    } else {
        Line::clone(line).with_role(Role::None).into()
    }
}

/// The program's lines, and the labels that something names, numbered in order:
/// two states with one signature are the same program, whatever their labels.
type Signature = Vec<usize>;

fn signature(view: &View) -> Signature {
    const LABEL: usize = 0;
    const LINE: usize = 1;
    let mut numbers: FxHashMap<Label, usize> = FxHashMap::default();
    for label in view.lines().flat_map(Line::labels) {
        numbers.insert(label, usize::MAX);
    }
    let mut count = 0;
    for item in &view.items {
        if let Item::Label(label) = item
            && let Some(number) = numbers.get_mut(label)
        {
            *number = count;
            count += 1;
        }
    }
    let mut out = Vec::with_capacity(view.items.len() * 6);
    for item in &view.items {
        match item {
            Item::Label(label) => {
                out.push(LABEL);
                out.push(numbers.get(label).copied().unwrap_or(usize::MAX));
            }
            Item::Line(line) => {
                out.extend([LINE, line.kind as usize]);
                out.extend(line.tokens().iter().map(|t| t.as_ptr() as usize));
                if let Code::Jump { test, .. } = line.code {
                    out.push(match test.map(|t| t.cmp) {
                        None => 0,
                        Some(Comparison::Strict) => 1,
                        Some(Comparison::Cmp(cmp)) => 2 + cmp as usize,
                    });
                }
                if line.tokens().is_empty() {
                    out.extend(line.dest.map(|t| t.as_ptr() as usize));
                    out.extend(line.uses.iter().map(|t| t.as_ptr() as usize));
                }
                out.extend(line.labels().map(|l| numbers[&l]));
            }
        }
    }
    out
}

/// How a state ranks: by the estimate, rounded so that sums taken in different
/// orders tie, then by *more* lines, then in the order they were made. On equal
/// estimates the program with more copies wins: a copy the estimate gives
/// nothing may still save its jump, and a trade is never refused only for its
/// size (OPTIMIZE.md O1).
#[derive(Clone, Copy, PartialEq, PartialOrd)]
struct Rank(f64, isize, usize);

struct State {
    view: View,
    rank: Rank,
    /// Whether only the greedy rule chose its copies.
    is_greedy: bool,
    signature: Signature,
    /// Whether no copy fits any more.
    is_done: bool,
}

/// Tail duplication as a beam search. Each state is a cleaned-up program; its
/// successors are the program with each of [`selections`] duplicated, then
/// cleaned up, all of them at once on threads. The best distinct ones by the
/// estimated instructions executed (which [`duplicated`] keeps true) go on. The
/// greedy line of states always keeps its place, so the result never runs more
/// than greedy duplication's by the estimate; the best state seen is kept. Copies
/// are made in order and states are compared in order, so threads never change
/// the result.
pub fn search(view: View, limit: usize, weights: &mut Weights, cleanup: &Cleanup<'_>) -> Vec<Item> {
    let mut made = 0;
    let mut state = |view: View, weights: &Weights, is_greedy| {
        let (estimate, lines) = score(&view.items, weights);
        made += 1;
        State {
            rank: Rank(round_to(estimate, 6), -(lines as isize), made),
            signature: Vec::new(),
            is_greedy,
            is_done: false,
            view,
        }
    };
    let mut first = state(view, weights, true);
    first.signature = signature(&first.view);
    let mut best = (first.rank, first.view.items.clone());
    let mut beam = vec![first];
    for _ in 0..STEPS {
        let mut pool = Vec::new();
        let mut new = Vec::new();
        for mut s in beam {
            if !s.is_done {
                let found = candidates(&s.view, weights);
                let room = limit as isize - s.view.len() as isize;
                let options = selections(&found, room);
                for (n, chosen) in options.iter().enumerate() {
                    let items = duplicated(&s.view, chosen, weights);
                    new.push((items, s.is_greedy && n == 0));
                }
                s.is_done = options.is_empty();
            }
            if s.is_done {
                pool.push(s);
            }
        }
        let known: &Weights = weights;
        let finished: Vec<(View, Signature, bool)> = (new.into_par_iter())
            .map(|(items, is_greedy)| {
                let view = cleanup.run(View::new(items), false, known);
                let signature = signature(&view);
                (view, signature, is_greedy)
            })
            .collect();
        for (view, signature, is_greedy) in finished {
            pool.push(State {
                signature,
                ..state(view, weights, is_greedy)
            });
        }
        pool.sort_by(|a, b| a.rank.partial_cmp(&b.rank).expect("no NaN"));
        let mut distinct: Vec<State> = Vec::new();
        for s in pool {
            match distinct.iter_mut().find(|k| k.signature == s.signature) {
                Some(kept) => kept.is_greedy |= s.is_greedy,
                None => distinct.push(s),
            }
        }
        let greedy = distinct.iter().position(|s| s.is_greedy);
        let last = greedy.filter(|n| *n >= WIDTH).map(|n| distinct.remove(n));
        distinct.truncate(WIDTH);
        if let Some(greedy) = last {
            distinct[WIDTH - 1] = greedy;
        }
        beam = distinct;
        if let Some(s) = beam.iter().find(|s| s.rank < best.0) {
            best = (s.rank, s.view.items.clone());
        }
        if beam.iter().all(|s| s.is_done) {
            break;
        }
    }
    best.1
}
