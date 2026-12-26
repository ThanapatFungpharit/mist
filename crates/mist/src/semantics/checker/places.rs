//! Places, mutability and what a borrow refers to (SEMANTICS.md §5, §7).

use super::{Checker, a};
use crate::semantics::analysis::{BindingId, BindingKind};
use crate::semantics::constants::index_of;
use crate::semantics::types::Type;
use crate::source::Span;
use crate::syntax::ast::{Expr, ExprKind, UnaryOp};
use crate::syntax::tokens::Str;

const SHARED_WRITE: &str =
    "cannot write through a shared reference '&'; the parameter must be '&mut'";

/// A borrowed place, for overlap checks (SEMANTICS.md §7.2).
#[derive(Clone, Debug)]
pub(super) struct Place {
    pub root: BindingId,
    path: Vec<Step>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    Field(Str),
    Index(i128),
    /// An index computed at run time: it may equal any.
    Any,
}

impl Place {
    /// All of a variable.
    pub fn whole(root: BindingId) -> Place {
        Place {
            root,
            path: Vec::new(),
        }
    }

    pub fn overlaps(&self, other: &Place) -> bool {
        self.root == other.root
            && self
                .path
                .iter()
                .zip(&other.path)
                .all(|(a, b)| *a == Step::Any || *b == Step::Any || a == b)
    }
}

impl<'a> Checker<'a> {
    /// Check a place expression. With `write`, require it to be mutable.
    ///
    /// `direct` is true only for the whole target of an assignment, the one
    /// write that a binding declared without a value allows (S9).
    pub(super) fn place(&mut self, expr: &'a Expr, write: bool, direct: bool) -> Type {
        let ty = self.checked_place(expr);
        if write
            && !ty.is_lenient()
            && let Some(reason) = self.fixed(expr, direct)
        {
            self.error("S9", reason, expr.span);
        }
        if write {
            self.capture_written(expr);
        }
        ty
    }

    fn checked_place(&mut self, expr: &'a Expr) -> Type {
        match &expr.kind {
            ExprKind::Name(name) => {
                let Some(id) = self.resolve_value(expr, name) else {
                    return Type::Error;
                };
                let ty = self.result.binding(id).ty.clone();
                self.record(expr.id, ty)
            }
            ExprKind::Unary {
                op: UnaryOp::Deref,
                operand,
            } => {
                let t = self.expr(operand);
                let ty = match &t {
                    Type::Ref { inner, .. } => (**inner).clone(),
                    _ => {
                        if !t.is_lenient() {
                            self.error("S11", format!("cannot dereference {}", a(&t)), expr.span);
                        }
                        Type::Error
                    }
                };
                self.record(expr.id, ty)
            }
            ExprKind::Field { .. } | ExprKind::Index { .. } => self.place_chain(expr),
            _ => {
                self.error(
                    "S9",
                    "expected a place: a variable, '*expr', a field or an index",
                    expr.span,
                );
                self.expr(expr);
                Type::Error
            }
        }
    }

    /// Why a place already checked can't be written, if it can't.
    pub(super) fn fixed(&self, expr: &Expr, direct: bool) -> Option<String> {
        let mut spine = Vec::new();
        let mut base = expr;
        while let ExprKind::Field { target, .. } | ExprKind::Index { target, .. } = &base.kind {
            spine.push((base, &**target));
            base = target;
        }
        let type_of = |e: &Expr| self.result.types.get(&e.id);
        let mut fixed = match &base.kind {
            ExprKind::Name(name) => self.fixed_name(base, name, direct && spine.is_empty()),
            ExprKind::Unary {
                op: UnaryOp::Deref,
                operand,
            } => match type_of(operand) {
                Some(Type::Ref { mutable: false, .. }) => Some(self.shared_write(operand)),
                _ => None,
            },
            _ => Some("cannot assign to a part of a temporary value".to_owned()),
        };
        // Each link looks through a reference to the place it is part of (S7).
        for (link, target) in spine.into_iter().rev() {
            if let Some(Type::Ref { mutable, .. }) = type_of(target) {
                fixed = (!mutable).then(|| self.shared_write(base));
            }
            if matches!(link.kind, ExprKind::Field { .. }) {
                if self.is_remote(target) {
                    // Its variables are written by name (W7).
                    fixed = None;
                } else if type_of(target).is_some_and(|t| t.referent().array_len().is_some()) {
                    fixed = Some("an array's length can't change".to_owned());
                } else if let Some(collection) =
                    type_of(target).and_then(|t| self.is_opaque(t.referent()))
                {
                    fixed = Some(collection.resized().to_owned());
                }
            }
        }
        fixed
    }

    fn fixed_name(&self, expr: &Expr, name: &str, direct: bool) -> Option<String> {
        let binding = self.result.binding(self.result.named_binding(expr.id)?);
        if matches!(binding.ty, Type::Ref { .. }) {
            return Some(format!(
                "cannot assign to reference parameter '{name}'; write through it with '*{name} = \
                 …'"
            ));
        }
        if binding.mutable || (binding.declared_without_value && direct) {
            return None;
        }
        let (what, hint) = match binding.kind {
            BindingKind::Param => ("parameter", ""),
            BindingKind::For => ("loop variable", ""),
            BindingKind::Let => ("variable", " (declare it with 'let mut')"),
            BindingKind::Const => ("constant", ""),
            _ => ("variable", ""),
        };
        Some(format!("cannot assign to immutable {what} '{name}'{hint}"))
    }

    /// Why the place that the `&` in `reference` refers to can't change.
    pub(super) fn shared_write(&self, reference: &Expr) -> String {
        let binding = self.result.named_binding(reference.id);
        match binding.map(|id| self.result.binding(id)) {
            Some(b) if b.kind == BindingKind::For => format!(
                "cannot change '{0}', an element of the array the 'for' loop iterates over; loop \
                 over the indices instead, 'for i in 0..a.len'",
                b.name
            ),
            _ => SHARED_WRITE.to_owned(),
        }
    }

    /// A field or index place, and the chain of them under it, such as
    /// `a.b[i].c`, without recursing down the chain (GRAMMAR.md D16). Each
    /// link looks through a reference to the place it is part of (S7).
    fn place_chain(&mut self, expr: &'a Expr) -> Type {
        let mut spine = Vec::new();
        let mut base = expr;
        while let ExprKind::Field { target, .. } | ExprKind::Index { target, .. } = &base.kind {
            spine.push(base);
            base = target;
        }
        let is_place = matches!(
            base.kind,
            ExprKind::Name(_)
                | ExprKind::Unary {
                    op: UnaryOp::Deref,
                    ..
                }
        );
        let mut ty = if is_place {
            self.checked_place(base)
        } else {
            self.value(base)
        };
        for link in spine.into_iter().rev() {
            ty = match &link.kind {
                // A remote processor's variable is written by name (W7).
                ExprKind::Field { target, name } => self
                    .remote_field(target, name, link.span)
                    .unwrap_or_else(|| self.field_type(ty.referent(), name, link.span)),
                ExprKind::Index { index, .. } => self.index_type(ty.referent(), index, link.span),
                _ => unreachable!("a chain has only fields and indices"),
            };
            self.record(link.id, ty.clone());
        }
        ty
    }

    fn is_remote(&self, expr: &Expr) -> bool {
        let id = self.result.named_binding(expr.id);
        id.is_some_and(|id| self.result.binding(id).kind == BindingKind::Remote)
    }

    /// `w.x` on a remote processor `w` (MINDUSTRY.md W7): the type of its
    /// variable `x`. `None` for any other field access.
    pub(super) fn remote_field(&mut self, target: &Expr, name: &Str, span: Span) -> Option<Type> {
        let binding = self.result.binding(self.result.named_binding(target.id)?);
        if binding.kind != BindingKind::Remote {
            return None;
        }
        let fields = self.result.remotes.get(&binding.name);
        if let Some(t) = fields.and_then(|f| f.get(name)) {
            return Some(t.clone());
        }
        let message = format!(
            "remote processor '{}' declares no variable '{name}'",
            binding.name
        );
        self.error("W7", message, span);
        Some(Type::Error)
    }

    /// How to name `expr` in an error when it is an exposed variable or a
    /// remote processor's variable, which can't be borrowed.
    pub(super) fn shared_place(&self, expr: &Expr) -> Option<String> {
        let binding = |e: &Expr| Some(self.result.binding(self.result.named_binding(e.id)?));
        match &expr.kind {
            ExprKind::Name(name) if binding(expr)?.kind == BindingKind::Expose => {
                Some(format!("exposed variable '{name}'"))
            }
            ExprKind::Field { target, name } => {
                let processor = binding(target)?;
                (processor.kind == BindingKind::Remote)
                    .then(|| format!("remote variable '{}.{name}'", processor.name))
            }
            _ => None,
        }
    }

    /// A `for` loop's array can't change while it is iterated (S17).
    pub(super) fn check_not_iterated(&mut self, target: &Expr, what: &str, span: Span) {
        let Some(place) = self.borrowed_place(target) else {
            return;
        };
        if let Some(iterated) = self.ctx.iterated.iter().find(|i| place.overlaps(i)) {
            let name = &self.result.binding(iterated.root).name;
            let message = format!(
                "cannot {what} '{name}' or its elements while a 'for' loop iterates over it"
            );
            self.error("S17", message, span);
        }
    }

    /// The binding and path a borrow refers to, for overlap checks.
    pub(super) fn borrowed_place(&self, expr: &Expr) -> Option<Place> {
        let mut path = Vec::new();
        let mut node = expr;
        loop {
            match &node.kind {
                ExprKind::Name(_) => {
                    path.reverse();
                    return Some(Place {
                        root: self.result.named_binding(node.id)?,
                        path,
                    });
                }
                ExprKind::Field { target, name } => {
                    path.push(Step::Field(name.clone()));
                    node = target;
                }
                ExprKind::Index { target, index } => {
                    path.push(match self.known(index) {
                        Ok(index) => match index_of(&index, |e, v| self.number_of(e, v)) {
                            Some(n) if n.is_integer() => Step::Index(n.trunc()),
                            _ => Step::Any,
                        },
                        Err(_) => Step::Any,
                    });
                    let t = self.result.types.get(&target.id).map(Type::referent);
                    if t.is_some_and(|t| self.result.vec_parts(t).is_some()) {
                        path.push(Step::Field("items".into()));
                    }
                    node = target;
                }
                ExprKind::Unary {
                    op: UnaryOp::Deref,
                    operand,
                } => node = operand,
                _ => return None,
            }
        }
    }
}
