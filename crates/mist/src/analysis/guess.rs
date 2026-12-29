//! A guess of the values a function computes, for the estimate of how often its
//! blocks run (CODEGEN.md G11).
//!
//! Each number gets a *spread*: an interval it is taken to lie in, anywhere in it
//! as likely. It is a guess and not a fact, unlike a range (`ranges`): nothing may
//! rely on it for what the program does. Spreads follow from constants, `%`,
//! `rand`, counts such as `@links`, and the counters of loops; what the world or an
//! array gives has none.
//!
//! A loop is run on its values' means to see when its tests leave it: a few laps
//! for a counter, which goes on in a straight line, and all of them for `n /= 10`,
//! `d * d <= n` or Euclid's algorithm.

use rustc_hash::{FxHashMap, FxHashSet};

use super::dominators::{Dominators, Loop};
use super::fold::number_of;
use super::ranges::{apply, constant_range, integral_values, mirrored, narrow, rand_range};
use crate::ir::*;
use crate::mlog::{Cmp, OpKind, Value as Mlog, evaluate};

/// What a count of the world is taken to be, on average: `@links`.
pub const COUNT: f64 = 10.0;
/// The laps a loop is run for, to see when it ends.
const MAX_LAPS: usize = 1_000;
/// The laps after which a test that moves in a straight line is taken to go on.
const STRAIGHT: usize = 3;
/// How many operations back a value is worked out.
const DEPTH: u32 = 24;
/// How many tests before a block are looked at. In a chain of thousands, all of them for
/// each would take time for the square of its length.
const MAX_FACTS: usize = 64;
/// The least chance of a side: a spread is only a guess.
const LEAST: f64 = 0.01;
/// A proven range wider than this says nothing of where its values lie.
const WIDEST: f64 = 65_536.0;

/// How a value is made.
#[derive(Clone, Copy)]
enum Made<'a> {
    Instr(&'a Instr),
    /// Parameter `.0` of the block.
    Param(usize),
}

/// How a branch leaves a loop.
#[derive(Clone, Copy)]
pub struct Leaving {
    /// How many times it stays before it leaves.
    pub stays: f64,
}

/// The test at the end of a loop's laps.
pub struct Ends {
    pub blocks: Vec<BlockId>,
    pub out: BlockId,
    /// How many times it stays, if that is known.
    pub laps: Option<f64>,
}

pub struct Guesses<'a> {
    f: &'a Function,
    dom: &'a Dominators,
    loops: &'a [Loop],
    made: Vec<Option<(BlockId, Made<'a>)>>,
    integral: Vec<bool>,
    spreads: Vec<Option<Range>>,
    /// The values that say how long a counter runs. One that is unknown is taken to
    /// be a count.
    counts: FxHashSet<ValueId>,
    /// The branches known to end a loop, by their block.
    pub leaving: FxHashMap<BlockId, Leaving>,
    /// The blocks that test whether a loop goes on at the end of a lap, each with where
    /// they leave to, by the loop's header: the loop has no test at its start.
    pub ends: FxHashMap<BlockId, Ends>,
    /// Where each counter stands once its loop's test ends it.
    stopped: FxHashMap<ValueId, Range>,
}

/// A branch that every lap of a loop comes to and that may leave it, or the copies of
/// one, of which every lap comes to one (OPTIMIZE.md O26).
struct Exit {
    blocks: Vec<BlockId>,
    /// The loop goes on while `left cmp right`, by block.
    cmp: Cmp,
    left: Vec<Operand>,
    right: Vec<Operand>,
    /// Where it leaves to.
    out: BlockId,
    /// `left - right` on each lap so far, while both are known.
    gaps: Vec<f64>,
}

impl<'a> Guesses<'a> {
    pub fn new(f: &'a Function, dom: &'a Dominators, loops: &'a [Loop]) -> Guesses<'a> {
        let mut made = vec![None; f.value_count()];
        for (b, block) in f.each_block() {
            for (n, p) in block.params.iter().enumerate() {
                made[p.index()] = Some((b, Made::Param(n)));
            }
            for i in &block.instrs {
                for v in i.defs() {
                    made[v.index()] = Some((b, Made::Instr(i)));
                }
            }
        }
        let mut guesses = Guesses {
            f,
            dom,
            loops,
            made,
            integral: integral_values(f),
            spreads: vec![None; f.value_count()],
            counts: FxHashSet::default(),
            leaving: FxHashMap::default(),
            ends: FxHashMap::default(),
            stopped: FxHashMap::default(),
        };
        guesses.counts = guesses.counts();
        let headed: FxHashMap<BlockId, &Loop> = loops.iter().map(|l| (l.header, l)).collect();
        for b in &dom.rpo {
            if let Some(l) = headed.get(b) {
                guesses.enter(l);
            } else {
                for (n, p) in f[*b].params.iter().enumerate() {
                    let found = guesses.joined(*b, n, |_| true);
                    let found = found.or_else(|| guesses.count(*p));
                    guesses.spreads[p.index()] = guesses.within_proven(*p, found);
                }
            }
            for i in &f[*b].instrs {
                guesses.instruction(i, *b);
            }
        }
        guesses
    }

    /// `guess`, cut to what `v` is proven to be. A range alone is no guess: it was
    /// widened until it held, and may end far from every value.
    fn within_proven(&self, v: ValueId, guess: Option<Range>) -> Option<Range> {
        let (guess, Some(proven)) = (guess?, self.f[v].range) else {
            return guess;
        };
        let (lo, hi) = (guess.lo.max(proven.lo), guess.hi.min(proven.hi));
        Range::checked(lo, hi, guess.integer || proven.integer)
    }

    /// The spread of `x` in `b`, or else the range it is proven to have where
    /// that says something: enough to compare it, not to count laps with. A
    /// parameter's range is the one that was widened.
    fn compared(&self, x: Operand, b: BlockId) -> Option<Range> {
        let found = self.spread_in(x, b);
        let Operand::Value(v) = x else {
            return found;
        };
        found.or_else(|| {
            let (_, Made::Instr(_)) = self.made[v.index()]? else {
                return None;
            };
            let proven = self.f[v].range.filter(|r| r.hi - r.lo <= WIDEST)?;
            Some(self.narrowed(proven, x, b))
        })
    }

    /// What the blocks `is_from` accepts pass to parameter `n` of `b`.
    fn joined(&self, b: BlockId, n: usize, is_from: impl Fn(BlockId) -> bool) -> Option<Range> {
        let mut all: Option<Range> = None;
        for (p, x) in self.passed_from(b, n, is_from) {
            let one = self.left_with(x, p, b).or_else(|| self.spread_in(x, p))?;
            all = Some(all.map_or(one, |r| r.join(one)));
        }
        all
    }

    /// The spread of `x` where the test of a loop's header `from` ends the loop and
    /// goes to `to`, if `x` is what the loop counts.
    fn left_with(&self, x: Operand, from: BlockId, to: BlockId) -> Option<Range> {
        let v = x.value()?;
        let (home, _) = self.made[v.index()]?;
        let is_left = home == from
            && !self
                .loops
                .iter()
                .any(|l| l.header == from && l.contains(to));
        self.stopped.get(&v).filter(|_| is_left).copied()
    }

    /// The values that the blocks `is_from` accepts pass to parameter `n` of `b`.
    fn passed(&self, b: BlockId, n: usize, is_from: impl Fn(BlockId) -> bool) -> Vec<Operand> {
        let found = self.passed_from(b, n, is_from).into_iter();
        found.map(|(_, x)| x).collect()
    }

    /// The same, each with the block that passes it.
    fn passed_from(
        &self,
        b: BlockId,
        n: usize,
        is_from: impl Fn(BlockId) -> bool,
    ) -> Vec<(BlockId, Operand)> {
        let mut found = Vec::new();
        let predecessors = &self.dom.predecessors[b.index()];
        for (k, p) in predecessors.iter().enumerate() {
            if predecessors[..k].contains(p) || !is_from(*p) {
                continue;
            }
            for e in self.f[*p].terminator.edges().filter(|e| e.target == b) {
                if !matches!(e.args[n], Operand::Undef(_)) {
                    found.push((*p, e.args[n]));
                }
            }
        }
        found
    }

    fn spread(&self, x: Operand) -> Option<Range> {
        match x {
            Operand::Value(v) => self.spreads[v.index()],
            _ => constant_range(x),
        }
    }

    /// The middle of the spread of `x` in `b`: a whole number if it is one.
    fn mean(&self, x: Operand, b: BlockId) -> Option<f64> {
        self.spread_in(x, b).map(middle)
    }

    fn instruction(&mut self, i: &Instr, b: BlockId) {
        let found = match i {
            Instr::Copy { src, .. } => self.spread_in(*src, b),
            Instr::Op { kind, args, .. } => {
                let args: Vec<Option<Range>> = args.iter().map(|x| self.spread_in(*x, b)).collect();
                match (kind, args.get(1).copied().flatten()) {
                    // Whatever it divides, a remainder is anywhere below, and
                    // whole if what it divides by is.
                    (OpKind::Mod, Some(by)) if by.lo > 0.0 && is_whole(by) => {
                        let all = Range::checked(0.0, by.hi - 1.0, true);
                        match args[0].filter(|x| x.integer) {
                            Some(x) => apply(*kind, &[Some(x), Some(by)]),
                            None => all,
                        }
                    }
                    // `apply` takes these for any whole number, which guesses nothing.
                    (
                        OpKind::BitOr | OpKind::BitXor | OpKind::Shl | OpKind::Shr | OpKind::BitNot,
                        _,
                    ) => self.bits(*kind, &args),
                    (OpKind::BitAnd, _) => args
                        .iter()
                        .flatten()
                        .any(|r| r.lo >= 0.0)
                        .then(|| apply(*kind, &args))
                        .flatten(),
                    _ => apply(*kind, &args),
                }
            }
            Instr::Mindustry { name, args, .. } => match (&**name, &args[..]) {
                _ if is_count(i) => Some(Range::integers(0.0, 2.0 * COUNT)),
                ("rand", [x]) => rand_range(self.spread_in(*x, b)),
                _ => None,
            },
            Instr::TextRead { codes, .. } => {
                let codes = codes.iter().map(|c| f64::from(*c));
                let (lo, hi) = codes.fold((f64::INFINITY, 0.0_f64), |(lo, hi), c| {
                    (lo.min(c), hi.max(c))
                });
                Range::checked(lo, hi, true)
            }
            _ => None,
        };
        for v in i.defs() {
            if self.f[v].ty == Scalar::Number {
                let found = found.or_else(|| self.count(v));
                self.spreads[v.index()] = self.within_proven(v, found);
            }
        }
    }

    fn count(&self, v: ValueId) -> Option<Range> {
        let is_count = self.counts.contains(&v);
        is_count.then(|| Range::integers(0.0, 2.0 * COUNT))
    }

    /// What the bounds of counters are made of, or, for a counter that runs to a
    /// constant, what it starts from. Guessing these, and not the laps, gives a loop
    /// the same time however often its body is repeated: `i < n - 3` in steps of 4,
    /// and `i < n` for the laps left over.
    fn counts(&self) -> FxHashSet<ValueId> {
        let mut found = FxHashSet::default();
        for l in self.loops {
            for b in l.blocks() {
                let Terminator::Branch {
                    left,
                    right,
                    then,
                    otherwise,
                    ..
                } = &self.f[b].terminator
                else {
                    continue;
                };
                if l.contains(then.target) == l.contains(otherwise.target) {
                    continue;
                }
                for (x, bound) in [(*left, *right), (*right, *left)] {
                    let Some(n) = self.counter(x, l) else {
                        continue;
                    };
                    if bound.value().is_some() {
                        self.sources(bound, l, &mut found);
                    } else {
                        for start in self.passed(l.header, n, |p| !l.contains(p)) {
                            self.sources(start, l, &mut found);
                        }
                    }
                }
            }
        }
        found
    }

    /// The parameter of the header of `l` that `x` is, or is a constant away from,
    /// if each lap adds a constant to it.
    fn counter(&self, x: Operand, l: &Loop) -> Option<usize> {
        let of = |x: Operand| -> Option<ValueId> {
            let mut v = x.value()?;
            while let (_, Made::Instr(Instr::Op { kind, args, .. })) = self.made[v.index()]? {
                let [Operand::Value(from), Operand::Const(_)] = args[..] else {
                    return None;
                };
                if !matches!(kind, OpKind::Add | OpKind::Sub) {
                    return None;
                }
                v = from;
            }
            Some(v)
        };
        let v = of(x)?;
        let n = self.f[l.header].params.iter().position(|p| *p == v)?;
        let next = self.passed(l.header, n, |p| l.contains(p));
        let is_counter = next.iter().all(|x| *x != v.into() && of(*x) == Some(v));
        is_counter.then_some(n)
    }

    /// The values from outside `l` that `x` is worked out from.
    fn sources(&self, x: Operand, l: &Loop, out: &mut FxHashSet<ValueId>) {
        let mut rest: Vec<ValueId> = x.value().into_iter().collect();
        let mut seen = FxHashSet::default();
        while let Some(v) = rest.pop() {
            if !seen.insert(v) {
                continue;
            }
            match self.made[v.index()] {
                Some((b, _)) if l.contains(b) => {}
                Some((_, Made::Instr(Instr::Copy { src, .. }))) => rest.extend(src.value()),
                Some((_, Made::Instr(Instr::Op { args, .. }))) => {
                    rest.extend(args.iter().filter_map(|x| x.value()));
                }
                _ => {
                    out.insert(v);
                }
            }
        }
    }

    /// Operators on whole numbers, on positive ones.
    fn bits(&self, kind: OpKind, args: &[Option<Range>]) -> Option<Range> {
        let (a, b) = (args[0]?, args.get(1).copied().flatten());
        let at = |x: f64, y: f64| match evaluate(kind, &[Mlog::Number(x), Mlog::Number(y)]) {
            Mlog::Number(z) => z,
            _ => f64::NAN,
        };
        match kind {
            OpKind::Shl | OpKind::Shr if a.lo >= 0.0 && b.is_some_and(|b| b.lo == b.hi) => {
                let by = b?.lo;
                Range::checked(at(a.lo, by), at(a.hi, by), true)
            }
            _ => None,
        }
    }

    // Loops.

    /// Guesses what the parameters of a loop's header hold, and when it ends.
    fn enter(&mut self, l: &Loop) {
        let f = self.f;
        let params = &f[l.header].params;
        let starts: Vec<Option<Range>> = (0..params.len())
            .map(|n| self.joined(l.header, n, |p| !l.contains(p)))
            .collect();
        let mut now: Vec<Option<f64>> = starts.iter().map(|r| r.map(middle)).collect();
        let mut exits = self.exits(l);
        // The test at the end of a lap: from it, the loop goes back to its header.
        let goes_back = |b: &BlockId| {
            let mut next = f[*b].successors().filter(|to| l.contains(*to));
            next.any(|to| to == l.header || f[to].successors().eq([l.header]))
        };
        let end = (exits.iter())
            .filter(|_| f.rotated.contains(&l.header))
            .find(|e| !e.blocks.contains(&l.header) && e.blocks.iter().all(goes_back))
            .map(|e| (e.blocks.clone(), e.out));
        // The least and the greatest value of each parameter on the laps run.
        let mut seen: Vec<Option<(f64, f64)>> = now.iter().map(|x| x.map(|x| (x, x))).collect();
        let first = now.clone();
        // The laps the first exit takes, and how much each parameter moves.
        let mut laps = None;
        let mut moves: Vec<Option<(f64, f64)>> = vec![None; params.len()];
        if now.iter().any(Option::is_some) || !exits.is_empty() {
            for lap in 0..MAX_LAPS {
                let mut known = FxHashMap::default();
                for (p, x) in params.iter().zip(&now) {
                    known.insert(*p, *x);
                }
                // One left by on this lap ends it: the rest aren't come to.
                let mut is_over = false;
                exits.retain_mut(|e| {
                    if is_over {
                        return true;
                    }
                    let left = self.average(&e.left, l, &mut known, DEPTH);
                    let right = self.average(&e.right, l, &mut known, DEPTH);
                    match (left, right) {
                        (Some(x), Some(y)) => {
                            e.gaps.push(x - y);
                            let is_steady = e.is_steady();
                            is_over = is_steady && e.has_left();
                            is_steady
                        }
                        _ => false,
                    }
                });
                let next: Vec<Option<f64>> = (0..params.len())
                    .map(|n| {
                        now[n]?;
                        let passed = self.passed(l.header, n, |p| l.contains(p));
                        self.average(&passed, l, &mut known, DEPTH)
                    })
                    .collect();
                for (n, x) in next.iter().enumerate() {
                    let (Some(x), Some(before)) = (x, now[n]) else {
                        (moves[n], seen[n]) = (None, None);
                        continue;
                    };
                    let (mut lo, mut hi) = (*x, *x);
                    if lap < STRAIGHT {
                        // Up on one path and down on another is no standstill.
                        let passed = self.passed(l.header, n, |p| l.contains(p));
                        let mut ways = Vec::new();
                        self.ways(&passed, l, &mut known, &mut FxHashSet::default(), &mut ways);
                        for way in ways {
                            (lo, hi) = (lo.min(way), hi.max(way));
                        }
                        let step = Some((lo - before, hi - before));
                        if lap == 0 {
                            moves[n] = step;
                        } else if moves[n] != step {
                            moves[n] = None;
                        }
                    }
                    if let Some((least, most)) = &mut seen[n] {
                        (*least, *most) = (least.min(lo), most.max(hi));
                    }
                }
                now = next;
                laps = exits.iter().filter_map(Exit::laps).reduce(f64::min);
                if laps.is_some() || exits.is_empty() || exits.iter().all(Exit::never_ends) {
                    break;
                }
            }
        }
        // Nobody writes a loop that never runs: then a guess was wrong.
        let laps = laps.filter(|n| *n > 0.0);
        if let Some(laps) = laps {
            // Those that leave on the same lap share it: a loop repeated in its
            // body tests for its end several times a lap. The rest hardly do.
            let is_first = |e: &Exit| e.laps().filter(|n| *n <= laps + 1.0);
            let shared: f64 = exits.iter().filter_map(is_first).sum();
            for e in &exits {
                let stays = match is_first(e) {
                    Some(_) => shared,
                    None => 10.0 * (laps + 1.0),
                };
                for b in &e.blocks {
                    self.leaving.insert(*b, Leaving { stays });
                }
            }
        }
        if let Some((blocks, out)) = end {
            self.ends.insert(l.header, Ends { blocks, out, laps });
        }
        if laps.is_some() {
            for (n, p) in params.iter().enumerate() {
                if let (Some((step, most)), Some(start)) = (moves[n], first[n])
                    && step == most
                    && let Some(end) = self.end(l.header, *p, start, step)
                {
                    self.stopped.insert(*p, end);
                }
            }
        }
        let laps = laps.unwrap_or(super::frequency::LOOP_TRIPS);
        for (n, p) in params.iter().enumerate() {
            let found = starts[n].and_then(|start| {
                let (mut lo, mut hi) = seen[n]?;
                if let (Some((down, up)), Some(x)) = (moves[n], first[n]) {
                    lo = x + down.min(0.0) * laps;
                    hi = x + up.max(0.0) * laps;
                }
                let integer = self.integral[p.index()];
                Range::checked(lo.min(start.lo), hi.max(start.hi), integer)
            });
            self.spreads[p.index()] = self.within_proven(*p, found);
        }
    }

    /// Where counter `p`, from `start` in steps of `step`, stands when the test of
    /// its loop's `header` ends the loop: at the bound or past it, by less than a
    /// step.
    fn end(&self, header: BlockId, p: ValueId, start: f64, step: f64) -> Option<Range> {
        let Terminator::Branch { left, right, .. } = &self.f[header].terminator else {
            return None;
        };
        let bound = match (left, right) {
            (Operand::Value(v), bound) | (bound, Operand::Value(v)) if *v == p => bound,
            _ => return None,
        };
        let at = self.mean(*bound, header)?;
        let past = if step.fract() == 0.0 && at.fract() == 0.0 {
            step - step.signum()
        } else {
            step
        };
        if (at - start) * step <= 0.0 {
            return Range::checked(start, start, false);
        }
        Range::checked(
            at.min(at + past),
            at.max(at + past),
            self.integral[p.index()],
        )
    }

    /// The branches of `l` that every lap comes to and that may leave it. A check
    /// that would stop the program is none: it isn't taken to fail.
    fn exits(&self, l: &Loop) -> Vec<Exit> {
        let mut found: Vec<Exit> = Vec::new();
        // Those that only some laps come to.
        let mut partial: Vec<Exit> = Vec::new();
        let inner: Vec<&Loop> = self.loops.iter().filter(|x| x.is_inside(l)).collect();
        for b in &self.dom.rpo {
            let Terminator::Branch {
                cmp,
                left,
                right,
                then,
                otherwise,
            } = &self.f[*b].terminator
            else {
                continue;
            };
            let stays = l.contains(then.target);
            let is_exit = l.contains(*b) && stays != l.contains(otherwise.target);
            let out = if stays { otherwise } else { then };
            if !is_exit
                || matches!(self.f[out.target].terminator, Terminator::Unreachable)
                || inner.iter().any(|x| x.contains(*b))
            {
                continue;
            }
            let cmp = if stays { *cmp } else { cmp.negate() };
            let is_whole = l.latches.iter().all(|x| self.dom.dominates(*b, *x));
            let is_copy = |e: &&mut Exit| !is_whole && e.out == out.target && e.cmp == cmp;
            if let Some(e) = partial.iter_mut().find(is_copy) {
                e.blocks.push(*b);
                e.left.push(*left);
                e.right.push(*right);
                continue;
            }
            let kind = if is_whole { &mut found } else { &mut partial };
            kind.push(Exit {
                blocks: vec![*b],
                cmp,
                left: vec![*left],
                right: vec![*right],
                out: out.target,
                gaps: Vec::new(),
            });
        }
        if !self.f.rotated.contains(&l.header) {
            return found;
        }
        // Copies of one test, if each way back passes just one.
        let is_passed_once = |e: &Exit, latch: &BlockId| {
            let passed = e.blocks.iter().filter(|b| self.dom.dominates(**b, *latch));
            passed.count() == 1
        };
        let mut copies = partial.into_iter();
        found.extend(copies.find(|e| l.latches.iter().all(|latch| is_passed_once(e, latch))));
        found
    }

    /// What `x` is on the lap of `l` whose values so far are `known`.
    fn work_out(
        &self,
        x: Operand,
        l: &Loop,
        known: &mut FxHashMap<ValueId, Option<f64>>,
        depth: u32,
    ) -> Option<f64> {
        let Operand::Value(v) = x else {
            return number_of(x);
        };
        if let Some(found) = known.get(&v) {
            return *found;
        }
        let (b, made) = self.made[v.index()]?;
        if !l.contains(b) {
            return self.mean(x, l.header);
        }
        let depth = depth.checked_sub(1)?;
        let found = match made {
            Made::Instr(Instr::Copy { src, .. }) => self.work_out(*src, l, known, depth),
            Made::Instr(Instr::Op { kind, args, .. }) if (*kind).cmp().is_none() => {
                let args: Option<Vec<Mlog>> = (args.iter())
                    .map(|x| self.work_out(*x, l, known, depth).map(Mlog::Number))
                    .collect();
                args.and_then(|args| match evaluate(*kind, &args) {
                    Mlog::Number(x) => Some(x),
                    _ => None,
                })
            }
            // Read again on each lap, and hardly ever another.
            Made::Instr(i) if is_count(i) => Some(COUNT),
            // Where paths join, halfway: `lo` and `hi` of a binary search.
            Made::Param(n) if !self.is_header(b) => {
                let passed = self.passed(b, n, |_| true);
                self.average(&passed, l, known, depth)
            }
            _ => None,
        };
        known.insert(v, found);
        found
    }

    fn is_header(&self, b: BlockId) -> bool {
        let mut predecessors = self.dom.predecessors[b.index()].iter();
        predecessors.any(|p| self.dom.dominates(b, *p))
    }

    fn average(
        &self,
        xs: &[Operand],
        l: &Loop,
        known: &mut FxHashMap<ValueId, Option<f64>>,
        depth: u32,
    ) -> Option<f64> {
        let mut total = 0.0;
        for x in xs {
            total += self.work_out(*x, l, known, depth)?;
        }
        (!xs.is_empty()).then_some(total / xs.len() as f64)
    }

    /// What each path makes of `xs`, where `average` takes the middle.
    fn ways(
        &self,
        xs: &[Operand],
        l: &Loop,
        known: &mut FxHashMap<ValueId, Option<f64>>,
        joins: &mut FxHashSet<ValueId>,
        out: &mut Vec<f64>,
    ) {
        for x in xs {
            if let Operand::Value(v) = x
                && let Some((b, Made::Param(n))) = self.made[v.index()]
                && l.contains(b)
                && !self.is_header(b)
            {
                if joins.insert(*v) {
                    self.ways(&self.passed(b, n, |_| true), l, known, joins, out);
                }
            } else {
                out.extend(self.work_out(*x, l, known, DEPTH));
            }
        }
    }

    // Tests.

    /// The chance that `left cmp right` holds at the end of `b`, if the values
    /// tell.
    pub fn chance(&self, b: BlockId, cmp: Cmp, left: Operand, right: Operand) -> Option<f64> {
        self.test(b, cmp, left, right, DEPTH)
            .map(|p| p.clamp(LEAST, 1.0 - LEAST))
    }

    fn test(&self, b: BlockId, cmp: Cmp, left: Operand, right: Operand, depth: u32) -> Option<f64> {
        if let (Cmp::Equal | Cmp::NotEqual, Operand::Const(Const::Bool(to))) = (cmp, right) {
            let holds = self.truth(b, left, depth)?;
            return Some(if to == (cmp == Cmp::Equal) {
                holds
            } else {
                1.0 - holds
            });
        }
        let (x, y) = (self.compared(left, b)?, self.compared(right, b)?);
        // Fractions are hardly tested for being equal: whole numbers both, if
        // their ends are.
        let are_whole = is_whole(x) && is_whole(y);
        let equal = || {
            if let Some(p) = self.divides(left, right, b).or(self.clear(left, right)) {
                return p;
            }
            // Values already told apart are out.
            let gone = self.excluded(left, right, b) as f64;
            let both = x.hi.min(y.hi) - x.lo.max(y.lo);
            if both < 0.0 || !are_whole {
                0.0
            } else {
                let size = |r: Range| r.hi - r.lo + 1.0;
                ((both + 1.0) / ((size(x) - gone).max(1.0) * size(y))).min(1.0)
            }
        };
        Some(match cmp {
            Cmp::Equal => equal(),
            Cmp::NotEqual => 1.0 - equal(),
            Cmp::LessThan => {
                below(x, y)
                    - if x.integer && y.integer {
                        equal() / 2.0
                    } else {
                        0.0
                    }
            }
            Cmp::LessThanEq => {
                below(x, y)
                    + if x.integer && y.integer {
                        equal() / 2.0
                    } else {
                        0.0
                    }
            }
            Cmp::GreaterThan | Cmp::GreaterThanEq => {
                return self.test(b, mirrored(cmp), right, left, depth);
            }
        })
    }

    /// The chance that `x` is `rest`, if it is the remainder of a division by
    /// something that varies: one in each of the numbers it may be.
    fn divides(&self, x: Operand, rest: Operand, b: BlockId) -> Option<f64> {
        number_of(rest)?;
        let Operand::Value(v) = x else {
            return None;
        };
        let (
            _,
            Made::Instr(Instr::Op {
                kind: OpKind::Mod,
                args,
                ..
            }),
        ) = self.made[v.index()]?
        else {
            return None;
        };
        let by = self.spread_in(args[1], b)?;
        let (lo, hi) = (by.lo - 0.5, by.hi + 0.5);
        (by.lo >= 1.0 && by.lo < by.hi).then(|| (hi / lo).ln() / (hi - lo))
    }

    /// The chance that `x` is 0, if it is some bits of another value.
    fn clear(&self, x: Operand, zero: Operand) -> Option<f64> {
        let (Operand::Value(v), Some(0.0)) = (x, number_of(zero)) else {
            return None;
        };
        let (
            _,
            Made::Instr(Instr::Op {
                kind: OpKind::BitAnd,
                args,
                ..
            }),
        ) = self.made[v.index()]?
        else {
            return None;
        };
        let mask = args.iter().find_map(|x| number_of(*x))?;
        (mask > 0.0 && mask.fract() == 0.0 && mask < 2f64.powi(53))
            .then(|| 0.5_f64.powi((mask as u64).count_ones().cast_signed()))
    }

    /// The chance that a `bool` is true.
    fn truth(&self, b: BlockId, x: Operand, depth: u32) -> Option<f64> {
        let depth = depth.checked_sub(1)?;
        let Operand::Value(v) = x else {
            return match x {
                Operand::Const(Const::Bool(x)) => Some(f64::from(u8::from(x))),
                _ => None,
            };
        };
        let (_, Made::Instr(Instr::Op { kind, args, .. })) = self.made[v.index()]? else {
            return None;
        };
        if let Some(cmp) = (*kind).cmp() {
            return self.test(b, cmp, args[0], args[1], depth);
        }
        let of = |n: usize| self.truth(b, args[n], depth);
        match kind {
            OpKind::Not => of(0).map(|p| 1.0 - p),
            OpKind::And | OpKind::BitAnd => Some(of(0).unwrap_or(0.5) * of(1).unwrap_or(0.5)),
            OpKind::Or | OpKind::BitOr => {
                Some(1.0 - (1.0 - of(0).unwrap_or(0.5)) * (1.0 - of(1).unwrap_or(0.5)))
            }
            _ => None,
        }
    }

    /// The tests known to hold in `b`, the nearest [`MAX_FACTS`] of them, from the nearest:
    /// those of the branches that dominate it and lead there by one side only.
    fn facts(&self, b: BlockId) -> impl Iterator<Item = (Cmp, Operand, Operand)> + '_ {
        let mut at = Some(b);
        std::iter::from_fn(move || {
            loop {
                let b = at?;
                let parent = self.dom.parent(b);
                at = parent;
                let predecessors = &self.dom.predecessors[b.index()];
                let (Some(p), [only]) = (parent, &predecessors[..]) else {
                    continue;
                };
                if only != &p {
                    continue;
                }
                if let Terminator::Branch {
                    cmp,
                    left,
                    right,
                    then,
                    otherwise,
                } = &self.f[p].terminator
                    && then.target != otherwise.target
                {
                    let cmp = if then.target == b { *cmp } else { cmp.negate() };
                    return Some((cmp, *left, *right));
                }
            }
        })
        .take(MAX_FACTS)
    }

    /// The spread of `x` in `b`, narrowed by the tests it passed on the way.
    fn spread_in(&self, x: Operand, b: BlockId) -> Option<Range> {
        Some(self.narrowed(self.spread(x)?, x, b))
    }

    fn narrowed(&self, mut found: Range, x: Operand, b: BlockId) -> Range {
        if !matches!(x, Operand::Value(_)) || found.lo == found.hi {
            return found;
        }
        for (cmp, left, right) in self.facts(b) {
            let (cmp, other) = if left == x {
                (cmp, right)
            } else if right == x {
                (mirrored(cmp), left)
            } else {
                continue;
            };
            if let Some(other) = self.spread(other) {
                found = narrow(found, cmp, other);
            }
        }
        found
    }

    /// How many constants `x` was told apart from on the way to `b`, when it is
    /// compared with another.
    fn excluded(&self, x: Operand, with: Operand, b: BlockId) -> usize {
        let (Operand::Value(_), Operand::Const(_)) = (x, with) else {
            return 0;
        };
        let apart = self
            .facts(b)
            .filter_map(|(cmp, left, right)| (cmp == Cmp::NotEqual && left == x).then_some(right));
        let apart: FxHashSet<Operand> = apart.filter(|c| matches!(c, Operand::Const(_))).collect();
        apart.len()
    }
}

impl Exit {
    /// How many times it stays before it leaves, once that shows.
    fn laps(&self) -> Option<f64> {
        let stays = |gap: f64| self.cmp.holds(Mlog::Number(gap), Mlog::Number(0.0));
        if let Some(n) = self.gaps.iter().position(|gap| !stays(*gap)) {
            return Some(n as f64);
        }
        // In a straight line towards the end.
        let step = self.step()?;
        let first = self.gaps[0];
        let laps = match self.cmp {
            Cmp::LessThan if step > 0.0 => -first / step,
            Cmp::GreaterThan if step < 0.0 => -first / step,
            Cmp::LessThanEq if step > 0.0 => 1.0 - first / step,
            Cmp::GreaterThanEq if step < 0.0 => 1.0 - first / step,
            Cmp::NotEqual if first / step < 0.0 => -first / step,
            _ => return None,
        };
        let is_whole = first.fract() == 0.0 && step.fract() == 0.0;
        Some(match self.cmp {
            _ if !is_whole => laps,
            Cmp::LessThanEq | Cmp::GreaterThanEq => laps.floor(),
            _ => laps.ceil(),
        })
    }

    fn has_left(&self) -> bool {
        let left = |gap: &f64| !self.cmp.holds(Mlog::Number(*gap), Mlog::Number(0.0));
        self.gaps.last().is_some_and(left)
    }

    /// Whether it moves one way: what goes up and down, such as `n % d`, tells
    /// nothing when it is run on means.
    fn is_steady(&self) -> bool {
        let [.., a, b, c] = self.gaps[..] else {
            return true;
        };
        (a <= b && b <= c) || (a >= b && b >= c)
    }

    /// How much closer each lap comes, when all so far did by as much.
    fn step(&self) -> Option<f64> {
        if self.gaps.len() < STRAIGHT {
            return None;
        }
        let step = self.gaps[1] - self.gaps[0];
        let is_straight = |w: &[f64]| (w[1] - w[0] - step).abs() <= 1e-9 * step.abs();
        (step != 0.0 && self.gaps.windows(2).all(is_straight)).then_some(step)
    }

    /// Whether it goes on as it is for ever, or away from the end.
    fn never_ends(&self) -> bool {
        self.gaps.len() >= STRAIGHT
            && self.laps().is_none()
            && (self.step().is_some() || self.gaps.windows(2).all(|w| w[0] == w[1]))
    }
}

/// The chance that `x` is below `y`, each anywhere in its spread. A whole number
/// takes half a unit to each side, so that being equal counts half.
fn below(x: Range, y: Range) -> f64 {
    let wide = |r: Range| {
        let by = if x.integer && y.integer { 0.5 } else { 0.0 };
        (r.lo - by, r.hi + by)
    };
    let ((a, b), (c, d)) = (wide(x), wide(y));
    if b <= c {
        return 1.0;
    }
    if d <= a {
        return 0.0;
    }
    // The chance that x < y for one y, summed over the ys.
    if a == b {
        return (d - a) / (d - c);
    }
    let one = |y: f64| ((y - a) / (b - a)).clamp(0.0, 1.0);
    if c == d {
        return one(c);
    }
    // Straight between the ends of x, and level past them.
    let (from, to) = (c.max(a), d.min(b));
    let inside = (to - from) * f64::midpoint(one(from), one(to));
    (inside + (d - to).max(0.0)) / (d - c)
}

fn is_whole(r: Range) -> bool {
    r.integer || (r.lo.fract() == 0.0 && r.hi.fract() == 0.0)
}

/// Whether `i` reads a count of the world.
fn is_count(i: &Instr) -> bool {
    matches!(i, Instr::Mindustry { name, args, .. }
        if *name == "builtin" && matches!(&args[..], [Operand::Symbol(x, _)] if *x == "links"))
}

fn middle(r: Range) -> f64 {
    let middle = f64::midpoint(r.lo, r.hi);
    if r.integer { middle.floor() } else { middle }
}
