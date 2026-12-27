//! Tests of one value that become one `read @counter` (CODEGEN.md G4).
//!
//! A `match`, or an `if` chain, tests one value against constants, one `jump` a
//! test. `read @counter "<lines>" x` goes straight to the arm:
//! character `x` of the string is the arm's line.
//!
//! `read` truncates its index, so the arm it picks is the one the tests would
//! pick only for an integer (or `null`, which reads as 0 in both), or where
//! every test is `x < c` or `x >= c` with an integer `c` and `x` isn't
//! negative: truncating such an `x` changes none of them.
//!
//! Past either end of the string, `read` gives NaN, `@counter` keeps its value,
//! and the next line runs. So the value needs no proven range: where it may lie
//! outside the string, the arm for it, usually the default, comes right after
//! the `read`.

use indexmap::IndexMap;
use rustc_hash::FxHashMap;

use super::fold::number_of;
use super::ranges::mirrored;
use crate::content::Content;
use crate::intern::Name;
use crate::ir::*;
use crate::mlog::{Cmp, Value as Computed};
use crate::numbers::is_integer;

/// The fewest tests worth a dispatch: two cost two jumps at most, as the
/// dispatch and its arm's jump would.
pub const MIN_TESTS: usize = 3;
/// The same where the index takes an instruction of its own: an offset, or
/// `sensor @id` for content.
const MIN_TESTS_INDEXED: usize = 4;
/// The longest dispatch string: one character per value of the index.
const MAX_LENGTH: i64 = 512;

/// The `lookup` category of a content type.
pub fn category(ty: Scalar) -> Option<&'static str> {
    match ty {
        Scalar::Item => Some("item"),
        Scalar::Liquid => Some("liquid"),
        Scalar::Block => Some("block"),
        Scalar::UnitType => Some("unit"),
        _ => None,
    }
}

/// An edge out of the tests: the block whose branch it belongs to, and its
/// number there.
pub type Arm = (BlockId, usize);

#[derive(Clone, Debug)]
pub struct Dispatch {
    pub value: ValueId,
    /// The arm for each character.
    pub table: Vec<Arm>,
    /// What is subtracted from the value to get the index.
    pub offset: i64,
    /// Where a value past either end goes, when there may be one.
    pub outside: Option<Arm>,
    /// The blocks of the tests after the first, which emit nothing.
    pub tests: Vec<BlockId>,
    /// Whether the index is `sensor @id` of the value.
    pub content: bool,
    /// For content of which the first of its category is tested: where a value
    /// without an index goes when that isn't where the content with index 0
    /// does. `@id` of `null` is `null`, which reads as 0, and `@id` of content
    /// `lookup` doesn't know, such as `@air`, floors and missiles, is 0 itself
    /// (`GlobalVars`).
    pub absent: Option<Absent>,
}

#[derive(Clone, Copy, Debug)]
pub struct Absent {
    pub arm: Arm,
    /// The name of the content with index 0.
    pub first: Name,
}

/// `value cmp constant`, where a block branches on it.
#[derive(Clone, Copy)]
struct Test {
    cmp: Cmp,
    constant: f64,
}

/// Finds the dispatches of a function.
pub struct Dispatches<'a> {
    pub f: &'a Function,
    pub predecessors: &'a [Vec<BlockId>],
    /// Whether each value is an integer or `null` (`integral_values`).
    pub integral: &'a [bool],
    pub enums: &'a FxHashMap<Name, Vec<(Name, i64)>>,
    pub content: &'a Content,
}

impl Dispatches<'_> {
    /// The number that stands for a constant of type `ty`.
    fn number(&self, x: Operand, ty: Scalar) -> Option<f64> {
        let place = |names: &[Name], name: Name| names.iter().position(|n| *n == name);
        match x {
            Operand::Symbol(name, _) => {
                let names = self.content.get(&Name::new(category(ty)?))?;
                place(names, name).map(|n| n as f64)
            }
            Operand::Const(c) if c.ty() == ty => match c {
                Const::Variant { number, .. } => Some(number as f64),
                _ => number_of(x).filter(|n| n.is_finite()),
            },
            _ => None,
        }
    }

    /// The test `b` ends in, of `value` or, without one, of any value.
    fn test(&self, b: BlockId, value: Option<ValueId>) -> Option<(ValueId, Test)> {
        let Terminator::Branch {
            cmp, left, right, ..
        } = &self.f[b].terminator
        else {
            return None;
        };
        let sides = [(*left, *cmp, *right), (*right, mirrored(*cmp), *left)];
        sides.into_iter().find_map(|(v, cmp, c)| {
            let v = v
                .value()
                .filter(|v| value.is_none_or(|value| value == *v))?;
            let ty = self.f[v].ty;
            let constant = self.number(c, ty)?;
            let is_equality = matches!(cmp, Cmp::Equal | Cmp::NotEqual);
            (ty == Scalar::Number || is_equality).then_some((v, Test { cmp, constant }))
        })
    }

    /// `b`'s test and those after it: each alone in a block reached only from
    /// another of them. None if their constants lie too far apart for a string.
    fn tests(&self, b: BlockId) -> Option<(ValueId, IndexMap<BlockId, Test>)> {
        let (value, first) = self.test(b, None)?;
        let is_short = self.has_few_values(value);
        let (mut least, mut most) = (first.constant, first.constant);
        let mut found = IndexMap::from([(b, first)]);
        let mut work = vec![b];
        while let Some(current) = work.pop() {
            for s in self.f[current].successors() {
                let block = &self.f[s];
                if block.params.is_empty()
                    && block.instrs.is_empty()
                    && !found.contains_key(&s)
                    && self.predecessors[s.index()] == [current]
                    && let Some((_, test)) = self.test(s, Some(value))
                {
                    (least, most) = (least.min(test.constant), most.max(test.constant));
                    if !is_short && most - least >= MAX_LENGTH as f64 {
                        return None;
                    }
                    found.insert(s, test);
                    work.push(s);
                }
            }
        }
        Some((value, found))
    }

    /// Every dispatch, by the block it starts in, for the blocks in reverse
    /// postorder: a chain's first test comes before the others.
    pub fn all(&self, order: &[BlockId]) -> IndexMap<BlockId, Dispatch> {
        let mut found = IndexMap::new();
        let mut is_taken = vec![false; self.f.block_count()];
        for b in order {
            if !is_taken[b.index()]
                && let Some(d) = self.find(*b, MIN_TESTS)
            {
                for s in &d.tests {
                    is_taken[s.index()] = true;
                }
                found.insert(*b, d);
            }
        }
        found
    }

    /// Whether `b` tests a value for all of which a string has a character. Otherwise a
    /// dispatch from `b` has an arm `outside`.
    pub fn is_exact(&self, b: BlockId) -> bool {
        let tested = self.test(b, None);
        tested.is_some_and(|(value, _)| self.has_few_values(value))
    }

    fn has_few_values(&self, value: ValueId) -> bool {
        match self.bounds(value) {
            (Some(lo), Some(hi)) => hi.saturating_sub(lo) < MAX_LENGTH,
            _ => false,
        }
    }

    /// The dispatch that the tests starting at `b` become, if there are
    /// `least` of them.
    pub fn find(&self, b: BlockId, least: usize) -> Option<Dispatch> {
        let (value, tests) = self.tests(b)?;
        if tests.len() < least {
            return None;
        }
        let arm = |x: f64| -> Arm {
            let mut current = b;
            loop {
                let test = tests[&current];
                let holds = (test.cmp).holds(Computed::Number(x), Computed::Number(test.constant));
                let side = usize::from(!holds);
                let target = self.f.edge((current, side)).target;
                if target == b || !tests.contains_key(&target) {
                    return (current, side);
                }
                current = target;
            }
        };
        let category = category(self.f[value].ty);
        let is_content = category.is_some();
        if !is_content && !self.truncates(value, tests.values()) {
            return None;
        }
        let constants = || tests.values().map(|t| t.constant);
        let first = constants().fold(f64::INFINITY, f64::min).floor();
        let last = constants().fold(f64::NEG_INFINITY, f64::max).ceil();
        let (low, high) = (arm(first - 1.0), arm(last + 1.0));
        let (first, last) = (first as i64, last as i64);
        // Where the value may lie: below the string, above it, or neither.
        let (lo, hi) = self.bounds(value);
        let (mut start, end, outside) = match (lo, hi) {
            // Every value has a character.
            (Some(lo), Some(hi)) if self.has_few_values(value) => (lo, hi, None),
            _ => {
                let mut below = lo.is_none_or(|lo| lo < first);
                let mut above = hi.is_none_or(|hi| hi > last);
                let (mut start, mut end) = (first, last);
                if below && above && !self.is_same(low, high) {
                    // One of the two sides must fit the string.
                    if let Some(lo) = lo.filter(|lo| last.saturating_sub(*lo) < MAX_LENGTH) {
                        (start, below) = (lo, false);
                    } else {
                        let hi = hi.filter(|hi| hi.saturating_sub(first) < MAX_LENGTH)?;
                        (end, above) = (hi, false);
                    }
                }
                (start, end, above.then_some(high).or(below.then_some(low)))
            }
        };
        let mut offset = 0;
        if start < 0 || end >= MAX_LENGTH {
            offset = start;
        } else if start > 0 {
            // From 0: characters no value reads, or those below the tests.
            if lo.is_some_and(|lo| lo >= 0) || outside.is_some_and(|o| o == arm(0.0)) {
                start = 0;
            } else {
                offset = start;
            }
        }
        if end.saturating_sub(start) >= MAX_LENGTH || end < start {
            return None;
        }
        // Subtracting may round a fraction up to an integer.
        if offset != 0 && !self.integral[value.index()] {
            return None;
        }
        if (offset != 0 || is_content) && tests.len() < MIN_TESTS_INDEXED {
            return None;
        }
        let absent = category
            .filter(|_| start == 0 && constants().any(|c| c == 0.0))
            .map(|category| Absent {
                // Equal to no content tested: every test fails.
                arm: high,
                first: self.content[&Name::new(category)][0],
            });
        Some(Dispatch {
            value,
            table: (start..=end).map(|x| arm(x as f64)).collect(),
            offset,
            outside,
            tests: tests.keys().skip(1).copied().collect(),
            content: is_content,
            absent,
        })
    }

    /// Whether two edges do the same: go to one block, passing nothing.
    fn is_same(&self, a: Arm, b: Arm) -> bool {
        let edge = self.f.edge(a);
        a == b || (edge.target == self.f.edge(b).target && edge.args.is_empty())
    }

    /// Whether truncating `value` changes none of `tests`.
    fn truncates<'t>(&self, value: ValueId, mut tests: impl Iterator<Item = &'t Test>) -> bool {
        let Value { ty, range, .. } = self.f[value];
        self.integral[value.index()]
            || ty.is_enum()
            || range.is_some_and(|r| r.lo >= 0.0)
                && tests.all(|t| {
                    matches!(t.cmp, Cmp::LessThan | Cmp::GreaterThanEq) && is_integer(t.constant)
                })
    }

    /// The least and greatest index `value` may have, where known.
    fn bounds(&self, value: ValueId) -> (Option<i64>, Option<i64>) {
        let Value { ty, range, .. } = self.f[value];
        match ty {
            Scalar::Enum(name) => {
                let numbers = || self.enums[&name].iter().map(|(_, n)| *n);
                (numbers().min(), numbers().max())
            }
            _ if category(ty).is_some() => (Some(0), None),
            _ => match range {
                Some(r) => (Some(r.lo.floor() as i64), Some(r.hi.floor() as i64)),
                None => (None, None),
            },
        }
    }
}
