//! Numeric range analysis (OPTIMIZE.md §7, O10).
//!
//! Each `number` SSA value gets an interval `[lo, hi]` and an integer flag. A
//! value with a range is known not to be `null` (O4), so every rule here gives
//! a range only when the result is certainly a finite number:
//!
//! - both bounds are always finite. An operation whose bound would overflow
//!   has no range, because MLOG would hold `null` (OPTIMIZE.md §2);
//! - a division, `idiv` or `mod` by a range containing 0 has no range;
//! - `pow`, loads, calls and Mindustry operations have no range, except
//!   `rand(x)` for a positive `x`: from 0 up to, not including, `x`.
//!
//! Facts learned from a branch are not stored on the value, because an SSA
//! value has one range everywhere (I8). [`Ranges::at`] gives the range of a
//! value in a block, narrowed by the conditions of the branches that dominate
//! the block. Those narrowed ranges are also what the operations in the block
//! see, so `i + 1` in the body of `while i < 10` gets `[1, 10]`.
//!
//! A fact about the result of an operation also bounds its operand: in the
//! body of `while p * p <= 1023`, `p` is at most 31. Only when both the
//! operand and the result have ranges: a `null` operand reads as 0, and a
//! result that overflowed is `null`, which passes `null <= 1023`. The derived
//! bound is rounded outward, so it holds for the rounded arithmetic MLOG does,
//! not just the mathematical one.
//!
//! Block parameters join the ranges of their incoming arguments. A parameter
//! whose range keeps growing is widened to the next threshold (the constants
//! the function compares with, and their neighbors), then to no range, so the
//! analysis always ends. Growth doesn't count while a value defined before the
//! parameter's block (one that dominates it) is still changing: in nested
//! loops, an inner counter grows with the outer one until that one settles,
//! and widening it then would lose a bound it reaches on its own. This still
//! ends: the values before a loop change finitely often, by induction on the
//! nesting, as the outermost ones depend on no loop. Ranges already on values,
//! such as the ones lowering seeds on `for` counters (I8), stay true, so each
//! result is intersected with them.
//!
//! An index needs less than a range: the game reads a `null` index as 0, as a
//! comparison does, so [`Ranges::sides`] bounds the number a value *reads as*,
//! which a loaded value has too, one side at a time (O20).

mod integral;
mod interval;

use rustc_hash::FxHashMap;

pub use self::integral::integral_values;
use self::interval::{Inverse, derived, meet, reads};
pub use self::interval::{apply, constant_range, mirrored, narrow, rand_range};
use super::dominators::{Dominators, loops};
use crate::bits::BitSet;
use crate::graph::components;
use crate::ir::*;
use crate::mlog::{Cmp, OpKind};
use crate::numbers::EXACT_INT;

/// How many times a parameter's range may grow before it is widened.
const WIDEN_AFTER: u32 = 2;
/// How many times a range is widened to the next threshold before it skips
/// some, twice as many each time: an unrolled loop can leave hundreds.
const WIDEN_FASTER: u32 = 16;
/// Past this many sweeps, growth always counts (a backstop: the waiting rule
/// ends on its own, see the module's description).
const PATIENT_SWEEPS: u32 = 100;

/// How many operations back [`Ranges::sides`] looks for an index's bounds.
const SIDES_DEPTH: u32 = 4;

/// Numbers further apart than this aren't `equal`: well past its tolerance.
const APART: f64 = 1e-3;

/// How far from 0 a counter is taken to stay, and to start: below 2^53, so that
/// it counts exactly. It takes steps of at most [`MAX_STEP`], so to get there it
/// would run for years (O10).
const COUNTED: f64 = EXACT_INT / 2.0;
const NEAR: f64 = EXACT_INT / 4.0;
/// The largest step of a counter.
pub const MAX_STEP: f64 = 4096.0;

/// A comparison that holds.
#[derive(Clone, Copy)]
struct Fact {
    cmp: Cmp,
    left: Operand,
    right: Operand,
}

/// An index that passed the bounds check of a dimension.
#[derive(Clone, Copy)]
pub struct Passed {
    pub index: Operand,
    pub size: u64,
    /// Whether it was tested not to be below the dimension.
    pub low: bool,
    /// Whether it was tested not to be past it.
    pub high: bool,
}

/// The indices `i` tests. Not those of an `unsafe` access, which only promises
/// they are in range (SEMANTICS.md S20), nor a side left out: a later check
/// may be why, which must not be left out in turn because of this one.
pub fn passed(i: &Instr, arrays: &Arrays) -> Vec<Passed> {
    match i {
        Instr::Check {
            index,
            size,
            low,
            high,
        } => vec![Passed {
            index: *index,
            size: *size,
            low: *low,
            high: *high,
        }],
        Instr::Elem {
            array,
            indices,
            checked: true,
            ..
        } => (indices.iter().zip(&arrays[*array].dims))
            .map(|(index, size)| Passed {
                index: *index,
                size: *size,
                low: true,
                high: true,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// What a sweep does at one place.
#[derive(Clone, Copy)]
enum Step {
    /// An instruction, by its number in the block.
    Instr(BlockId, usize),
    /// An argument that edge `edge` out of `block` passes to a parameter.
    Argument {
        block: BlockId,
        edge: usize,
        param: ValueId,
        arg: Operand,
    },
}

/// The operation that defines a value.
#[derive(Clone, Debug)]
struct Definition {
    kind: OpKind,
    args: Vec<Operand>,
}

/// The ranges of a function's `number` values. It keeps what it needs of the
/// function, so that a pass can move instructions while it asks.
pub struct Ranges {
    pub dom: Dominators,
    /// `None` for a value not reached yet; `Some(None)` for one without a
    /// range, possibly `null`.
    known: Vec<Option<Option<Range>>>,
    /// The ranges the values had.
    given: Vec<Option<Range>>,
    definitions: Vec<Option<Definition>>,
    /// The values that are numbers.
    numbers: BitSet,
    /// What is known of each value: the branch conditions that mention it, or
    /// an operation on it, with the block where each starts to hold, outermost
    /// first. Looked up by value, as a large function has thousands of
    /// conditions, a few of them about any one value.
    facts: FxHashMap<ValueId, Vec<(BlockId, Fact)>>,
    /// The checks an index passes, with their block (O20).
    passes: FxHashMap<ValueId, Vec<(BlockId, Passed)>>,
}

impl Ranges {
    pub fn new(f: &Function, arrays: &Arrays) -> Ranges {
        Ranges::solved(f, arrays, false).0
    }

    /// The ranges, and the sweeps over the function that finding them took.
    /// With `runs_all`, no step is skipped.
    fn solved(f: &Function, arrays: &Arrays, runs_all: bool) -> (Ranges, u32) {
        let dom = Dominators::new(f);
        let mut definitions = vec![None; f.value_count()];
        for i in f.instrs() {
            if let Instr::Op { dest, kind, args } = i {
                definitions[dest.index()] = Some(Definition {
                    kind: *kind,
                    args: args.clone(),
                });
            }
        }
        let mut ranges = Ranges {
            dom,
            known: vec![None; f.value_count()],
            given: f.each_value().map(|v| v.range).collect(),
            definitions,
            numbers: (f.each_value().enumerate())
                .filter(|(_, v)| v.ty == Scalar::Number)
                .map(|(n, _)| n)
                .collect(),
            facts: FxHashMap::default(),
            passes: FxHashMap::default(),
        };
        ranges.gather(f, arrays);
        for p in f.scalar_params() {
            ranges.known[p.index()] = Some(f[p].range);
        }
        let sweeps = Solver::new(f, &mut ranges).solve(runs_all);
        (ranges, sweeps)
    }

    fn definition(&self, x: Operand) -> Option<&Definition> {
        self.definitions[x.value()?.index()].as_ref()
    }

    /// Finds the facts and the checks about each value.
    fn gather(&mut self, f: &Function, arrays: &Arrays) {
        for b in self.dom.rpo.clone() {
            if let Some(fact) = self.condition(f, b) {
                let mut about: Vec<ValueId> = Vec::new();
                for x in [fact.left, fact.right] {
                    for y in self.operands_behind(x) {
                        if let Some(v) = y.value()
                            && !about.contains(&v)
                        {
                            about.push(v);
                        }
                    }
                }
                for v in about {
                    self.facts.entry(v).or_default().push((b, fact));
                }
            }
            for p in f[b].instrs.iter().flat_map(|i| passed(i, arrays)) {
                let Some(index) = p.index.value() else {
                    continue;
                };
                self.passes.entry(index).or_default().push((b, p));
                let Some(d) = &self.definitions[index.index()] else {
                    continue;
                };
                if matches!(d.kind, OpKind::Add | OpKind::Sub) {
                    for v in d.args.iter().filter_map(|x| x.value()) {
                        if v != index {
                            self.passes.entry(v).or_default().push((b, p));
                        }
                    }
                }
            }
        }
    }

    /// The condition that holds in `a` if it is entered only through one edge
    /// of a branch; the conditions that hold in a block are those of each
    /// block that dominates it, itself first. Back edges into a loop header
    /// don't count: they are reached only through the header, so through that
    /// edge first, and SSA values don't change on the way.
    fn condition(&self, f: &Function, a: BlockId) -> Option<Fact> {
        if a == f.entry() {
            return None;
        }
        let mut entering =
            (self.dom.predecessors[a.index()].iter()).filter(|p| !self.dom.dominates(a, **p));
        let (Some(p), None) = (entering.next(), entering.next()) else {
            return None;
        };
        match &f[*p].terminator {
            Terminator::Branch {
                cmp,
                left,
                right,
                then,
                otherwise,
            } if then.target != otherwise.target => Some(Fact {
                cmp: if then.target == a { *cmp } else { cmp.negate() },
                left: *left,
                right: *right,
            }),
            _ => None,
        }
    }

    /// What a side of a condition says something about: itself, and the
    /// operands of the operation it is.
    fn operands_behind(&self, x: Operand) -> impl Iterator<Item = Operand> + '_ {
        let args = self.definition(x).map_or(&[][..], |d| &d.args);
        std::iter::once(x).chain(args.iter().copied())
    }

    // Queries.

    /// The range each value has everywhere, by value, if it has one.
    pub fn found(&self) -> impl Iterator<Item = (ValueId, Range)> + '_ {
        let known = self.known.iter().enumerate();
        known.filter_map(|(v, r)| Some((ValueId::from(v), r.flatten()?)))
    }

    /// The range of `x` everywhere.
    pub fn of(&self, x: Operand) -> Option<Range> {
        match x {
            Operand::Value(v) => self.known[v.index()].unwrap_or(self.given[v.index()]),
            _ => constant_range(x),
        }
    }

    /// The range of `x` in `block`: narrowed by the branches that dominate it.
    /// Only a value that can't be `null` is narrowed: `null < 10` holds, since
    /// `null` reads as 0.
    pub fn at(&self, x: Operand, block: BlockId) -> Option<Range> {
        let mut r = self.of(x)?;
        if let Some(v) = x.value() {
            for fact in self.known_in(v, block) {
                r = self.narrowed(r, v, fact);
            }
        }
        Some(r)
    }

    /// The branch conditions about `v` that hold in `block`, the innermost
    /// first.
    fn known_in(&self, v: ValueId, block: BlockId) -> impl Iterator<Item = Fact> + '_ {
        let facts = self.facts.get(&v).map_or(&[][..], Vec::as_slice);
        (facts.iter().rev())
            .filter(move |(b, _)| self.dom.dominates(*b, block))
            .map(|(_, fact)| *fact)
    }

    /// The range of `x` passed along edge `n` out of `block`.
    fn on_edge(&self, f: &Function, x: Operand, block: BlockId, n: usize) -> Option<Range> {
        let r = self.at(x, block)?;
        match (x, &f[block].terminator) {
            (
                Operand::Value(v),
                Terminator::Branch {
                    cmp, left, right, ..
                },
            ) => Some(self.narrowed(
                r,
                v,
                Fact {
                    cmp: if n == 0 { *cmp } else { cmp.negate() },
                    left: *left,
                    right: *right,
                },
            )),
            _ => Some(r),
        }
    }

    /// Whether every index is in range of its dimension in `block` once
    /// truncated (IR.md §4.2).
    pub fn in_bounds(&self, indices: &[Operand], dims: &[u64], block: BlockId) -> bool {
        (indices.iter().zip(dims))
            .all(|(index, size)| self.sides(*index, *size, block, &[]) == (true, true))
    }

    /// Whether `index` is proven not to be below, and not to be past, a
    /// dimension of `size` in `block`, after `checked`, the checks of the
    /// block itself that ran.
    pub fn sides(
        &self,
        index: Operand,
        size: u64,
        block: BlockId,
        checked: &[Passed],
    ) -> (bool, bool) {
        let (lo, hi) = self.reads_as(index, block, checked, SIDES_DEPTH);
        // Truncation toward zero: anything above -1 truncates to >= 0.
        (lo > -1.0, hi < size as f64)
    }

    /// Bounds, perhaps infinite, of the number `x` reads as in `block`: `null`
    /// reads as 0. A bound follows the rounding of the operation itself, which
    /// is monotonic, so it holds for the rounded result.
    fn reads_as(&self, x: Operand, block: BlockId, checked: &[Passed], depth: u32) -> (f64, f64) {
        let (mut lo, mut hi) =
            (self.at(x, block)).map_or((f64::NEG_INFINITY, f64::INFINITY), |r| (r.lo, r.hi));
        let Some(v) = x.value() else {
            return (lo, hi);
        };
        let before = self.passes.get(&v).map_or(&[][..], Vec::as_slice);
        let before = (before.iter())
            .filter(|(b, _)| *b != block && self.dom.dominates(*b, block))
            .map(|(_, p)| p);
        for p in before.chain(checked) {
            let size = p.size as f64;
            let (above, below) = if p.index == x {
                ((-1.0_f64).next_up(), size.next_down())
            } else if let Some(c) = self.offset(p.index, x) {
                // x + c passed. Rounding is monotonic, so x + c itself is past
                // -1 and below size, and both bounds are exact.
                ((-1.0 - c).next_up(), (size - c).next_down())
            } else {
                continue;
            };
            if p.low {
                lo = lo.max(above);
            }
            if p.high {
                hi = hi.min(below);
            }
        }
        for fact in self.known_in(v, block) {
            let Some((cmp, other)) = about(x, fact) else {
                continue;
            };
            let Some(bound) = self.of(other) else {
                continue;
            };
            match cmp {
                Cmp::LessThan => hi = hi.min(bound.hi.next_down()),
                Cmp::LessThanEq => hi = hi.min(bound.hi),
                Cmp::GreaterThan => lo = lo.max(bound.lo.next_up()),
                Cmp::GreaterThanEq => lo = lo.max(bound.lo),
                Cmp::Equal | Cmp::NotEqual => {}
            }
        }
        if let Some(d) = self.definition(x)
            && depth > 0
        {
            let args: Vec<(f64, f64)> = (d.args.iter())
                .map(|a| self.reads_as(*a, block, checked, depth - 1))
                .collect();
            let mut found = reads(d.kind, &args);
            if d.kind == OpKind::Sub && self.is_not_less(d.args[0], d.args[1], block) {
                found.0 = found.0.max(0.0);
            }
            lo = lo.max(found.0);
            hi = hi.min(found.1);
        }
        (lo, hi)
    }

    /// Whether `x cmp y` in `block`, after `checked`, if the bounds of the two
    /// settle it. Only for numbers.
    pub fn compare(
        &self,
        cmp: Cmp,
        x: Operand,
        y: Operand,
        block: BlockId,
        checked: &[Passed],
    ) -> Option<bool> {
        if !self.is_number(x) || !self.is_number(y) {
            return None;
        }
        let (a, b) = (
            self.reads_as(x, block, checked, SIDES_DEPTH),
            self.reads_as(y, block, checked, SIDES_DEPTH),
        );
        // Outside the tolerance of `equal`.
        let is_apart = a.1 + APART < b.0 || b.1 + APART < a.0;
        match cmp {
            Cmp::LessThan if a.1 < b.0 => Some(true),
            Cmp::LessThan if a.0 >= b.1 => Some(false),
            Cmp::LessThanEq if a.1 <= b.0 => Some(true),
            Cmp::LessThanEq if a.0 > b.1 => Some(false),
            Cmp::GreaterThan if a.0 > b.1 => Some(true),
            Cmp::GreaterThan if a.1 <= b.0 => Some(false),
            Cmp::GreaterThanEq if a.0 >= b.1 => Some(true),
            Cmp::GreaterThanEq if a.1 < b.0 => Some(false),
            Cmp::Equal => is_apart.then_some(false),
            Cmp::NotEqual => is_apart.then_some(true),
            _ => None,
        }
    }

    fn is_number(&self, x: Operand) -> bool {
        match x {
            Operand::Value(v) => self.numbers.contains(v.index()),
            _ => constant_range(x).is_some(),
        }
    }

    /// `c` if `index` is `x + c`, for a small integer `c`.
    fn offset(&self, index: Operand, x: Operand) -> Option<f64> {
        let d = self.definition(index)?;
        match (d.kind, &d.args[..]) {
            (OpKind::Add, [k, y]) if *y == x => interval::small_integer(*k),
            (OpKind::Add, [y, k]) if *y == x => interval::small_integer(*k),
            (OpKind::Sub, [y, k]) if *y == x => interval::small_integer(*k).map(|c| -c),
            _ => None,
        }
    }

    /// Whether a branch that dominates `block` showed `a >= b`.
    fn is_not_less(&self, a: Operand, b: Operand, block: BlockId) -> bool {
        // A constant has ranges to compare instead.
        let Some(v) = a.value() else {
            return false;
        };
        self.known_in(v, block).any(|fact| {
            let shown = if (fact.left, fact.right) == (a, b) {
                fact.cmp
            } else if (fact.left, fact.right) == (b, a) {
                mirrored(fact.cmp)
            } else {
                return false;
            };
            matches!(shown, Cmp::GreaterThan | Cmp::GreaterThanEq)
        })
    }

    /// `v`'s range `r`, narrowed by a fact about it or an operation on it.
    fn narrowed(&self, r: Range, v: ValueId, fact: Fact) -> Range {
        if let Some((cmp, other)) = about(v.into(), fact) {
            return self.of(other).map_or(r, |bound| narrow(r, cmp, bound));
        }
        let Fact { cmp, left, right } = fact;
        let r = self.derived(r, v, cmp, left, right);
        self.derived(r, v, mirrored(cmp), right, left)
    }

    /// `v`'s range `r`, narrowed by the fact `t cmp other` if `t` is an
    /// operation on `v`.
    fn derived(&self, r: Range, v: ValueId, cmp: Cmp, t: Operand, other: Operand) -> Range {
        let inverse = || {
            let d = self.definition(t)?;
            let [a, b] = d.args[..] else {
                return None;
            };
            let x = Operand::Value(v);
            match (d.kind, a == x, b == x) {
                (OpKind::Mul, true, true) => Some(Inverse::Square),
                (_, true, true) | (_, false, false) => None,
                (OpKind::Add, true, false) => self.of(b).map(Inverse::Plus),
                (OpKind::Add, false, true) => self.of(a).map(Inverse::Plus),
                (OpKind::Sub, true, false) => self.of(b).map(Inverse::Minus),
                (OpKind::Sub, false, true) => self.of(a).map(Inverse::From),
                (OpKind::Mul, true, false) => self.of(b).map(Inverse::Times),
                (OpKind::Mul, false, true) => self.of(a).map(Inverse::Times),
                _ => None,
            }
        };
        match (inverse(), self.of(t), self.of(other)) {
            (Some(inverse), Some(result), Some(bound)) => derived(r, inverse, result, cmp, bound),
            _ => r,
        }
    }
}

/// A fact as `x cmp other`, if exactly one side of it is `x`.
fn about(x: Operand, fact: Fact) -> Option<(Cmp, Operand)> {
    match (fact.left == x, fact.right == x) {
        (true, false) => Some((fact.cmp, fact.right)),
        (false, true) => Some((mirrored(fact.cmp), fact.left)),
        _ => None,
    }
}

/// Finds the ranges, by sweeps over the function until nothing changes.
struct Solver<'a> {
    f: &'a Function,
    ranges: &'a mut Ranges,
    thresholds: Vec<f64>,
    /// How many times each range grew where that counts.
    grown: FxHashMap<ValueId, u32>,
    /// The block that defines each value.
    home: Vec<Option<BlockId>>,
    /// The parameters that count, with the least and the greatest step.
    counters: FxHashMap<ValueId, (f64, f64)>,
    /// Whether control can come back to each block: only there may a range grow
    /// without end, however many ways lead to it.
    is_cyclic: Vec<bool>,
    /// The blocks whose values changed in this sweep and the last one.
    changed_in: BitSet,
    changed_before: BitSet,
    sweeps: u32,
}

impl<'a> Solver<'a> {
    fn new(f: &'a Function, ranges: &'a mut Ranges) -> Solver<'a> {
        let mut home = vec![None; f.value_count()];
        for (b, block) in f.each_block() {
            let defined = block.instrs.iter().flat_map(Instr::defs);
            for v in block.params.iter().copied().chain(defined) {
                home[v.index()] = Some(b);
            }
        }
        let counters = counters(f, ranges);
        let successors: Vec<Vec<usize>> = (0..f.block_count())
            .map(|b| {
                f[BlockId::from(b)]
                    .terminator
                    .edges()
                    .map(|e| e.target.index())
                    .collect()
            })
            .collect();
        let mut is_cyclic = vec![false; f.block_count()];
        for part in components(&successors) {
            let is_loop = part.len() > 1 || successors[part[0]].contains(&part[0]);
            for b in part {
                is_cyclic[b] = is_loop;
            }
        }
        Solver {
            is_cyclic,
            f,
            thresholds: thresholds(f, &ranges.dom, &counters),
            counters,
            ranges,
            grown: FxHashMap::default(),
            home,
            changed_in: BitSet::new(),
            changed_before: BitSet::new(),
            sweeps: 0,
        }
    }

    /// A step is skipped when nothing it reads changed since it last ran to no
    /// effect: it would have none again, so the sweeps find what full ones,
    /// with `runs_all`, would. Returns how many it took.
    fn solve(&mut self, runs_all: bool) -> u32 {
        let mut steps: Vec<Step> = Vec::new();
        // The steps that read each value, or set it.
        let mut users: Vec<Vec<u32>> = vec![Vec::new(); self.f.value_count()];
        let mut add = |step: Step, values: &mut dyn Iterator<Item = Operand>| {
            for v in values.filter_map(|x| x.value()) {
                users[v.index()].push(steps.len() as u32);
            }
            steps.push(step);
        };
        for b in &self.ranges.dom.rpo {
            let block = &self.f[*b];
            for (n, i) in block.instrs.iter().enumerate() {
                let defs = i.defs().map(Operand::Value);
                add(Step::Instr(*b, n), &mut i.uses().into_iter().chain(defs));
            }
            let tested: Vec<Operand> = match &block.terminator {
                Terminator::Branch { left, right, .. } => [*left, *right]
                    .into_iter()
                    .flat_map(|x| self.ranges.operands_behind(x))
                    .collect(),
                _ => Vec::new(),
            };
            for (edge, e) in block.terminator.edges().enumerate() {
                for (param, arg) in self.f[e.target].params.iter().zip(&e.args) {
                    // An undef is never read.
                    if self.f[*param].ty != Scalar::Number || matches!(arg, Operand::Undef(_)) {
                        continue;
                    }
                    let step = Step::Argument {
                        block: *b,
                        edge,
                        param: *param,
                        arg: *arg,
                    };
                    let read = [Operand::Value(*param), *arg].into_iter();
                    add(step, &mut read.chain(tested.iter().copied()));
                }
            }
        }

        // The values whose range in some block each value's range narrows.
        let mut narrows: FxHashMap<ValueId, Vec<ValueId>> = FxHashMap::default();
        #[expect(clippy::iter_over_hash_type, reason = "only marks steps as due")]
        for (v, facts) in &self.ranges.facts {
            for (_, fact) in facts {
                for side in [fact.left, fact.right] {
                    let behind = self.ranges.operands_behind(side);
                    for x in behind.filter_map(|x| x.value()).filter(|x| x != v) {
                        let narrowed = narrows.entry(x).or_default();
                        if !narrowed.contains(v) {
                            narrowed.push(*v);
                        }
                    }
                }
            }
        }

        let mut due = vec![true; steps.len()];
        let mut changed = true;
        while changed {
            self.sweeps += 1;
            self.changed_before = std::mem::take(&mut self.changed_in);
            changed = false;
            for n in 0..steps.len() {
                if !(std::mem::take(&mut due[n]) || runs_all) || !self.step(steps[n]) {
                    continue;
                }
                changed = true;
                let set: Vec<ValueId> = match steps[n] {
                    Step::Instr(b, i) => self.f[b].instrs[i].defs().collect(),
                    Step::Argument { param, .. } => vec![param],
                };
                for v in set {
                    let narrowed = narrows.get(&v).map_or(&[][..], Vec::as_slice);
                    // This step is among them.
                    for w in std::iter::once(&v).chain(narrowed) {
                        for k in &users[w.index()] {
                            due[*k as usize] = true;
                        }
                    }
                }
            }
        }
        self.sweeps
    }

    fn step(&mut self, step: Step) -> bool {
        match step {
            Step::Instr(b, n) => self.visit(b, &self.f[b].instrs[n]),
            Step::Argument {
                block,
                edge,
                param,
                arg,
            } => {
                // An argument not reached yet (around a back edge) adds
                // nothing so far.
                if let Some(v) = arg.value()
                    && self.ranges.known[v.index()].is_none()
                {
                    return false;
                }
                let r = self.ranges.on_edge(self.f, arg, block, edge);
                self.set(param, r, true)
            }
        }
    }

    fn visit(&mut self, b: BlockId, i: &Instr) -> bool {
        let f = self.f;
        let at = |x: Operand| self.ranges.at(x, b);
        let is_number = |v: ValueId| f[v].ty == Scalar::Number;
        let (dest, new) = match i {
            Instr::Copy { dest, src } if is_number(*dest) => (*dest, at(*src)),
            Instr::Op { dest, kind, args } if is_number(*dest) => {
                let args: Vec<Option<Range>> = args.iter().map(|a| at(*a)).collect();
                (*dest, apply(*kind, &args))
            }
            Instr::TextRead { dest, codes, index } if is_number(*dest) => {
                // Past the string's ends the result is `null`: no range. After
                // a bounds check, storage selection gave it one, which `set`
                // keeps.
                let size = codes.len() as f64;
                let is_inside = at(*index).is_some_and(|r| -1.0 < r.lo && r.hi < size);
                let of_codes = || {
                    let (least, most) = (codes.iter().min()?, codes.iter().max()?);
                    Some(Range::integers(f64::from(*least), f64::from(*most)))
                };
                let r = if is_inside {
                    of_codes()
                } else {
                    f[*dest].range
                };
                (*dest, r)
            }
            Instr::Mindustry {
                dests, name, args, ..
            } if *name == "rand" => (dests[0], rand_range(at(args[0]))),
            Instr::Mindustry {
                dests, name, args, ..
            } if *name == "builtin" && builtin_range(args[0]).is_some() => {
                (dests[0], builtin_range(args[0]))
            }
            _ => {
                let mut changed = false;
                for d in i.defs() {
                    if is_number(d) && self.ranges.known[d.index()].is_none() {
                        self.ranges.known[d.index()] = Some(f[d].range);
                        changed = true;
                    }
                }
                return changed;
            }
        };
        self.set(dest, new, false)
    }

    fn set(&mut self, v: ValueId, new: Option<Range>, widen: bool) -> bool {
        let given = self.f[v].range;
        let new = meet(new, given);
        let old = match self.ranges.known[v.index()] {
            None => {
                self.ranges.known[v.index()] = Some(new);
                return true;
            }
            Some(None) => return false,
            Some(Some(old)) => old,
        };
        let mut merged = new.map(|new| old.join(new));
        if merged == Some(old) {
            return false;
        }
        let home = self.home[v.index()];
        if let Some(b) = home {
            self.changed_in.insert(b.index());
        }
        if let Some(grown) = merged
            && widen
            && home.is_some_and(|b| self.is_cyclic[b.index()])
            && !home.is_some_and(|b| self.before_changed(b))
        {
            let times = self.grown.entry(v).or_default();
            *times += 1;
            if *times > WIDEN_AFTER {
                let widened = widened(&self.thresholds, old, grown, *times);
                merged = meet(widened.or_else(|| self.counted(v, old)), given);
            }
        }
        // Growth that the given range cuts off again, where a branch contradicts
        // it, changes nothing: taking it for a change would never end.
        if merged == Some(old) {
            return false;
        }
        self.ranges.known[v.index()] = Some(merged);
        true
    }

    /// The range of a counter that had `old` before it grew past every
    /// threshold: it only goes one way from where it starts, and not far.
    fn counted(&self, v: ValueId, old: Range) -> Option<Range> {
        let (least, most) = *self.counters.get(&v)?;
        let is_near = old.integer && old.magnitude() <= NEAR;
        (is_near || old.integer && old.magnitude() == COUNTED).then(|| {
            Range::integers(
                if least < 0.0 { -COUNTED } else { old.lo },
                if most > 0.0 { COUNTED } else { old.hi },
            )
        })
    }

    /// Whether a value defined in a block strictly dominating `block` changed
    /// in this sweep or the last one.
    fn before_changed(&self, block: BlockId) -> bool {
        self.sweeps <= PATIENT_SWEEPS
            && (self.changed_in.iter().chain(self.changed_before.iter()))
                .map(BlockId::from)
                .any(|c| c != block && self.ranges.dom.dominates(c, block))
    }
}

/// The number parameters of loop headers that every back edge passes themselves
/// plus a small whole constant, with the least and the greatest of those.
fn counters(f: &Function, ranges: &Ranges) -> FxHashMap<ValueId, (f64, f64)> {
    let mut found = FxHashMap::default();
    for l in loops(f, &ranges.dom) {
        let back: Vec<&Edge> = (l.latches.iter())
            .flat_map(|b| f[*b].terminator.edges())
            .filter(|e| e.target == l.header)
            .collect();
        for (k, p) in f[l.header].params.iter().enumerate() {
            let steps: Option<Vec<f64>> = (back.iter())
                .map(|e| {
                    let c = ranges.offset(e.args[k], (*p).into())?;
                    (c.abs() <= MAX_STEP).then_some(c)
                })
                .collect();
            if let Some(steps) = steps.filter(|steps| !steps.is_empty()) {
                let least = steps.iter().copied().fold(f64::INFINITY, f64::min);
                let most = steps.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                found.insert(*p, (least, most));
            }
        }
    }
    found
}

/// `new` with the bounds that grew moved out to a threshold: the next one, or
/// past [`WIDEN_FASTER`] `times` one further out, but the last one before none.
fn widened(thresholds: &[f64], old: Range, new: Range, times: u32) -> Option<Range> {
    let skip = if times > WIDEN_FASTER {
        1_usize << (times - WIDEN_FASTER).min(30)
    } else {
        0
    };
    let (mut lo, mut hi) = (new.lo, new.hi);
    if lo < old.lo {
        lo = match thresholds.partition_point(|t| *t <= lo).checked_sub(1) {
            Some(n) => thresholds[n.saturating_sub(skip)],
            None => f64::NEG_INFINITY,
        };
    }
    if hi > old.hi {
        let n = thresholds.partition_point(|t| *t < hi);
        hi = if n < thresholds.len() {
            thresholds[(n + skip).min(thresholds.len() - 1)]
        } else {
            f64::INFINITY
        };
    }
    Range::checked(lo, hi, new.integer)
}

/// The most different steps of counters that make thresholds.
const MAX_STEPS: usize = 8;

/// Where a growing range may stop: the constants the function computes with, and
/// where its counters stand once a test against one ends them.
fn thresholds(
    f: &Function,
    dom: &Dominators,
    counters: &FxHashMap<ValueId, (f64, f64)>,
) -> Vec<f64> {
    let mut steps: Vec<f64> = (counters.values())
        .flat_map(|(least, most)| [*least, *most])
        .filter(|step| step.abs() > 1.0)
        .collect();
    steps.sort_by(f64::total_cmp);
    steps.dedup();
    steps.truncate(MAX_STEPS);
    let mut is_looped = vec![false; f.value_count()];
    let mut in_loop = vec![false; f.block_count()];
    for found in loops(f, dom) {
        for b in found.blocks() {
            if !std::mem::replace(&mut in_loop[b.index()], true) {
                let defined = f[b].instrs.iter().flat_map(Instr::defs);
                for v in f[b].params.iter().copied().chain(defined) {
                    is_looped[v.index()] = true;
                }
            }
        }
    }
    let mut found = Vec::new();
    for (_, block) in f.each_block() {
        let tested: &[Operand] = match &block.terminator {
            Terminator::Branch { left, right, .. } => &[*left, *right],
            _ => &[],
        };
        let ops = block.instrs.iter().filter_map(|i| match i {
            Instr::Op { args, .. } => Some(args),
            _ => None,
        });
        for x in tested.iter().chain(ops.flatten()) {
            if let Some(r) = constant_range(*x) {
                let c = r.lo;
                found.extend([c, c - 1.0, c + 1.0, c.floor(), c.ceil()]);
                if tested.contains(x) {
                    // From `c - 1` and from `c`, for `<` and `<=`.
                    found.extend(steps.iter().flat_map(|by| [c + by, c + by - by.signum()]));
                }
            } else if let Operand::Value(v) = x
                && let Some(r) = f[*v].range
                && !tested.is_empty()
                && !is_looped[v.index()]
            {
                // A loop bound of known range: a counter tested against it
                // stops at that range's ends. Only the ends themselves, and
                // only for values computed outside loops, whose ranges no
                // widening produced: thresholds derived from thresholds would
                // never settle. An end past [`NEAR`] is where a counter was taken
                // to stay ([`COUNTED`]), or was worked out from that: with
                // `n + 1` tested after the loop, `n` would stop one further on
                // each time the ranges are found.
                found.extend([r.lo, r.hi].into_iter().filter(|x| x.abs() <= NEAR));
            }
        }
    }
    // `+ 0.0` makes one zero of the two.
    let mut found: Vec<f64> = found.into_iter().map(|x| x + 0.0).collect();
    found.sort_by(f64::total_cmp);
    found.dedup();
    found
}

/// Ranges of built-in variables that are facts of the game (OPTIMIZE.md O10), never
/// null: counts it keeps as Java ints (`LogicBlock`), never negative or fractional, and
/// its clock (`GlobalVars`), which starts at 0 and only counts up. The clock is taken to
/// stay within [`COUNTED`], as counters are: in milliseconds, over 100,000 years.
fn builtin_range(x: Operand) -> Option<Range> {
    let Operand::Symbol(name, _) = x else {
        return None;
    };
    match name.as_str() {
        "links" | "ipt" => Some(Range::integers(0.0, 2_147_483_647.0)),
        "time" | "tick" | "second" | "minute" => Range::checked(0.0, COUNTED, false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::opt::optimize;

    fn lowered(source: &str) -> Program {
        let (program, analysis) = crate::semantics::check_source(source).unwrap();
        assert!(analysis.is_ok(), "{:?}", analysis.errors);
        crate::ir::lower(&program, &analysis, false)
    }

    /// The counter's range once grew to one constant of the loop at a time, a
    /// sweep for each (OPTIMIZE.md O10).
    #[test]
    fn ranges_settle_past_hundreds_of_thresholds() {
        let tests: String = (0..2000)
            .step_by(10)
            .map(|n| format!("if c > {n}.5 {{ s += {n}; }} "))
            .collect();
        let source = format!("let mut s = 0; for c in 1..@links {{ {tests} }} print(s);");
        let program = lowered(&source);
        assert!(Ranges::solved(&program.main, &program.arrays, false).1 < 60);
    }

    #[test]
    fn skipping_steps_finds_the_same_ranges() {
        let sources = [
            include_str!("../../../../../examples/01_formation.mist"),
            include_str!("../../../../../examples/02_reactor_safety.mist"),
            include_str!("../../../../../examples/07_conveyor_upgrade.mist"),
            include_str!("../../../../../examples/08_primes.mist"),
            include_str!("../../../../../examples/09_tour.mist"),
            include_str!("../../../../../bench/histogram.mist"),
            include_str!("../../../../../bench/sort.mist"),
        ];
        for source in sources {
            let mut program = lowered(source);
            // As lowered, then optimized.
            for _ in 0..2 {
                for f in program.each_function() {
                    let (skipping, sweeps) = Ranges::solved(f, &program.arrays, false);
                    let (full, all) = Ranges::solved(f, &program.arrays, true);
                    assert_eq!(skipping.known, full.known, "{}", f.name);
                    assert_eq!(sweeps, all, "{}", f.name);
                }
                optimize(&mut program);
            }
        }
    }
}
