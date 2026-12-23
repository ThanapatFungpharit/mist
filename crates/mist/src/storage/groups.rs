//! The arrays that must share a layout, and how the program uses them.

use std::rc::Rc;

use indexmap::{IndexMap, IndexSet};
use rustc_hash::FxHashMap;

use crate::analysis::weights::block_weights;
use crate::intern::Name;
use crate::ir::*;
use crate::numbers::sum;

/// Which arrays share a layout.
#[derive(Default)]
pub(super) struct Groups {
    parents: FxHashMap<ArrayId, ArrayId>,
}

impl Groups {
    /// The array that stands for `a`'s group.
    pub fn find(&mut self, mut a: ArrayId) -> ArrayId {
        while let Some(parent) = self.parents.get(&a).copied() {
            if let Some(above) = self.parents.get(&parent).copied() {
                self.parents.insert(a, above);
            }
            a = parent;
        }
        a
    }

    pub fn union(&mut self, a: ArrayId, b: ArrayId) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.parents.insert(a, b);
        }
    }
}

/// One index of an element, with what its function knows of it.
#[derive(Clone, Copy)]
pub(super) struct Index {
    pub operand: Operand,
    pub range: Option<Range>,
}

impl Index {
    pub fn is_constant(self) -> bool {
        matches!(self.operand, Operand::Const(_))
    }

    /// Whether it is only known at run time.
    pub fn is_value(self) -> bool {
        matches!(self.operand, Operand::Value(_))
    }

    pub fn is_integer(self) -> bool {
        self.range.is_some_and(|r| r.integer)
    }
}

pub(super) type Indices = Rc<[Index]>;

/// Whether an element's place is only known at run time.
pub(super) fn is_dynamic(indices: &[Index]) -> bool {
    indices.iter().any(|x| x.is_value())
}

/// A `load`, or a `store` of a value, of a selected element.
pub(super) struct Access {
    pub stored: Option<Operand>,
    pub indices: Indices,
    pub weight: f64,
}

/// Arrays that share a layout, and their uses, each with its weight: how many
/// times it is expected to run.
pub(super) struct Group {
    pub arrays: Vec<ArrayId>,
    pub element: Scalar,
    pub dims: Vec<u64>,
    pub hint: Name,
    /// Each `elem`.
    pub elems: Vec<(Indices, f64)>,
    /// The weight of each `load` and `store`.
    pub accesses: Vec<f64>,
    /// Each `load` and `store`.
    pub ops: Vec<Access>,
    /// The elements each `copy_array` into the group copies.
    pub copies: Vec<(u64, f64)>,
    /// The arrays those copy from.
    pub copied_from: Vec<ArrayId>,
    pub is_copied_out: bool,
    /// Whether the leading indices of every copy, in and out, are constants.
    pub is_copied_at_constants: bool,
    /// Whether no `store` can store `null`.
    pub stores_no_null: bool,
    /// The constant string that could hold the group (§5.8).
    pub text: Option<Text>,
}

impl Group {
    pub fn new(element: Scalar, dims: Vec<u64>, hint: Name) -> Group {
        Group {
            arrays: Vec::new(),
            element,
            dims,
            hint,
            elems: Vec::new(),
            accesses: Vec::new(),
            ops: Vec::new(),
            copies: Vec::new(),
            copied_from: Vec::new(),
            is_copied_out: false,
            is_copied_at_constants: true,
            stores_no_null: true,
            text: None,
        }
    }

    pub fn size(&self) -> u64 {
        self.dims.iter().product()
    }

    /// Whether it is copied whole, or a part of it.
    pub fn is_copied(&self) -> bool {
        self.is_copied_out || !self.copies.is_empty()
    }

    /// How many times an element at a run-time index is expected to be
    /// selected: what it costs, in steps, not to have base 0 (§5.3).
    pub fn run_time(&self) -> f64 {
        let dynamic = self.elems.iter().filter(|(indices, _)| is_dynamic(indices));
        sum(dynamic.map(|(_, weight)| *weight))
    }
}

/// The arrays `f` uses, its parameters first, then the others in the order they
/// first appear.
pub(super) fn arrays_of(f: &Function) -> IndexSet<ArrayId> {
    let mut found: IndexSet<ArrayId> = f.array_params().collect();
    for (_, block) in f.each_block() {
        for i in &block.instrs {
            i.for_each_array(|a| {
                found.insert(a);
            });
        }
        found.extend(block.terminator.arrays());
    }
    found
}

/// Whether a value that is stored can't be `null`.
fn is_never_null(f: &Function, x: Operand) -> bool {
    match x {
        Operand::Const(_) => true,
        Operand::Value(v) => f[v].ty != Scalar::Number || f[v].range.is_some(),
        Operand::Symbol(_, ty) => ty != Scalar::Number,
        Operand::Undef(_) => false,
    }
}

/// The groups of a program's arrays, and the number of each array's.
pub(super) fn collect(
    program: &Program,
    groups: &mut Groups,
) -> (Vec<Group>, FxHashMap<ArrayId, usize>) {
    let every: IndexSet<ArrayId> = program.each_function().flat_map(arrays_of).collect();
    let mut members: IndexMap<ArrayId, Group> = IndexMap::new();
    let mut group_of = FxHashMap::default();
    for a in every {
        let entry = members.entry(groups.find(a));
        group_of.insert(a, entry.index());
        let array = &program.arrays[a];
        let group =
            entry.or_insert_with(|| Group::new(array.element, array.dims.clone(), Name::default()));
        group.arrays.push(a);
        if group.hint.is_empty() {
            group.hint = array.hint;
        }
    }
    let mut found: Vec<Group> = members.into_values().collect();
    for g in &mut found {
        if g.hint.is_empty() {
            g.hint = Name::new("array");
        }
    }
    for f in program.each_function() {
        let weights = block_weights(f);
        let mut elems: FxHashMap<ValueId, (usize, Indices)> = FxHashMap::default();
        for (b, block) in f.each_block() {
            let weight = weights[b.index()];
            for i in &block.instrs {
                match i {
                    Instr::Elem {
                        dest,
                        array,
                        indices,
                        ..
                    } => {
                        let k = group_of[array];
                        let index = |x: &Operand| Index {
                            operand: *x,
                            range: x.value().and_then(|v| f[v].range),
                        };
                        let indices: Indices = indices.iter().map(index).collect();
                        found[k].elems.push((indices.clone(), weight));
                        elems.insert(*dest, (k, indices));
                    }
                    Instr::Load { elem, .. } => {
                        let (k, indices) = &elems[elem];
                        found[*k].accesses.push(weight);
                        found[*k].ops.push(Access {
                            stored: None,
                            indices: indices.clone(),
                            weight,
                        });
                    }
                    Instr::Store { elem, value } => {
                        let (k, indices) = &elems[elem];
                        let g = &mut found[*k];
                        g.accesses.push(weight);
                        g.ops.push(Access {
                            stored: Some(*value),
                            indices: indices.clone(),
                            weight,
                        });
                        g.stores_no_null &= is_never_null(f, *value);
                    }
                    Instr::CopyArray {
                        dest,
                        dest_indices,
                        src,
                        src_indices,
                        ..
                    } => {
                        let is_constant = (dest_indices.iter().chain(src_indices))
                            .all(|x| matches!(x, Operand::Const(_)));
                        let copied = &program.arrays[*src].dims[src_indices.len()..];
                        let into = &mut found[group_of[dest]];
                        into.copies.push((copied.iter().product(), weight));
                        into.copied_from.push(*src);
                        into.is_copied_at_constants &= is_constant;
                        let from = &mut found[group_of[src]];
                        from.is_copied_out = true;
                        from.is_copied_at_constants &= is_constant;
                    }
                    _ => {}
                }
            }
        }
    }
    (found, group_of)
}
