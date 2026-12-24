//! What a place for a group of arrays costs (STORAGE.md M6).

use std::cmp::Ordering;

use super::groups::{Group, Index, is_dynamic};
use super::{PER_WORD, Strategy};
use crate::intern::Name;
use crate::ir::*;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cost {
    /// Instructions in the program.
    pub size: f64,
    /// Instructions executed, each counted by its weight.
    pub executed: f64,
}

impl std::ops::Add for Cost {
    type Output = Cost;

    fn add(self, other: Cost) -> Cost {
        Cost {
            size: self.size + other.size,
            executed: self.executed + other.executed,
        }
    }
}

impl Cost {
    /// Counts `n` instructions that run `weight` times each.
    fn count(&mut self, n: f64, weight: f64) {
        self.size += n;
        self.executed += n * weight;
    }

    /// Steps first, size breaking ties; or size first.
    pub fn compare(self, other: Cost, prefer_size: bool) -> Ordering {
        let steps = self.executed.total_cmp(&other.executed);
        let size = self.size.total_cmp(&other.size);
        if prefer_size {
            size.then(steps)
        } else {
            steps.then(size)
        }
    }
}

/// Steps a program with a constant string pays to guard the build and hold the
/// string in a variable, on the first run (CODEGEN.md G9).
const FIRST_RUN: f64 = 4.0;

/// Above this many initial stores, the program can't hold them unrolled.
const FILL_LOOP: usize = 1000;

/// Instructions to turn an element's indices into one truncated linear index:
/// truncations, then a multiply and an add per further dimension. A
/// one-dimensional index is usually truncated by the access itself, so it
/// counts none.
fn linear(indices: &[Index]) -> f64 {
    if indices.len() == 1 {
        return 0.0;
    }
    let truncated = indices.iter().filter(|x| x.is_value() && !x.is_integer());
    (truncated.count() + 2 * (indices.len() - 1)) as f64
}

/// `keyed_room`: for a hybrid table, how many elements a free content category
/// would key.
pub(super) fn cost(group: &Group, strategy: Strategy, keyed_room: u64) -> Cost {
    let is_table = matches!(strategy, Strategy::Table | Strategy::Hybrid);
    let size = group.size();
    let prefix = match strategy {
        Strategy::Hybrid => keyed_room.min(size) / 2 * 2,
        _ => 0,
    };
    if strategy == Strategy::Text {
        return text_cost(group);
    }
    let mut cost = Cost::default();
    for (indices, weight) in &group.elems {
        if strategy == Strategy::Scalar || !is_dynamic(indices) {
            continue;
        }
        let linear = linear(indices);
        let per = match strategy {
            Strategy::Memory => 1.0, // an add
            Strategy::Keyed => 2.0,  // lookup and sensor
            // shr, the table's read (and an add), and
            Strategy::Spanned => 4.0,
            _ => {
                // A table call: set the index, and -2, the return address, the
                // jump in, select, the jump back, the copy of the name: seven
                // steps, five lines. A hybrid's keyed elements: a jump to the
                // table side, lookup, sensor, a jump past it.
                let (steps, lines) = if prefix >= size {
                    (2.0, 2.0) // keyed throughout: lookup and sensor
                } else if strategy == Strategy::Table {
                    (7.0, 5.0)
                } else {
                    let keyed = prefix as f64 / size as f64;
                    (4.0 * keyed + 8.0 * (1.0 - keyed), 9.0)
                };
                cost.size += linear + lines;
                cost.executed += (linear + steps) * weight;
                continue;
            }
        };
        cost.count(linear + per, *weight);
    }
    let per_access = if strategy == Strategy::Scalar {
        0.0
    } else {
        1.0
    };
    for weight in &group.accesses {
        cost.count(per_access, *weight);
    }
    let stores = initial_stores(group);
    if strategy != Strategy::Scalar && stores > FILL_LOOP {
        // Past the limit, code generation writes an initialization as a loop: a
        // few lines, three steps an element, ten through a table.
        cost.size -= stores as f64 - 4.0;
        cost.executed += (if is_table { 9.0 } else { 2.0 }) * stores as f64;
    }
    for (n, weight) in &group.copies {
        cost.count((per_access + 1.0) * *n as f64, *weight);
    }
    let declarations = size.div_ceil(6) as f64;
    match strategy {
        Strategy::Keyed => cost.count(declarations, 1.0),
        Strategy::Spanned => cost.count(4.0, 1.0), // the table, written on the first run
        Strategy::Table | Strategy::Hybrid => {
            // The declarations, run once, and the table: two lines a pair.
            cost.count(declarations, 1.0);
            cost.size += (size - prefix) as f64;
        }
        Strategy::Scalar | Strategy::Text | Strategy::Memory => {}
    }
    cost
}

/// A constant string (§5.8): one read per element selected, and one operation
/// more for content, an offset or a divisor. Each is counted an add dearer than
/// that, as [`cost`] counts memory's, whose base is usually 0: what matters is
/// how the two compare. The initialization is gone.
fn text_cost(group: &Group) -> Cost {
    let mut cost = Cost::default();
    let is_adjusted = group.text.as_ref().is_some_and(is_adjusted);
    let extra = if is_adjusted { 3.0 } else { 2.0 };
    for (indices, weight) in group.elems.iter().filter(|(i, _)| is_dynamic(i)) {
        cost.count(linear(indices) + extra, *weight);
    }
    cost.executed += FIRST_RUN;
    cost
}

/// Whether a character needs an operation to become its element.
pub(super) fn is_adjusted(t: &Text) -> bool {
    t.offset != 0 || t.divisor != 1 || t.category.is_some()
}

/// The constant stores at constant indices outside loops: what code generation
/// may write as fill loops.
fn initial_stores(group: &Group) -> usize {
    (group.ops.iter())
        .filter(|op| {
            matches!(op.stored, Some(Operand::Const(_)))
                && op.weight <= 1.0
                && op.indices.iter().all(|x| x.is_constant())
        })
        .count()
}

/// The group of the words that hold a packed group's elements, without any
/// uses.
pub(super) fn words_of(group: &Group) -> Group {
    let hint = Name::new(format!("{}.words", group.hint));
    let words = group.size().div_ceil(PER_WORD);
    Group::new(Scalar::Number, vec![words], hint)
}

/// What packing `group` costs beyond its word accesses, and the group of word
/// accesses: a word `load` per read, a `load` and a `store` per write; one
/// `store` per word for a run of constant stores at constant indices outside
/// loops, as an initialization is merged (§5.5).
pub(super) fn packed_overhead(group: &Group) -> (Group, Cost) {
    let mut cost = Cost::default();
    let mut words = words_of(group);
    let mut initialized = rustc_hash::FxHashSet::default();
    for op in &group.ops {
        let is_constant = op.indices.iter().all(|x| x.is_constant());
        if let (Some(Operand::Const(_)), [x], true) = (op.stored, &op.indices[..], op.weight <= 1.0)
            && let Operand::Const(Const::Number(n)) = x.operand
        {
            initialized.insert(n.trunc().div_euclid(PER_WORD.into()));
            continue;
        }
        let weight = op.weight;
        words.elems.push((op.indices.clone(), weight));
        if !is_constant {
            // idiv and mod, and or i 0 unless i isn't negative.
            let is_plain = matches!(op.indices[..], [x] if x.range.is_some_and(|r| r.lo >= 0.0));
            cost.count(if is_plain { 2.0 } else { 3.0 }, weight);
        }
        let Some(value) = op.stored else {
            words.accesses.push(weight);
            cost.count(if is_constant { 1.0 } else { 2.0 }, weight); // shr and and
            continue;
        };
        words.accesses.extend([weight, weight]);
        let n = match value {
            Operand::Const(Const::Bool(true)) => 2.0, // shl, or
            Operand::Const(_) => 3.0,                 // shl, not, and
            _ => 5.0,
        };
        cost.count(n, weight);
        if is_constant {
            cost.count(-1.0, weight); // the mask folds
        }
    }
    words.accesses.extend(initialized.iter().map(|_| 1.0));
    (words, cost)
}
