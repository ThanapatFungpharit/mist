//! Loop optimizations (OPTIMIZE.md §5, O7 and O8).
//!
//! Both passes only work on a loop whose header has exactly one predecessor
//! outside the loop, ending in a `jump` to the header: its **preheader**.
//! `while` and `for` lowering always produce one. No preheader is created: an
//! empty one would be threaded away again by control-flow simplification, and
//! the passes would never reach a fixed point (O3).

use rustc_hash::{FxHashMap, FxHashSet};

use super::Context;
use crate::analysis::dominators::{Dominators, Loop, loops};
use crate::analysis::fold::integer_of;
use crate::analysis::ranges::{Ranges, mirrored};
use crate::analysis::summary::{Summaries, written_arrays};
use crate::intern::Name;
use crate::ir::*;
use crate::mlog::{Cmp, OpKind};
use crate::numbers::EXACT_INT;

/// Moves loop-invariant instructions to the loop's preheader (O7):
///
/// - pure ones (`op`, `copy`, `pure` Mindustry operations) always. In a loop
///   that runs zero times this runs one instruction that wasn't needed,
///   against one saved per iteration;
/// - an `elem` only when its indices are proven in range at the preheader, so
///   it can't `stop` the program where the loop wouldn't have (IR.md §4.2);
/// - after storage selection, a `key`, `address` or `slot`: each only names
///   where an element is and can't trap. The `check` guarding its index stays
///   where it is (STORAGE.md M3);
/// - a `load` of a hoisted or outside `elem`, `key`, `address` or `slot` when
///   nothing in the loop may write its array.
///
/// A moved value loses its range: the range may rest on branch conditions that
/// held where it was, not in the preheader (O10).
pub fn licm(f: &mut Function, context: &Context) -> bool {
    let dom = Dominators::new(f);
    let found = loops(f, &dom);
    if found.is_empty() {
        return false;
    }
    let mut hoister = Hoister {
        arrays: context.arrays,
        array_of: selected_arrays(f),
        ranges: None,
    };
    let mut changed = false;
    for l in &found {
        if let Some(pre) = l.preheader(f, &dom) {
            changed |= hoister.hoist(f, &dom, l, pre);
        }
    }
    changed
}

/// The array of each element reference: made by `elem`, or after storage
/// selection by `slot`, or by a `key` or `address` that records its array
/// (STORAGE.md M3). A reference missing here is taken to reach any array.
fn selected_arrays(f: &Function) -> FxHashMap<ValueId, ArrayId> {
    f.instrs()
        .filter_map(|i| match i {
            Instr::Elem { dest, array, .. }
            | Instr::Slot { dest, array, .. }
            | Instr::Key {
                dest,
                array: Some(array),
                ..
            }
            | Instr::Address {
                dest,
                array: Some(array),
                ..
            } => Some((*dest, *array)),
            _ => None,
        })
        .collect()
}

struct Hoister<'a> {
    arrays: &'a Arrays,
    array_of: FxHashMap<ValueId, ArrayId>,
    /// Computed once, when first needed: instructions move, but a value that
    /// moved isn't asked about.
    ranges: Option<Ranges>,
}

/// What a loop defines and writes, as its instructions leave it.
struct Moving {
    pre: BlockId,
    is_inside: Vec<bool>,
    hoisted: FxHashSet<ValueId>,
    /// The arrays the loop may write, or `None` for any array.
    written: Option<FxHashSet<ArrayId>>,
}

impl Hoister<'_> {
    fn hoist(&mut self, f: &mut Function, dom: &Dominators, l: &Loop, pre: BlockId) -> bool {
        let mut is_inside = vec![false; f.value_count()];
        for b in l.blocks() {
            let block = &f[b];
            let defined = block.instrs.iter().flat_map(Instr::defs);
            for v in defined.chain(block.params.iter().copied()) {
                is_inside[v.index()] = true;
            }
        }
        let mut moving = Moving {
            pre,
            is_inside,
            hoisted: FxHashSet::default(),
            written: self.written(f, l),
        };
        let mut changed = false;
        for b in dom.rpo.iter().filter(|b| l.contains(**b)) {
            let is_moved: Vec<bool> = (f[*b].instrs.iter())
                .map(|i| {
                    let moves = self.is_movable(f, i, &moving);
                    if moves {
                        for d in i.defs() {
                            moving.is_inside[d.index()] = false;
                            moving.hoisted.insert(d);
                        }
                    }
                    moves
                })
                .collect();
            if !is_moved.contains(&true) {
                continue;
            }
            changed = true;
            for (mut i, moves) in std::mem::take(&mut f[*b].instrs).into_iter().zip(is_moved) {
                if !moves {
                    f[*b].instrs.push(i);
                    continue;
                }
                if let Instr::Elem { checked, .. } = &mut i {
                    *checked = false;
                }
                for d in i.defs() {
                    f[d].range = None;
                }
                f[pre].instrs.push(i);
            }
        }
        changed
    }

    fn written(&self, f: &Function, l: &Loop) -> Option<FxHashSet<ArrayId>> {
        // Without summaries here, a call writes what it is given.
        let unknown = Summaries::default();
        let mut written = FxHashSet::default();
        for i in l.blocks().flat_map(|b| &f[b].instrs) {
            match i {
                Instr::Store { elem, .. } => {
                    written.insert(*self.array_of.get(elem)?);
                }
                Instr::CopyArray { dest, .. } => {
                    written.insert(*dest);
                }
                Instr::Call {
                    dests,
                    function,
                    args,
                    ..
                } => written.extend(written_arrays(*function, dests, args, &unknown)),
                _ => {}
            }
        }
        Some(written)
    }

    fn is_movable(&mut self, f: &Function, i: &Instr, moving: &Moving) -> bool {
        let mut is_invariant = true;
        i.for_each_use(|x| {
            is_invariant &= x.value().is_none_or(|v| !moving.is_inside[v.index()]);
        });
        if !is_invariant {
            return false;
        }
        match i {
            // A bank's table is written once, before anything else, and a
            // constant string gives `null` past its ends. A key, address or
            // slot only names an element; its bounds check is a `check` of its
            // own, which stays in the loop.
            Instr::Op { .. }
            | Instr::Copy { .. }
            | Instr::Bank { .. }
            | Instr::TextRead { .. }
            | Instr::Key { .. }
            | Instr::Address { .. }
            | Instr::Slot { .. } => true,
            Instr::Mindustry { effect, .. } => *effect == Effect::Pure,
            Instr::Elem { array, indices, .. } => {
                // Ranges of values moved from this loop are stale. Proven or
                // not where it was, the elem is checked again at the
                // preheader.
                let is_stale = |x: &Operand| x.value().is_some_and(|v| moving.hoisted.contains(&v));
                !indices.iter().any(is_stale) && {
                    let ranges = (self.ranges).get_or_insert_with(|| Ranges::new(f, self.arrays));
                    ranges.in_bounds(indices, &self.arrays[*array].dims, moving.pre)
                }
            }
            Instr::Load { elem, .. } => {
                let array = self.array_of.get(elem);
                (array.zip(moving.written.as_ref())).is_some_and(|(a, w)| !w.contains(a))
            }
            _ => false,
        }
    }
}

/// Replaces `m = i * c` by an induction variable of its own, when that removes
/// an instruction (O8).
///
/// The case handled: a loop counter `i` that starts at an integer constant and
/// steps by an integer constant, used only by its own step, by one `mul i, c`,
/// and by branches comparing it with integer constants. `i` is then replaced
/// by `j = i * c`: it starts at `start * c`, steps by `step * c`, and the
/// branches compare it with `n * c`. The multiply is gone and nothing is
/// added, so the loop body has one instruction fewer. Every number involved is
/// an integer of at most 2^53, so the products are exact and the comparisons
/// keep their outcome.
pub fn strength_reduction(f: &mut Function, _: &Context) -> bool {
    let dom = Dominators::new(f);
    for l in loops(f, &dom) {
        let (Some(pre), [latch]) = (l.preheader(f, &dom), &l.latches[..]) else {
            continue;
        };
        if !matches!(f[*latch].terminator, Terminator::Jump(_)) {
            continue;
        }
        for k in 0..f[l.header].params.len() {
            if let Some(found) = Induction::find(f, l.header, pre, *latch, k) {
                found.reduce(f);
                return true;
            }
        }
    }
    false
}

/// A loop counter that only counts the multiples of a constant.
struct Induction {
    header: BlockId,
    /// Which parameter of the header the counter is.
    k: usize,
    counter: ValueId,
    enter: (BlockId, usize),
    back: (BlockId, usize),
    start: i64,
    step: i64,
    /// The block and the place of `counter + step`, and of `counter * factor`.
    step_at: (BlockId, usize),
    mul_at: (BlockId, usize),
    factor: i64,
    /// The blocks whose branch compares the counter with a constant.
    tests: Vec<BlockId>,
}

impl Induction {
    fn find(
        f: &Function,
        header: BlockId,
        pre: BlockId,
        latch: BlockId,
        k: usize,
    ) -> Option<Induction> {
        let counter = f[header].params[k];
        let range = f[counter].range.filter(|r| r.integer)?;
        if f[counter].ty != Scalar::Number {
            return None;
        }
        let (enter, back) = ((pre, 0), (latch, 0));
        let start = integer_of(f.edge(enter).args[k])?;
        let next = f.edge(back).args[k].value()?;
        let is_counter = |x: &Operand| *x == Operand::Value(counter);
        let is_next = |x: &Operand| *x == Operand::Value(next);

        let mut step = None;
        let mut mul = None;
        let mut tests = Vec::new();
        let mut bounds = Vec::new();
        for (b, block) in f.each_block() {
            for (n, i) in block.instrs.iter().enumerate() {
                let uses = i.uses();
                match uses.iter().filter(|x| is_counter(x)).count() {
                    0 if uses.iter().any(is_next) => return None,
                    0 => continue,
                    1 => {}
                    _ => return None,
                }
                let Instr::Op { dest, kind, args } = i else {
                    return None;
                };
                let [left, right] = args[..] else {
                    return None;
                };
                let by = integer_of(if is_counter(&left) { right } else { left });
                let by = by.filter(|c| *c != 0)?;
                match kind {
                    OpKind::Add if *dest == next && step.is_none() => step = Some((by, (b, n))),
                    OpKind::Mul if mul.is_none() => mul = Some((by, (b, n))),
                    _ => return None,
                }
            }
            // Every terminator, `return` included: the counter may only be
            // compared with an integer constant, and the step only passed on
            // the back edge.
            let uses = block.terminator.uses();
            match uses.iter().filter(|x| is_counter(x)).count() {
                0 => {}
                1 => {
                    let Terminator::Branch {
                        cmp, left, right, ..
                    } = &block.terminator
                    else {
                        return None;
                    };
                    let bound = match (is_counter(left), is_counter(right)) {
                        (true, _) => *right,
                        (_, true) => *left,
                        _ => return None,
                    };
                    if matches!(cmp, Cmp::Equal | Cmp::NotEqual) {
                        return None;
                    }
                    bounds.push(integer_of(bound)?);
                    tests.push(b);
                }
                _ => return None,
            }
            let passed = uses.iter().filter(|x| is_next(x)).count();
            if passed > usize::from(b == latch) {
                return None;
            }
        }
        let ((step, step_at), (factor, mul_at)) = (step?, mul?);

        // Every number the loop then computes is exact.
        let c = factor as f64;
        let (start_at, by) = (start as f64, step as f64);
        let values = [start_at, by, range.lo, range.hi, range.hi + by.abs()];
        let bounds = bounds.into_iter().map(|n| n as f64);
        let is_exact = |x: f64| (x * c).abs() <= EXACT_INT;
        (values.into_iter().chain(bounds).all(is_exact)).then_some(Induction {
            header,
            k,
            counter,
            enter,
            back,
            start,
            step,
            step_at,
            mul_at,
            factor,
            tests,
        })
    }

    /// Puts a counter of the products in the place of the counter and of the
    /// multiplication's result.
    fn reduce(self, f: &mut Function) {
        let c = self.factor;
        let hint = f[self.counter].hint;
        let hint = if hint.is_empty() { "i" } else { &hint };
        let value = Value {
            ty: Scalar::Number,
            hint: Name::new(format!("{hint}*{c}")),
            range: None,
        };
        let (counter, next) = (f.add_value(value), f.add_value(value));
        f[self.header].params[self.k] = counter;
        f.edge_mut(self.enter).args[self.k] = Operand::number(self.start * c);
        f.edge_mut(self.back).args[self.k] = next.into();
        for b in self.tests {
            let Terminator::Branch {
                cmp, left, right, ..
            } = &mut f[b].terminator
            else {
                unreachable!("a branch tests the counter");
            };
            if c < 0 {
                *cmp = mirrored(*cmp);
            }
            for x in [left, right] {
                *x = match integer_of(*x) {
                    Some(n) => Operand::number(n * c),
                    None => counter.into(),
                };
            }
        }
        let (b, n) = self.step_at;
        f[b].instrs[n] = Instr::Op {
            dest: next,
            kind: OpKind::Add,
            args: vec![counter.into(), Operand::number(self.step * c)],
        };
        let (b, n) = self.mul_at;
        let mul = f[b].instrs.remove(n);
        f.substitute(&mul.defs().map(|m| (m, counter.into())).collect());
    }
}
