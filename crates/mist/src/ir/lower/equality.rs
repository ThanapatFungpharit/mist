//! `==` on values with parts (SEMANTICS.md S5).

use super::Lowerer;
use super::expressions::variant_const;
use crate::intern::Name;
use crate::ir::nodes::*;
use crate::mlog::{Cmp, OpKind};
use crate::semantics::Type;
use crate::semantics::analysis::TAG;
use crate::syntax::ast::{Expr, ExprKind, StmtKind, value_field};
use crate::syntax::walk::{Node, walk};

/// A leaf of a value that is compared, read once it is needed.
#[derive(Clone)]
enum Side {
    Value(Operand),
    Array(ArrayId, Vec<Operand>),
}

impl Lowerer<'_> {
    /// Goes to `then` if the values of `left` and `right`, which have parts, are equal,
    /// else to `otherwise`, at the first part that differs.
    pub(super) fn compare(&mut self, left: &Expr, right: &Expr, then: BlockId, otherwise: BlockId) {
        let mut a = self.expr(left);
        // It isn't moved, so what the right side runs may change its arrays.
        let changes = walk(Node::Expr(right)).any(|node| match node {
            Node::Expr(e) => matches!(e.kind, ExprKind::Call { .. }),
            Node::Stmt(s) => {
                matches!(
                    s.kind,
                    StmtKind::Assign { .. } | StmtKind::AssignParts { .. }
                )
            }
            _ => false,
        });
        if changes {
            for item in &mut a {
                if let Arg::Array(array) = item
                    && !self.temps.contains(array)
                {
                    *array = self.snapshot(*array);
                }
            }
        }
        let b = self.expr(right);
        if !self.b.is_reachable() {
            return;
        }
        let sides = |items: Vec<Arg>| -> Vec<Side> {
            let items = items.into_iter().map(|item| match item {
                Arg::Scalar(x) => Side::Value(x),
                Arg::Array(a) => Side::Array(a, Vec::new()),
            });
            items.collect()
        };
        let ty = self.type_of(left.id);
        self.differ(ty, &sides(a), &sides(b), otherwise);
        self.b.jump(then);
    }

    /// Goes on in the block that is open afterwards if the values are equal.
    fn differ(&mut self, ty: &Type, a: &[Side], b: &[Side], otherwise: BlockId) {
        match ty {
            Type::Struct(name) => {
                let info = &self.analysis.structs[name];
                if info.variants.is_some() {
                    return self.variants_differ(name, a, b, otherwise);
                }
                let mut at = 0;
                for ty in info.fields.values() {
                    let end = at + self.leaves.of(ty).len();
                    self.differ(ty, &a[at..end], &b[at..end], otherwise);
                    at = end;
                }
            }
            Type::Array(element, size) => {
                let counter = self.b.declare(Scalar::Number, Name::default());
                self.b.write(counter, Operand::number(0));
                let header = self.b.new_block();
                let body = self.b.new_block();
                let exit = self.b.new_block();
                self.b.jump(header);
                self.b.block = Some(header);
                let i = self.b.read(counter);
                if let Operand::Value(v) = i {
                    self.b.f[v].range = Some(Range::integers(0.0, *size as f64));
                }
                let size = Operand::number(*size);
                self.b.branch(Cmp::LessThan, i, size, body, exit);
                self.b.seal(body);
                self.b.block = Some(body);
                let element_of = |side: &Side| match side {
                    Side::Array(a, indices) => {
                        Side::Array(*a, indices.iter().copied().chain([i]).collect())
                    }
                    Side::Value(_) => unreachable!("a leaf of an array is one"),
                };
                let a: Vec<Side> = a.iter().map(element_of).collect();
                let b: Vec<Side> = b.iter().map(element_of).collect();
                self.differ(element, &a, &b, otherwise);
                let next = self
                    .b
                    .op(OpKind::Add, Scalar::Number, &[i, Operand::number(1)]);
                self.b.write(counter, next);
                self.b.jump(header);
                self.b.seal(header);
                self.b.seal(exit);
                self.b.block = Some(exit);
            }
            ty => {
                if let ([a], [b]) = (a, b) {
                    let ty = Scalar::of(ty).expect("a scalar");
                    let (a, b) = (self.side(a, ty), self.side(b, ty));
                    self.same_or(a, b, otherwise);
                }
            }
        }
    }

    /// The variants, and then the values of that one only (S33).
    fn variants_differ(&mut self, name: &str, a: &[Side], b: &[Side], otherwise: BlockId) {
        let info = &self.analysis.structs[name];
        let Type::Enum(tag) = &info.fields[TAG] else {
            unreachable!("the variant");
        };
        let ty = Scalar::of(&info.fields[TAG]).expect("a scalar");
        let own = self.side(&a[0], ty);
        let other = self.side(&b[0], ty);
        self.same_or(own, other, otherwise);
        let join = self.b.new_block();
        let mut at = 1;
        for (variant, count) in info.variants.iter().flatten() {
            let start = at;
            let types: Vec<&Type> = (0..*count)
                .map(|n| &info.fields[&value_field(variant, n)])
                .collect();
            for ty in &types {
                at += self.leaves.of(ty).len();
            }
            if start == at {
                continue;
            }
            let body = self.b.new_block();
            let next = self.b.new_block();
            let constant = variant_const(self.analysis, tag, variant).into();
            self.b.branch(Cmp::Equal, own, constant, body, next);
            self.b.seal(body);
            self.b.seal(next);
            self.b.block = Some(body);
            let mut from = start;
            for ty in types {
                let end = from + self.leaves.of(ty).len();
                self.differ(ty, &a[from..end], &b[from..end], otherwise);
                from = end;
            }
            self.b.jump(join);
            self.b.block = Some(next);
        }
        self.b.jump(join);
        self.b.seal(join);
        self.b.block = Some(join);
    }

    fn side(&mut self, side: &Side, ty: Scalar) -> Operand {
        match side {
            Side::Value(x) => *x,
            Side::Array(a, indices) => {
                let elem = self.elem(*a, indices.clone());
                let dest = self.b.value(ty);
                self.b.emit(Instr::Load { dest, elem });
                dest.into()
            }
        }
    }

    fn same_or(&mut self, a: Operand, b: Operand, otherwise: BlockId) {
        let on = self.b.new_block();
        self.b.branch(Cmp::Equal, a, b, on, otherwise);
        self.b.seal(on);
        self.b.block = Some(on);
    }
}
