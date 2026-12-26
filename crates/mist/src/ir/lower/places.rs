//! Places: what an assignment writes and a borrow lends.

use super::expressions::constant_operand;
use super::leaves::Path;
use super::ssa::VarId;
use super::{Lowerer, Slot};
use crate::intern::Name;
use crate::ir::nodes::*;
use crate::mlog::{Cmp, OpKind};
use crate::numbers::Number;
use crate::semantics::catalog::{CONTENT_SENSOR, EXPOSED_READ, EXPOSED_WRITE};
use crate::semantics::constants::{id_count, id_of};
use crate::semantics::{BindingId, BindingKind, Resolved};
use crate::syntax::ast::{Expr, ExprKind, UnaryOp};

/// A variable read and written by name: this processor's exposed variable
/// when `processor` is `None`, else a remote processor's (MINDUSTRY.md W6,
/// W7).
#[derive(Clone, Copy)]
pub struct Shared {
    processor: Option<Operand>,
    name: Name,
}

/// One leaf of a place.
#[derive(Clone)]
pub struct PlaceLeaf {
    /// The fields still to select.
    pub path: Path,
    pub ty: Scalar,
    pub at: Location,
}

#[derive(Clone)]
pub enum Location {
    Var(VarId),
    /// An array, or the part of it that leading indices select.
    Array(ArrayId, Vec<Operand>),
    /// A part of a temporary: a fixed value.
    Value(Operand),
    Shared(Shared),
}

/// A place leaf ready to read or write: the `elem` of a full array index is
/// made once (I4).
#[derive(Clone)]
pub struct Access {
    pub ty: Scalar,
    pub at: AccessTo,
}

#[derive(Clone)]
pub enum AccessTo {
    Var(VarId),
    Elem(ValueId),
    Array(ArrayId, Vec<Operand>),
    Value(Operand),
    Shared(Shared),
}

/// The leaves of a `Vec`'s elements, given its own.
pub(super) fn vec_items(places: Vec<PlaceLeaf>) -> Vec<PlaceLeaf> {
    let items = places.into_iter().filter_map(|mut p| {
        p.path = p.path.enter("items")?;
        Some(p)
    });
    items.collect()
}

impl Lowerer<'_> {
    /// The leaves of a place. A chain of fields and indices, such as
    /// `a.b[i].c`, is walked without recursing down it (GRAMMAR.md D16): its
    /// innermost operand first, then each link outwards, each index lowered
    /// in that order.
    pub(super) fn place(&mut self, expr: &Expr) -> Vec<PlaceLeaf> {
        let mut spine = Vec::new();
        let mut first = expr;
        while let ExprKind::Field { target, .. } | ExprKind::Index { target, .. } = &first.kind {
            spine.push(first);
            first = target;
        }
        let mut out = match spine.last() {
            Some(link) if self.is_remote(first) => {
                let ExprKind::Field { name, .. } = &link.kind else {
                    unreachable!("a remote processor has variables only");
                };
                // A remote processor's variable (MINDUSTRY.md W7).
                let shared = Shared {
                    processor: Some(self.scalar(first)),
                    name: Name::new(&**name),
                };
                let ty = self.scalar_type(link.id);
                spine.pop();
                vec![PlaceLeaf {
                    path: Path::default(),
                    ty,
                    at: Location::Shared(shared),
                }]
            }
            _ => self.place_operand(first),
        };
        for link in spine.into_iter().rev() {
            match &link.kind {
                ExprKind::Field { target, name }
                    if &**name == "len"
                        && let Some(size) = self.type_of(target.id).array_len() =>
                {
                    out = vec![PlaceLeaf {
                        path: Path::default(),
                        ty: Scalar::Number,
                        at: Location::Value(Operand::number(size)),
                    }];
                }
                ExprKind::Field { name, .. } => out.retain_mut(|p| match p.path.enter(name) {
                    Some(rest) => {
                        p.path = rest;
                        true
                    }
                    None => false,
                }),
                ExprKind::Index { target, index } => {
                    let i = self.index(index);
                    if self.is_vec(target) {
                        let len = self.vec_len(&out);
                        out = vec_items(out);
                        if !self.is_unsafe {
                            self.test_index(i, len);
                        }
                    }
                    for p in &mut out {
                        let Location::Array(_, indices) = &mut p.at else {
                            unreachable!("only arrays are indexed");
                        };
                        indices.push(i);
                    }
                }
                _ => unreachable!("a link"),
            }
        }
        out
    }

    // `Vec` (SEMANTICS.md S31).

    pub(super) fn is_vec(&self, expr: &Expr) -> bool {
        let t = self.type_of(expr.id).referent();
        self.analysis.vec_parts(t).is_some()
    }

    /// How many elements the `Vec` with these leaves has.
    pub(super) fn vec_len(&mut self, places: &[PlaceLeaf]) -> Operand {
        self.number_of(places, "len")
    }

    /// The field `name`, a number, of the struct with these leaves.
    pub(super) fn number_of(&mut self, places: &[PlaceLeaf], name: &str) -> Operand {
        let len = (places.iter()).find(|p| p.path.enter(name).is_some());
        let len = len.expect("a field of the library");
        let access = self.resolve(vec![PlaceLeaf {
            path: Path::default(),
            ty: len.ty,
            at: len.at.clone(),
        }]);
        match self.read(&access[0]) {
            Arg::Scalar(len) => len,
            Arg::Array(_) => unreachable!("a length is a number"),
        }
    }

    /// The number that an index stands for (SEMANTICS.md S49).
    fn index(&mut self, index: &Expr) -> Operand {
        let ty = self.scalar_type(index.id);
        let value = self.scalar(index);
        let (Some(count), false) = (id_count(self.type_of(index.id)), ty == Scalar::Number) else {
            return match (ty, value) {
                (Scalar::Number, _) => value,
                (_, Operand::Const(Const::Variant { number, .. })) => {
                    Const::Number(Number::Int(number.into())).into()
                }
                _ => self.numbered(value, ty),
            };
        };
        if let Operand::Symbol(name, _) = value {
            return Operand::number(id_of(name.as_str()).expect("checked content"));
        }
        if !self.is_unsafe {
            // `null` would read as id 0.
            let (some, none) = (self.b.new_block(), self.b.new_block());
            self.b
                .branch(Cmp::NotEqual, value, Operand::null(ty), some, none);
            self.stop_in(none);
            self.b.seal(some);
            self.b.block = Some(some);
        }
        let id = self.b.value(Scalar::Number);
        self.b.f[id].range = Some(Range::integers(0.0, (count - 1) as f64));
        let property = Operand::Symbol(Name::new("id"), Scalar::Property);
        self.mindustry(
            vec![id],
            CONTENT_SENSOR,
            vec![value, property],
            Effect::Pure,
        );
        id.into()
    }

    /// Fills the block `b` with a `stop`.
    fn stop_in(&mut self, b: BlockId) {
        self.b.seal(b);
        self.b.block = Some(b);
        self.mindustry(vec![], "stop", vec![], Effect::Writes);
        self.b.terminate(Terminator::Unreachable);
    }

    /// Stops the program unless `i` is below `len`. That it isn't below 0 is up to
    /// the element's own test (IR.md §4.2).
    fn test_index(&mut self, i: Operand, len: Operand) {
        let (inside, outside) = (self.b.new_block(), self.b.new_block());
        self.b.branch(Cmp::LessThan, i, len, inside, outside);
        self.b.seal(inside);
        self.stop_in(outside);
        self.b.block = Some(inside);
    }

    fn is_remote(&self, expr: &Expr) -> bool {
        matches!(expr.kind, ExprKind::Name(_))
            && self
                .analysis
                .named_binding(expr.id)
                .is_some_and(|b| self.analysis.binding(b).kind == BindingKind::Remote)
    }

    /// The leaves of a variable of this body, or of one that it is given (I3).
    pub(super) fn variable(&mut self, id: BindingId) -> Vec<PlaceLeaf> {
        let leaves = self.binding_leaves(id);
        leaves
            .iter()
            .zip(&self.slots[&id])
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

    /// The leaves of a place that is not a field or an index.
    fn place_operand(&mut self, expr: &Expr) -> Vec<PlaceLeaf> {
        match &expr.kind {
            ExprKind::Name(_) => {
                let Resolved::Binding(id) = self.analysis.names[&expr.id] else {
                    unreachable!("a function is not a place");
                };
                let binding = self.analysis.binding(id);
                if binding.kind == BindingKind::Expose {
                    return vec![PlaceLeaf {
                        path: Path::default(),
                        ty: Scalar::of(&binding.ty).expect("a scalar"),
                        at: Location::Shared(Shared {
                            processor: None,
                            name: Name::new(&*binding.name),
                        }),
                    }];
                }
                if binding.kind == BindingKind::Const {
                    return self.constant_place(id);
                }
                self.variable(id)
            }
            // A constant of a type (GRAMMAR.md D36).
            ExprKind::Variant { .. } if let Some(id) = self.analysis.named_binding(expr.id) => {
                self.constant_place(id)
            }
            ExprKind::Unary {
                op: UnaryOp::Deref,
                operand,
            } => self.place(operand),
            // A temporary value: its leaves can be read, and arrays indexed.
            // It is read after other code has run, such as the body of a
            // `for` loop over `{ v }`, so an array that is still a binding's
            // storage is copied. The copy goes if nothing uses `v` again
            // (STORAGE.md M1).
            _ => {
                let leaves = self.leaves.of(self.type_of(expr.id));
                let items = self.expr(expr);
                leaves
                    .iter()
                    .zip(items)
                    .map(|(leaf, item)| PlaceLeaf {
                        path: leaf.path.clone(),
                        ty: leaf.ty,
                        at: match item {
                            Arg::Array(a) if self.temps.contains(&a) => {
                                Location::Array(a, Vec::new())
                            }
                            Arg::Array(a) => Location::Array(self.snapshot(a), Vec::new()),
                            Arg::Scalar(x) => Location::Value(x),
                        },
                    })
                    .collect()
            }
        }
    }

    /// The dimensions of an array that `indices` leave.
    pub(super) fn rest(&self, a: ArrayId, indices: &[Operand]) -> &[u64] {
        &self.arrays[a].dims[indices.len()..]
    }

    pub(super) fn resolve(&mut self, place: Vec<PlaceLeaf>) -> Vec<Access> {
        place
            .into_iter()
            .map(|p| Access {
                ty: p.ty,
                at: match p.at {
                    Location::Shared(shared) => AccessTo::Shared(shared),
                    Location::Var(var) => AccessTo::Var(var),
                    Location::Value(x) => AccessTo::Value(x),
                    Location::Array(a, indices) if self.rest(a, &indices).is_empty() => {
                        AccessTo::Elem(self.elem(a, indices))
                    }
                    Location::Array(a, indices) => AccessTo::Array(a, indices),
                },
            })
            .collect()
    }

    pub(super) fn read_place(&mut self, expr: &Expr) -> Vec<Arg> {
        if let Some(value) = self.constant_at(expr)
            && !value.has_parts()
        {
            return vec![Arg::Scalar(constant_operand(self.analysis, &value))];
        }
        let place = self.place(expr);
        let accesses = self.resolve(place);
        let mut items: Vec<Arg> = accesses.iter().map(|a| self.read(a)).collect();
        // A constant stays what it is: each use of its value is a copy (S21).
        if self.is_constant(expr) {
            for item in &mut items {
                if let Arg::Array(a) = item
                    && !self.temps.contains(a)
                {
                    *a = self.snapshot(*a);
                }
            }
        }
        items
    }

    /// The elements of a part of an array, each with what it has in every leaf (S42).
    pub(super) fn slice(&mut self, target: &Expr, first: u64, count: u64) -> Vec<Vec<Arg>> {
        let places = self.place(target);
        let elements = (first..first + count).map(|n| {
            let mut own = places.clone();
            for p in &mut own {
                let Location::Array(_, indices) = &mut p.at else {
                    unreachable!("only arrays have parts");
                };
                indices.push(Operand::number(n));
            }
            let accesses = self.resolve(own);
            accesses.iter().map(|a| self.read(a)).collect()
        });
        elements.collect()
    }

    pub(super) fn read(&mut self, access: &Access) -> Arg {
        Arg::Scalar(match &access.at {
            AccessTo::Shared(shared) => self.read_shared(access.ty, *shared),
            AccessTo::Var(var) => self.b.read(*var),
            AccessTo::Value(x) => *x,
            AccessTo::Elem(elem) => {
                let dest = self.b.value(access.ty);
                self.b.emit(Instr::Load { dest, elem: *elem });
                dest.into()
            }
            AccessTo::Array(a, indices) if indices.is_empty() => return Arg::Array(*a),
            AccessTo::Array(a, indices) => {
                // A sub-array as a value: copy it out.
                let copy = self.arrays.add(Array {
                    element: access.ty,
                    dims: self.rest(*a, indices).to_vec(),
                    hint: Name::default(),
                    layout: None,
                });
                self.temps.insert(copy);
                self.copy_array(copy, Vec::new(), *a, indices.clone());
                return Arg::Array(copy);
            }
        })
    }

    /// Reads a variable another processor may write, afresh each time
    /// (MINDUSTRY.md W6, W7). A `bool` is whatever was written there, or
    /// `null`: `!= 0` makes it a `bool`, as for `sensor` (W3).
    fn read_shared(&mut self, ty: Scalar, shared: Shared) -> Operand {
        let normalize = ty == Scalar::Bool;
        let v = self.b.value(if normalize { Scalar::Number } else { ty });
        let name = Operand::Const(Const::Str(shared.name));
        match shared.processor {
            None => self.mindustry(vec![v], EXPOSED_READ, vec![name], Effect::Reads),
            Some(p) => self.mindustry(vec![v], "Building.read_var", vec![p, name], Effect::Reads),
        }
        if normalize {
            let zero = Operand::number(0);
            return self.b.op(OpKind::NotEqual, Scalar::Bool, &[v.into(), zero]);
        }
        v.into()
    }

    fn write_shared(&mut self, shared: Shared, value: Operand) {
        let name = Operand::Const(Const::Str(shared.name));
        match shared.processor {
            None => self.mindustry(vec![], EXPOSED_WRITE, vec![name, value], Effect::Writes),
            Some(p) => {
                let args = vec![p, name, value];
                self.mindustry(vec![], "Building.write_var", args, Effect::Writes);
            }
        }
    }

    pub(super) fn write(&mut self, access: &Access, item: Arg) {
        match (&access.at, item) {
            (AccessTo::Shared(shared), Arg::Scalar(x)) => self.write_shared(*shared, x),
            (AccessTo::Var(var), Arg::Scalar(x)) => self.b.write(*var, x),
            // Nothing reads the values of another variant (SEMANTICS.md S33).
            (AccessTo::Elem(_), Arg::Scalar(Operand::Undef(_))) => {}
            (AccessTo::Elem(elem), Arg::Scalar(value)) => {
                self.b.emit(Instr::Store { elem: *elem, value });
            }
            (AccessTo::Array(a, indices), Arg::Array(item)) => {
                if item != *a || !indices.is_empty() {
                    self.copy_array(*a, indices.clone(), item, Vec::new());
                }
            }
            _ => unreachable!("a value written where its type fits"),
        }
    }
}
