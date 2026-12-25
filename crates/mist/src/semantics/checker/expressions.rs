//! Expressions (SEMANTICS.md §3).

use std::sync::Arc;

use indexmap::IndexSet;

use super::statements::LOOSE_REFERENCE;
use super::{Checker, a, quote_all};
use crate::numbers::short_text;
use crate::semantics::analysis::{Binding, BindingId, BindingKind, Resolved};
use crate::semantics::catalog::{CONSTANTS, property, renamed};
use crate::semantics::constants::Constant;
use crate::semantics::types::Type;
use crate::source::Span;
use crate::syntax::ast::{BinaryOp, Block, Expr, ExprKind, FieldInit, If, UnaryOp};
use crate::syntax::tokens::Str;

impl<'a> Checker<'a> {
    /// Check an expression used as a value: references aren't values (S11).
    pub(super) fn value(&mut self, expr: &'a Expr) -> Type {
        let t = self.expr(expr);
        self.as_value(expr, t)
    }

    /// `expr`, already checked to be of type `t`, used as a value.
    pub(super) fn as_value(&mut self, expr: &Expr, t: Type) -> Type {
        if matches!(t, Type::Ref { .. }) {
            self.error(LOOSE_REFERENCE, expr.span);
            return Type::Error;
        }
        t
    }

    /// Check a function's result: a value, except that a reference is not
    /// reported again when the return type was already rejected for being
    /// one.
    pub(super) fn returned(&mut self, expr: &'a Expr) -> Type {
        if !self.ctx.ref_return {
            return self.value(expr);
        }
        match self.expr(expr) {
            Type::Ref { .. } => Type::Error,
            t => t,
        }
    }

    /// The binding a name used as a value refers to.
    pub(super) fn resolve_value(&mut self, expr: &Expr, name: &Str) -> Option<BindingId> {
        if let Some(id) = self.lookup(name) {
            self.result.names.insert(expr.id, Resolved::Binding(id));
            return Some(id);
        }
        let message = if self.result.signature(name).is_some() {
            format!("'{name}' is a function; functions can only be called")
        } else if self.ctx.unbound.contains(name) {
            format!("'{name}' is out of scope: a unit is bound only inside its 'ubind' block")
        } else {
            format!("unknown name '{name}'")
        };
        self.error(message, expr.span);
        None
    }

    pub(super) fn expr(&mut self, expr: &'a Expr) -> Type {
        let t = self.expr_type(expr);
        self.record(expr.id, t)
    }

    fn expr_type(&mut self, expr: &'a Expr) -> Type {
        match &expr.kind {
            ExprKind::Number(_) => Type::Number,
            ExprKind::Str(_) => Type::Str,
            ExprKind::Bool(_) => Type::Bool,
            ExprKind::Null => Type::Null,
            ExprKind::Unit => Type::Unit,
            ExprKind::Constant(name) => self.constant(name, expr.span),
            ExprKind::Name(name) => match self.resolve_value(expr, name) {
                Some(id) => self.result.binding(id).ty.clone(),
                None => Type::Error,
            },
            ExprKind::Variant {
                enumeration,
                variant,
            } => {
                if self.variant(enumeration, variant, expr.span) {
                    Type::Enum(enumeration.clone())
                } else {
                    Type::Error
                }
            }
            ExprKind::Struct { name, fields } => self.struct_literal(expr, name, fields),
            ExprKind::Array(elements) => {
                let types: Vec<(Type, Span)> =
                    elements.iter().map(|e| (self.value(e), e.span)).collect();
                let element = self.join(&types, "array elements");
                Type::Array(Arc::new(element_type(element)), elements.len() as u64)
            }
            ExprKind::ArrayRepeat { value, count } => {
                let t = self.value(value);
                if !t.is_lenient() && !t.is_copy() {
                    self.error(
                        format!(
                            "'[e; N]' copies its value, but {} is a move type; list the elements \
                             instead",
                            a(&t)
                        ),
                        value.span,
                    );
                }
                self.value(count);
                match self.length(self.known(count), count.span) {
                    Some(size) => Type::Array(Arc::new(element_type(t)), size),
                    None => Type::Error,
                }
            }
            ExprKind::Unary { op, operand } => self.unary(expr, *op, operand),
            ExprKind::Binary { .. } => self.binary(expr),
            ExprKind::Call { callee, args } if !matches!(callee.kind, ExprKind::Field { .. }) => {
                self.call(expr, callee, args)
            }
            ExprKind::Call { .. } | ExprKind::Field { .. } | ExprKind::Index { .. } => {
                self.postfix(expr)
            }
            ExprKind::Block(b) => self.block(b, false),
            ExprKind::If(i) => self.if_(i),
            ExprKind::Bind(b) => self.bind_unit(expr, b),
            ExprKind::While { condition, body } => {
                self.condition(condition);
                self.loop_body(body);
                Type::Unit
            }
            ExprKind::Repeat { body, condition } => {
                self.loop_body(body);
                self.condition(condition);
                Type::Unit
            }
            ExprKind::For {
                var,
                iterable,
                body,
            } => self.for_(expr, var, iterable, body),
            ExprKind::Match { scrutinee, arms } => self.match_(expr, scrutinee, arms),
        }
    }

    fn constant(&mut self, name: &Str, span: Span) -> Type {
        if let Some(t) = CONSTANTS.get(&**name) {
            return t.clone();
        }
        let message = if property(name).is_some() {
            format!("'@{name}' is a property: it can only be sensed, as in 'b.sensor(@{name})'")
        } else {
            format!("unknown constant '@{name}'")
        };
        self.error(message, span);
        Type::Error
    }

    /// Report a variant that doesn't exist. Whether it does.
    pub(super) fn variant(&mut self, enumeration: &Str, variant: &Str, span: Span) -> bool {
        let message = match self.result.enums.get(enumeration) {
            None => format!("unknown enum '{enumeration}'{}", renamed(enumeration, None)),
            Some(info) if !info.variants.contains(variant) => {
                format!("enum '{enumeration}' has no variant '{variant}'")
            }
            Some(_) => return true,
        };
        self.error(message, span);
        false
    }

    fn condition(&mut self, expr: &'a Expr) {
        let t = self.value(expr);
        self.expect_with(&t, &Type::Bool, expr.span, || {
            format!("a condition must be a bool, found {}", a(&t))
        });
    }

    fn loop_body(&mut self, body: &'a Block) {
        self.ctx.loop_depth += 1;
        let t = self.block(body, false);
        self.ctx.loop_depth -= 1;
        self.expect_with(&t, &Type::Unit, result_span(body), || {
            format!("a loop body must have type (), found {}", a(&t))
        });
    }

    fn struct_literal(&mut self, expr: &Expr, name: &Str, fields: &'a [FieldInit]) -> Type {
        let Some(info) = self.result.structs.get(name) else {
            let message = if self.result.enums.contains_key(name) {
                format!("'{name}' is an enum, not a struct")
            } else {
                format!("unknown struct '{name}'")
            };
            self.error(message, expr.span);
            for f in fields {
                self.value(&f.value);
            }
            return Type::Error;
        };
        let declared = info.fields.clone();
        let mut given: IndexSet<&str> = IndexSet::new();
        for f in fields {
            let t = self.value(&f.value);
            if !given.insert(&f.name) {
                self.error(format!("field '{}' is given twice", f.name), f.span);
            } else if let Some(expected) = declared.get(&f.name) {
                self.expect(&t, expected, f.value.span);
            } else {
                self.error(format!("struct '{name}' has no field '{}'", f.name), f.span);
            }
        }
        let missing: Vec<&Str> = declared.keys().filter(|n| !given.contains(&***n)).collect();
        if !missing.is_empty() {
            self.error(
                format!("missing field(s) {} in '{name}'", quote_all(&missing)),
                expr.span,
            );
        }
        Type::Struct(name.clone())
    }

    pub(super) fn field_type(&mut self, base: &Type, name: &Str, span: Span) -> Type {
        if base.is_lenient() {
            return Type::Error;
        }
        let message = match base {
            Type::Struct(s) => match self.result.structs[s].fields.get(name) {
                Some(t) => return t.clone(),
                None => format!("struct '{s}' has no field '{name}'"),
            },
            Type::Array(..) if &**name == "len" => return Type::Number,
            Type::Array(..) => format!("{} has no field '{name}', only 'len'", a(base)),
            _ => format!("{} has no fields", a(base)),
        };
        self.error(message, span);
        Type::Error
    }

    pub(super) fn index_type(&mut self, base: &Type, index: &'a Expr, span: Span) -> Type {
        let t = self.value(index);
        self.expect_with(&t, &Type::Number, index.span, || {
            format!("an index must be a number, found {}", a(&t))
        });
        if base.is_lenient() {
            return Type::Error;
        }
        let Type::Array(element, size) = base else {
            self.error(format!("cannot index {}", a(base)), span);
            return Type::Error;
        };
        if let Ok(Constant::Number(n)) = self.known(index)
            && !(n.is_integer() && (0..i128::from(*size)).contains(&n.trunc()))
        {
            self.error(
                format!(
                    "index {} is out of range for {base} (valid: 0 to {})",
                    short_text(n.to_f64()),
                    size - 1
                ),
                index.span,
            );
        }
        (**element).clone()
    }

    fn unary(&mut self, expr: &Expr, op: UnaryOp, operand: &'a Expr) -> Type {
        let expected = match op {
            UnaryOp::Borrow | UnaryOp::BorrowMut => {
                self.error(
                    "'&' and '&mut' can only be used on a call argument",
                    expr.span,
                );
                self.expr(operand);
                return Type::Error;
            }
            UnaryOp::Deref => {
                let t = self.expr(operand);
                if let Type::Ref { inner, .. } = &t {
                    return (**inner).clone();
                }
                if !t.is_lenient() {
                    self.error(format!("cannot dereference {}", a(&t)), expr.span);
                }
                return Type::Error;
            }
            UnaryOp::Not => Type::Bool,
            UnaryOp::Neg | UnaryOp::BitNot => Type::Number,
        };
        let t = self.value(operand);
        self.expect_with(&t, &expected, operand.span, || {
            format!("'{}' needs {}, found {}", op.text(), a(&expected), a(&t))
        });
        expected
    }

    /// Check a binary operator and the left-associative chain under it, such
    /// as `a + b + c + …`, without recursing down the chain: a chain is one
    /// nesting level however long it is (GRAMMAR.md D16). Each node is
    /// checked as recursion would check it, in the same order.
    fn binary(&mut self, expr: &'a Expr) -> Type {
        let mut spine = Vec::new();
        let mut first = expr;
        while let ExprKind::Binary { op, left, right } = &first.kind {
            // `..` reports before its operands are checked.
            if *op == BinaryOp::Range {
                self.error("'..' is only allowed in a 'for' header", first.span);
            }
            spine.push((first, *op, &**left, &**right));
            first = left;
        }
        let mut t = self.expr(first);
        for (node, op, left, right) in spine.into_iter().rev() {
            let left_type = self.as_value(left, t);
            t = self.binary_node(node, op, (left, left_type), right);
            self.record(node.id, t.clone());
        }
        t
    }

    /// Check a binary operator whose left operand is already checked.
    fn binary_node(
        &mut self,
        expr: &Expr,
        op: BinaryOp,
        (left_expr, left): (&Expr, Type),
        right_expr: &'a Expr,
    ) -> Type {
        use BinaryOp::*;
        let right = self.value(right_expr);
        let (operands, needs, result) = match op {
            Range => return Type::Error,
            Add | Sub | Mul | Div | Mod | Pow | BitOr | BitXor | BitAnd | Shl | Shr => {
                (Type::Number, "numbers", Type::Number)
            }
            Lt | Le | Gt | Ge => (Type::Number, "numbers", Type::Bool),
            And | Or => (Type::Bool, "bools", Type::Bool),
            Eq | Ne => {
                self.equality(expr, op, &left, &right);
                return Type::Bool;
            }
        };
        for (t, side) in [(&left, left_expr), (&right, right_expr)] {
            self.expect_with(t, &operands, side.span, || {
                format!("'{}' needs {needs}, found {}", op.text(), a(t))
            });
        }
        result
    }

    fn equality(&mut self, expr: &Expr, op: BinaryOp, left: &Type, right: &Type) {
        if left.is_lenient()
            || right.is_lenient()
            || (*left == Type::Null && right.is_nullable())
            || (*right == Type::Null && left.is_nullable())
        {
            return;
        }
        if left != right {
            self.error(
                format!("cannot compare {} with {}", a(left), a(right)),
                expr.span,
            );
        } else if !left.is_equatable() {
            self.error(
                format!(
                    "values of type {left} cannot be compared with '{}'",
                    op.text()
                ),
                expr.span,
            );
        }
    }

    fn if_(&mut self, i: &'a If) -> Type {
        self.condition(&i.condition);
        let then = self.block(&i.then, false);
        let Some(otherwise) = &i.otherwise else {
            self.expect_with(&then, &Type::Unit, result_span(&i.then), || {
                format!(
                    "an 'if' without 'else' must have type (), found {}",
                    a(&then)
                )
            });
            return Type::Unit;
        };
        let other = self.expr(otherwise);
        self.join(
            &[(then, i.then.span), (other, otherwise.span)],
            "'if' and 'else' branches",
        )
    }

    fn for_(&mut self, expr: &Expr, var: &Str, iterable: &'a Expr, body: &'a Block) -> Type {
        let mut iterated = None;
        let ty = if let ExprKind::Binary {
            op: BinaryOp::Range,
            left,
            right,
        } = &iterable.kind
        {
            for side in [left, right] {
                let t = self.value(side);
                self.expect_with(&t, &Type::Number, side.span, || {
                    format!("a range needs numbers, found {}", a(&t))
                });
            }
            self.record(iterable.id, Type::Unit);
            Type::Number
        } else {
            let t = self.expr(iterable);
            iterated = self.borrowed_place(iterable);
            self.iterated_element(iterable, t.referent())
        };
        self.scopes.push(Default::default());
        self.declare(
            expr.id,
            Binding {
                name: var.clone(),
                ty,
                kind: BindingKind::For,
                mutable: false,
                declared_without_value: false,
                node: expr.id,
                span: expr.span,
            },
        );
        let outer = self.ctx.iterated.len();
        self.ctx.iterated.extend(iterated);
        self.loop_body(body);
        self.ctx.iterated.truncate(outer);
        self.scopes.pop();
        Type::Unit
    }

    /// The type of the elements a `for` loop goes over.
    fn iterated_element(&mut self, iterable: &Expr, t: &Type) -> Type {
        if t.is_lenient() {
            return Type::Error;
        }
        let Type::Array(element, _) = t else {
            self.error(
                format!(
                    "'for' iterates over a range 'a..b' or an array, found {}",
                    a(t)
                ),
                iterable.span,
            );
            return Type::Error;
        };
        if !element.is_copy() {
            self.error(
                format!(
                    "'for' copies each element, but {} is a move type; index the array instead",
                    a(element)
                ),
                iterable.span,
            );
        }
        (**element).clone()
    }

    /// A field access, an index or a method call, and the chain of them
    /// under it, such as `a.b[0].c.d()`, without recursing down the chain
    /// (GRAMMAR.md D16). The innermost operand is checked first, then each
    /// link outwards, as recursion would.
    fn postfix(&mut self, expr: &'a Expr) -> Type {
        let mut spine = Vec::new();
        let mut base = expr;
        while let Some(operand) = postfix_operand(base) {
            spine.push((base, operand));
            base = operand;
        }
        let mut t = self.expr(base);
        for (link, operand) in spine.into_iter().rev() {
            t = match &link.kind {
                ExprKind::Call { callee, args } => {
                    let receiver = self.as_value(operand, t);
                    self.method_call(link, callee, args, &receiver)
                }
                ExprKind::Field { name, .. } => match self.remote_field(operand, name, link.span) {
                    Some(t) => t,
                    None => self.field_type(t.referent(), name, link.span),
                },
                ExprKind::Index { index, .. } => self.index_type(t.referent(), index, link.span),
                _ => unreachable!("a link of a postfix chain"),
            };
            self.record(link.id, t.clone());
        }
        t
    }
}

/// The operand of a field access, an index or a method call: the next link
/// down a postfix chain such as `a.b[0].c()`. `None` for any other
/// expression.
fn postfix_operand(expr: &Expr) -> Option<&Expr> {
    match &expr.kind {
        ExprKind::Field { target, .. } | ExprKind::Index { target, .. } => Some(target),
        ExprKind::Call { callee, .. } => match &callee.kind {
            ExprKind::Field { target, .. } => Some(target),
            _ => None,
        },
        _ => None,
    }
}

/// Where a block's value is written.
fn result_span(block: &Block) -> Span {
    block.tail.as_ref().map_or(block.span, |t| t.span)
}

/// An array has no elements of code that never finishes.
fn element_type(t: Type) -> Type {
    if t == Type::Never { Type::Error } else { t }
}
