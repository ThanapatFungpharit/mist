//! Constants with parts (SEMANTICS.md S21).
//!
//! Their scalars are known wherever they are used. An array may be read at an index that
//! only the program knows, so it is an array of the entry point's, made at its start and
//! lent to the functions that use it, as what a closure uses is (S32).

use rustc_hash::FxHashSet;

use super::expressions::{constant_operand, variant_const};
use super::leaves::Leaf;
use super::places::{Location, PlaceLeaf};
use super::{Lowerer, Slot};
use crate::ir::nodes::*;
use crate::semantics::Type;
use crate::semantics::analysis::{BindingId, BindingKind, Default, TAG};
use crate::semantics::constants::Constant;
use crate::syntax::ast::{Expr, ExprKind, value_field};

impl Lowerer<'_> {
    /// Makes the arrays of the constants that are used.
    pub(super) fn constant_arrays(&mut self, used: &FxHashSet<BindingId>) {
        for (&id, value) in &self.analysis.constants {
            if !used.contains(&id) || !value.has_parts() {
                continue;
            }
            let binding = self.analysis.binding(id);
            let slots = self.constant_slots(&binding.ty, value, &binding.name);
            self.slots.insert(id, slots);
        }
    }

    /// Where the parts of a constant are.
    pub(super) fn constant_place(&mut self, id: BindingId) -> Vec<PlaceLeaf> {
        let ty = &self.analysis.binding(id).ty;
        let value = &self.analysis.constants[&id];
        let leaves = self.leaves.of(ty);
        if !leaves.iter().any(Leaf::is_array) {
            let parts = self.constant_leaves(ty, value);
            return (leaves.iter().zip(parts))
                .map(|(leaf, items)| PlaceLeaf {
                    path: leaf.path.clone(),
                    ty: leaf.ty,
                    at: Location::Value(items[0]),
                })
                .collect();
        }
        if !self.slots.contains_key(&id) {
            // In the default of a parameter, which any function may be the one to pass.
            let slots = self.constant_slots(ty, value, &self.analysis.binding(id).name);
            return self.places_of(ty, &slots);
        }
        self.variable(id)
    }

    fn places_of(&mut self, ty: &Type, slots: &[Slot]) -> Vec<PlaceLeaf> {
        let leaves = self.leaves.of(ty);
        (leaves.iter().zip(slots))
            .map(|(leaf, slot)| PlaceLeaf {
                path: leaf.path.clone(),
                ty: leaf.ty,
                at: match slot {
                    Slot::Var(var) => Location::Var(*var),
                    Slot::Array(a) => Location::Array(*a, Vec::new()),
                    Slot::Part(a, indices) => Location::Array(*a, indices.clone()),
                },
            })
            .collect()
    }

    /// What a literal that leaves out a field of the type `ty` gives it (S37).
    pub(super) fn default_items(&mut self, ty: &Type, default: &Default) -> Vec<Arg> {
        match default {
            Default::Constant(value) => {
                let slots = self.constant_slots(ty, value, "");
                let items = slots.into_iter().map(|slot| match slot {
                    Slot::Var(var) => Arg::Scalar(self.b.read(var)),
                    Slot::Array(a) => {
                        self.temps.insert(a);
                        Arg::Array(a)
                    }
                    Slot::Part(..) => unreachable!("a whole array"),
                });
                items.collect()
            }
            Default::Null => {
                let ty = Scalar::of(ty).expect("'null' is a scalar");
                vec![Arg::Scalar(Operand::null(ty))]
            }
            Default::Wrong => unreachable!("an error"),
        }
    }

    /// Storage that holds the constant `value`.
    fn constant_slots(&mut self, ty: &Type, value: &Constant, name: &str) -> Vec<Slot> {
        let leaves = self.leaves.of(ty);
        let parts = self.constant_leaves(ty, value);
        let mut slots = Vec::new();
        for (leaf, items) in leaves.iter().zip(parts) {
            let hint = leaf.path.hint(name);
            if !leaf.is_array() {
                let var = self.b.declare(leaf.ty, hint);
                self.b.write(var, items[0]);
                slots.push(Slot::Var(var));
                continue;
            }
            let a = self.new_array(leaf, hint);
            for (n, value) in items.into_iter().enumerate() {
                if matches!(value, Operand::Undef(_)) {
                    continue;
                }
                let mut rest = n as u64;
                let mut indices: Vec<Operand> = Vec::new();
                for size in leaf.dims.iter().rev() {
                    indices.push(Operand::number(i128::from(rest % size)));
                    rest /= size;
                }
                indices.reverse();
                let elem = self.elem(a, indices);
                self.b.emit(Instr::Store { elem, value });
            }
            slots.push(Slot::Array(a));
        }
        slots
    }

    /// What each leaf of a constant holds, the elements of an array one after the other.
    fn constant_leaves(&mut self, ty: &Type, value: &Constant) -> Vec<Vec<Operand>> {
        let mut parts = vec![Vec::new(); self.leaves.of(ty).len()];
        self.fill(ty, Some(value), &mut parts);
        parts
    }

    /// Adds what `value`, of the type `ty`, holds. Without a value, nothing reads it.
    fn fill(&mut self, ty: &Type, value: Option<&Constant>, parts: &mut [Vec<Operand>]) {
        match (ty, value) {
            (Type::Array(element, size), value) => {
                let elements = match value {
                    Some(Constant::Array(elements)) => Some(elements),
                    _ => None,
                };
                for n in 0..*size as usize {
                    self.fill(element, elements.map(|e| &e[n]), parts);
                }
            }
            (Type::Struct(name), value) => {
                let analysis = self.analysis;
                let mut rest = parts;
                for (at, (field, ty)) in analysis.structs[name].fields.iter().enumerate() {
                    let (own, others) = rest.split_at_mut(self.leaves.of(ty).len());
                    rest = others;
                    match (value, ty) {
                        (Some(Constant::Made { variant, .. }), Type::Enum(name))
                            if &**field == TAG =>
                        {
                            own[0].push(variant_const(analysis, name, variant).into());
                        }
                        (
                            Some(Constant::Made {
                                variant, values, ..
                            }),
                            ty,
                        ) => {
                            let mut held = values.iter().enumerate();
                            let held = held.find(|(n, _)| value_field(variant, *n) == *field);
                            self.fill(ty, held.map(|(_, x)| x), own);
                        }
                        (Some(Constant::Struct { name, fields }), ty) => {
                            // A tuple has its parts in order.
                            let part = match &**name {
                                "" => fields.get(at),
                                _ => fields.iter().find(|(n, _)| n == field),
                            };
                            self.fill(ty, part.map(|(_, x)| x), own);
                        }
                        (_, ty) => self.fill(ty, None, own),
                    }
                }
            }
            (ty, value) => {
                if let Some(scalar) = Scalar::of(ty) {
                    parts[0].push(match value {
                        Some(value) => constant_operand(self.analysis, value),
                        None => Operand::Undef(scalar),
                    });
                }
            }
        }
    }

    /// Whether `expr` is a constant, or a part of one.
    pub(super) fn is_constant(&self, expr: &Expr) -> bool {
        let mut node = expr;
        while let ExprKind::Field { target, .. } | ExprKind::Index { target, .. } = &node.kind {
            node = target;
        }
        let id = self.analysis.named_binding(node.id);
        id.is_some_and(|id| self.analysis.binding(id).kind == BindingKind::Const)
    }

    /// The value of a constant or a part of one, where the way to it is known.
    pub(super) fn constant_at(&self, expr: &Expr) -> Option<Constant> {
        let mut spine = Vec::new();
        let mut node = expr;
        while let ExprKind::Field { target, .. } | ExprKind::Index { target, .. } = &node.kind {
            spine.push(node);
            node = target;
        }
        let id = self.analysis.named_binding(node.id)?;
        let mut value = self.analysis.constants.get(&id)?;
        for link in spine.into_iter().rev() {
            value = match (&link.kind, value) {
                (ExprKind::Field { name, .. }, Constant::Struct { fields, .. }) => {
                    &fields.iter().find(|(n, _)| n == name)?.1
                }
                (ExprKind::Index { index, .. }, Constant::Array(elements)) => {
                    let at = match &index.kind {
                        ExprKind::Number(n) => *n,
                        _ => match self.constant_at(index)? {
                            Constant::Number(n) => n,
                            _ => return None,
                        },
                    };
                    elements.get(usize::try_from(at.trunc()).ok()?)?
                }
                _ => return None,
            };
        }
        Some(value.clone())
    }
}
