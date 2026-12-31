//! Statements and blocks (SEMANTICS.md §3.3).

use super::calls::Site;
use super::expressions::is_tuple;
use super::{Checker, a, settled_by};
use crate::semantics::analysis::{Binding, BindingKind, Resolved};
use crate::semantics::catalog::Touches;
use crate::semantics::types::Type;
use crate::source::Span;
use crate::syntax::ast::{
    AssignOp, BinaryOp, Block, Expr, ExprKind, Label, Let, Stmt, StmtKind, Target, assign_function,
};
use crate::syntax::parser::ends_at_brace;
use crate::syntax::tokens::TokenKind;
use crate::syntax::walk::{Node, walk};

const ONLY_LOOP: &str = "only a 'loop' has a value, which 'break' gives: a 'while', a 'repeat' \
                         or a 'for' can end without one";
const LOOSE_REFERENCE: &str = "a reference can only be dereferenced or passed to a call";

/// What goes to a place of `(a, b, _) = …` (S38).
enum Goal {
    Any,
    Type(Type),
    Parts(Vec<Goal>),
}

/// What to write for the value that the reference `name` is to.
pub(super) fn value_of(name: &str, inner: &Type) -> String {
    if inner.is_copy() {
        format!("; to read its value, write '*{name}'")
    } else if inner.is_lenient() {
        String::new()
    } else {
        format!("; to copy its value, write 'copy({name})'")
    }
}

impl<'a> Checker<'a> {
    /// Check a block. `returned` marks a function body, whose tail is the
    /// function's result.
    pub(super) fn block(&mut self, block: &'a Block, returned: bool) -> Type {
        self.block_until(block, returned, None)
    }

    /// [`Self::block`], for the body of a `repeat` with the condition `until`, which sees
    /// what the body declares (GRAMMAR.md §6.6).
    pub(super) fn block_until(
        &mut self,
        block: &'a Block,
        returned: bool,
        until: Option<&'a Expr>,
    ) -> Type {
        // What the block's value should be.
        let hint = self.hint.take();
        self.scopes.push(Default::default());
        let mut diverges = false;
        let mut reported = false;
        for stmt in &block.statements {
            if diverges && !reported {
                self.error("SEMANTICS.md §3.3", "unreachable code", stmt.span);
                reported = true;
            }
            diverges |= self.statement(stmt);
        }
        let mut result = Type::Unit;
        if let Some(tail) = &block.tail {
            if diverges && !reported {
                self.error("SEMANTICS.md §3.3", "unreachable code", tail.span);
            }
            self.hint = hint;
            result = if returned {
                self.returned(tail)
            } else {
                self.value(tail)
            };
        }
        if diverges {
            result = Type::Never;
        }
        if let Some(until) = until {
            // A jump in it is about the loops around.
            let own = self.ctx.loops.pop();
            self.condition(until);
            self.ctx.loops.extend(own);
        }
        self.scopes.pop();
        self.record(block.id, result)
    }

    /// Check a statement. Whether it diverges.
    pub(super) fn statement(&mut self, stmt: &'a Stmt) -> bool {
        match &stmt.kind {
            StmtKind::Let(l) => {
                self.let_(stmt, l);
                l.value.as_ref().is_some_and(|value| self.never_ends(value))
            }
            StmtKind::Destructure(d) => {
                self.destructure(d);
                self.never_ends(&d.value)
            }
            StmtKind::Assign { target, op, value } => {
                self.assign(stmt, target, *op, value);
                self.never_ends(value)
            }
            StmtKind::AssignParts { targets, value } => {
                self.assign_parts(targets, value);
                self.never_ends(value)
            }
            StmtKind::Return(value) => {
                self.return_(stmt, value.as_ref());
                true
            }
            StmtKind::Break { label, value } => {
                let target = self.jump(stmt, "break", label.as_ref());
                self.leave(stmt, target, value.as_ref());
                true
            }
            StmtKind::Continue(label) => {
                self.jump(stmt, "continue", label.as_ref());
                true
            }
            StmtKind::Expr { expr, terminated } => {
                let t = self.expr(expr);
                if !terminated && !t.is_lenient() && t != Type::Unit {
                    let message = if let Some((message, rest)) = self.continued(expr) {
                        self.continued.push(rest);
                        message
                    } else {
                        format!(
                            "this expression has type {t}; add ';' to discard its value, or use \
                             it as the block's final expression"
                        )
                    };
                    self.error("SEMANTICS.md §3.3", message, expr.span);
                }
                if matches!(t, Type::Ref { .. }) {
                    self.loose_reference(expr, &t);
                } else if *terminated && !t.is_lenient() {
                    self.warn_unused(expr);
                }
                t == Type::Never
            }
        }
    }

    /// Warns about the statement `expr;`, which is checked, if nothing uses its value and
    /// it does nothing else (S55).
    fn warn_unused(&mut self, expr: &Expr) {
        let Some(message) = self.unused(expr) else {
            return;
        };
        // What has an error isn't warned about too (S15).
        let is_wrong = walk(Node::Expr(expr)).any(|node| match node {
            Node::Expr(e) => self.result.types.get(&e.id) == Some(&Type::Error),
            _ => false,
        });
        if !is_wrong {
            self.warn("S55", message, expr.span);
        }
    }

    fn unused(&self, expr: &Expr) -> Option<String> {
        const UNUSED: &str = "nothing uses this value";
        Some(match &expr.kind {
            // What the right side does is done only if the left one says so.
            ExprKind::Binary {
                op: BinaryOp::And | BinaryOp::Or,
                right,
                ..
            } => return self.unused(right).map(|_| UNUSED.to_owned()),
            ExprKind::Binary { op, left, .. } if left.is_place() => match op {
                BinaryOp::Eq => "'==' only compares, and nothing uses the result: to assign, \
                                 write '='"
                    .to_owned(),
                BinaryOp::Ne
                | BinaryOp::Lt
                | BinaryOp::Le
                | BinaryOp::Gt
                | BinaryOp::Ge
                | BinaryOp::Range
                | BinaryOp::RangeInclusive => UNUSED.to_owned(),
                op => format!("{UNUSED}: to change a variable, write '{}='", op.text()),
            },
            ExprKind::Call { callee, .. } => match self.only_gives(expr, callee)? {
                "" => UNUSED.to_owned(),
                name => format!("nothing uses what '{name}' gives"),
            },
            ExprKind::Unit
            | ExprKind::Format(_)
            | ExprKind::Named { .. }
            | ExprKind::Block(_)
            | ExprKind::If(_)
            | ExprKind::Bind(_)
            | ExprKind::Draw(_)
            | ExprKind::While { .. }
            | ExprKind::Repeat { .. }
            | ExprKind::Loop { .. }
            | ExprKind::For(_)
            | ExprKind::Match { .. } => return None,
            _ => UNUSED.to_owned(),
        })
    }

    /// The name of what `call` calls, if that is built in and only gives a value: `""` for
    /// a variant. A function of the program may do anything.
    fn only_gives(&self, call: &Expr, callee: &Expr) -> Option<&str> {
        if let Some(op) = self.result.operations.get(&call.id) {
            let gives = op.touches != Touches::Writes && op.returns != Type::Unit;
            return gives.then(|| op.method());
        }
        match self.result.names.get(&callee.id) {
            Some(Resolved::Function(name)) => {
                let sig = self.result.signature(name)?;
                let gives = sig.node.is_none() && sig.returns != Type::Unit;
                gives.then_some(&**name)
            }
            None if !self.result.given.contains_key(&callee.id) => {
                matches!(callee.kind, ExprKind::Variant { .. } | ExprKind::Path(_)).then_some("")
            }
            _ => None,
        }
    }

    /// Whether nothing comes after the value `expr`, which is checked.
    fn never_ends(&self, expr: &Expr) -> bool {
        self.result.types.get(&expr.id) == Some(&Type::Never)
    }

    /// Reports the reference `expr`, of type `t`, used as a value (S11).
    pub(super) fn loose_reference(&mut self, expr: &Expr, t: &Type) {
        let message = match (&expr.kind, t) {
            (ExprKind::Name(name), Type::Ref { inner, .. }) => {
                let index = self.lookup(name).and_then(|id| self.counted.get(&id));
                let is_tuple = matches!(&**inner, Type::Struct(s) if is_tuple(s));
                if let Some(index) = index.filter(|_| is_tuple) {
                    // `for a, b in pairs`, for `for (a, b) in pairs`.
                    let message = format!(
                        "'{name}' is a whole element, and '{index}' its index; to take each \
                         element apart, write 'for ({index}, {name}) in …'{}",
                        value_of(name, inner)
                    );
                    self.error("D13", message, expr.span);
                    return;
                }
                format!("{LOOSE_REFERENCE}{}", value_of(name, inner))
            }
            _ => LOOSE_REFERENCE.to_owned(),
        };
        self.error("S11", message, expr.span);
    }

    /// What is wrong if the statement `expr`, which a `}` ends, was to go on with the
    /// operator after it on the line, as in `if c { 5 } else { 6 } - 1` (D5). Also gives
    /// the statement that the rest reads as.
    fn continued(&self, expr: &Expr) -> Option<(String, Span)> {
        let tokens = self.program.tokens.iter();
        let tokens = tokens.filter(|t| t.span.file == expr.span.file);
        let mut inside = tokens.skip_while(|t| t.span.start < expr.span.start);
        let first = inside.next()?;
        let mut last = first;
        let next = inside.find(|t| {
            let is_after = t.span.start >= expr.span.end;
            if !is_after {
                last = t;
            }
            is_after
        })?;
        let is_operator = matches!(
            next.kind,
            TokenKind::Minus | TokenKind::Star | TokenKind::StarStar | TokenKind::Amp
        );
        if !is_operator || next.span.line != last.span.line {
            return None;
        }
        let mut depth = 0usize;
        let end = inside.find(|t| {
            use TokenKind::*;
            match t.kind {
                LParen | LBracket | LBrace => depth += 1,
                RParen | RBracket | RBrace if depth == 0 => return true,
                RParen | RBracket | RBrace => depth -= 1,
                Semicolon | Eof => return depth == 0,
                _ => {}
            }
            false
        });
        let rest = next.span.to(end.map_or(next.span, |t| t.span));
        Some((ends_at_brace(&first.to_string(), next), rest))
    }

    fn let_(&mut self, stmt: &'a Stmt, l: &'a Let) {
        let function = self.kept_function(l.ty.as_ref(), l.value.as_ref(), (l.mutable, stmt.span));
        if let Some(ty) = function {
            self.declare(
                stmt.id,
                Binding {
                    name: l.name.clone(),
                    ty,
                    kind: BindingKind::Let,
                    mutable: l.mutable,
                    declared_without_value: false,
                    node: stmt.id,
                    span: stmt.span,
                },
            );
            return;
        }
        let declared = l.ty.as_ref().map(|t| self.resolve_type(t, false));
        let value = l.value.as_ref().map(|value| {
            self.hint.clone_from(&declared);
            let mut t = self.expr(value);
            if declared.is_none() && matches!(t, Type::Closure(_)) {
                self.never_mutable(l.mutable, stmt.span);
            } else {
                t = self.as_value(value, t);
            }
            if let Some(declared) = &declared {
                self.expect("SEMANTICS.md §6", &t, declared, value.span);
            }
            t
        });
        let mut ty = declared
            .or(value)
            .expect("the parser wants a type or a value");
        if ty == Type::Null {
            self.error(
                "S19",
                "cannot infer a type from 'null'; write 'let x: Unit = null;'",
                l.value.as_ref().map_or(stmt.span, |v| v.span),
            );
        }
        if matches!(ty, Type::Never | Type::Null) {
            ty = Type::Error;
        }
        if l.value.is_none() && l.mutable && ty.is_nullable() {
            self.result.null_init.insert(stmt.id);
        }
        self.declare(
            stmt.id,
            Binding {
                name: l.name.clone(),
                ty,
                kind: BindingKind::Let,
                mutable: l.mutable,
                declared_without_value: l.value.is_none(),
                node: stmt.id,
                span: stmt.span,
            },
        );
    }

    fn return_(&mut self, stmt: &'a Stmt, value: Option<&'a Expr>) {
        if self.ctx.has_open_result {
            let message =
                "a closure with a 'return' says what it gives, as in '|x| -> number { … }'";
            self.error("S32", message, stmt.span);
        }
        let Some(function) = &self.ctx.function else {
            self.error("S6", "'return' outside of a function", stmt.span);
            if let Some(value) = value {
                self.value(value);
            }
            return;
        };
        let returns = function.returns.clone();
        if let Some(value) = value {
            self.hint = Some(returns.clone());
            let t = self.returned(value);
            self.expect("SEMANTICS.md §4", &t, &returns, value.span);
        } else if returns != Type::Unit && !returns.is_lenient() {
            let message = format!(
                "'return;' needs a value: '{}' returns {}",
                function.name,
                a(&returns)
            );
            self.error("SEMANTICS.md §4", message, stmt.span);
        }
    }

    /// The loop that a `break` or a `continue` is for, by its place in those around.
    fn jump(&mut self, stmt: &Stmt, keyword: &str, label: Option<&Label>) -> Option<usize> {
        let Some(last) = self.ctx.loops.len().checked_sub(1) else {
            self.error("S6", format!("'{keyword}' outside of a loop"), stmt.span);
            return None;
        };
        let Some(Label { name, span }) = label else {
            return Some(last);
        };
        let mut loops = self.ctx.loops.iter();
        let found = loops.position(|l| l.label.as_ref() == Some(name));
        // In a loop that has a value, it could be that value.
        let is_value = matches!(&stmt.kind, StmtKind::Break { value: None, .. })
            && self.ctx.loops[last].gives.is_some();
        if found.is_some() && is_value && self.lookup(name).is_some() {
            let message = format!(
                "'{name}' is a label and a variable: 'break ({name});' gives the loop the \
                 variable's value, and another name for the label makes this leave it"
            );
            self.error("D22", message, *span);
        }
        match found {
            Some(n) => {
                let node = self.ctx.loops[n].node;
                self.result.labels.insert(stmt.id, node);
            }
            None if matches!(&stmt.kind, StmtKind::Break { .. }) && self.lookup(name).is_some() => {
                self.error("S39", ONLY_LOOP, *span);
            }
            None => self.error(
                "D22",
                format!("no loop around this has the label '{name}'"),
                *span,
            ),
        }
        found
    }

    /// `break value` out of the loop `target` (S39).
    fn leave(&mut self, stmt: &Stmt, target: Option<usize>, value: Option<&'a Expr>) {
        let gives = target.and_then(|n| self.ctx.loops[n].gives.as_ref());
        let is_loop = gives.is_some();
        let Some(value) = value else {
            if let Some(n) = target.filter(|_| is_loop) {
                self.give(n, Type::Unit, stmt.span);
            }
            return;
        };
        let hint = gives.and_then(|(hint, given)| hint.clone().or_else(|| settled_by(given)));
        if let (ExprKind::Name(name), Some(n)) = (&value.kind, target.filter(|_| is_loop))
            && matches!(&stmt.kind, StmtKind::Break { label: None, .. })
            && self.is_unknown(name)
        {
            let message = format!("unknown name '{name}', and no loop around this has that label");
            self.error_about(name, "D22", message, value.span);
            return self.give(n, Type::Error, value.span);
        }
        self.hint = hint;
        let t = self.value(value);
        match target {
            Some(n) if is_loop => self.give(n, t, value.span),
            Some(_) => {
                self.error("S39", ONLY_LOOP, value.span);
            }
            None => {}
        }
    }

    fn give(&mut self, target: usize, t: Type, span: Span) {
        if let Some((_, given)) = &mut self.ctx.loops[target].gives {
            given.push((t, span));
        }
    }

    /// `(a, b.x, _) = value;` (S38).
    fn assign_parts(&mut self, targets: &'a [Target], value: &'a Expr) {
        let types: Vec<Goal> = targets.iter().map(|t| self.goal(t)).collect();
        self.hint = self.goal_type(&types);
        let t = self.value(value);
        for place in targets.iter().flat_map(Target::places) {
            self.check_not_iterated(place, "assign to", place.span);
        }
        self.fit(&types, &t, value.span);
    }

    fn goal(&mut self, target: &'a Target) -> Goal {
        match target {
            Target::Nowhere => Goal::Any,
            Target::Place(place) => match self.place(place, true, true) {
                // Assigning to a reference is already reported.
                Type::Ref { .. } | Type::Error => Goal::Any,
                t => Goal::Type(t),
            },
            Target::Parts(_, parts) => Goal::Parts(parts.iter().map(|t| self.goal(t)).collect()),
        }
    }

    /// The type that a value for `goals` has, if they say all of it.
    fn goal_type(&mut self, goals: &[Goal]) -> Option<Type> {
        let mut types = Vec::new();
        for goal in goals {
            types.push(match goal {
                Goal::Any => return None,
                Goal::Type(t) => t.clone(),
                Goal::Parts(parts) => self.goal_type(parts)?,
            });
        }
        Some(self.tuple_type(types))
    }

    /// Reports the first part of the type `found` that doesn't go where it should.
    fn fit(&mut self, goals: &[Goal], found: &Type, span: Span) {
        if found.is_lenient() {
            return;
        }
        let parts = self.parts_of(found);
        let Some(parts) = parts.filter(|p| p.len() == goals.len()) else {
            let message = format!(
                "expected a tuple of {} parts, found {}",
                goals.len(),
                a(found)
            );
            return self.error("S38", message, span);
        };
        for (goal, part) in goals.iter().zip(&parts) {
            match goal {
                Goal::Any => {}
                Goal::Type(t) => self.expect("S38", part, t, span),
                Goal::Parts(goals) => self.fit(goals, part, span),
            }
        }
    }

    fn assign(&mut self, stmt: &Stmt, target: &'a Expr, op: AssignOp, value: &'a Expr) {
        if let ExprKind::Name(name) = &target.kind
            && let Some(id) = self.lookup(name)
            && let binding = self.result.binding(id)
            && matches!(binding.ty, Type::Closure(_))
        {
            // One declared with `let mut` is reported there.
            if !binding.mutable {
                let message = format!("'{name}' always holds the same function");
                self.error("S47", message, target.span);
            }
            if !self.is_function(value) {
                self.value(value);
            }
            return;
        }
        let mut target_type = self.place(target, true, op == AssignOp::Assign);
        if matches!(target_type, Type::Ref { .. }) {
            target_type = Type::Error; // assigning to a reference is already reported
        }
        let site = Site {
            id: stmt.id,
            callee: stmt.id,
            span: stmt.span,
        };
        let called = assign_function(op)
            .and_then(|name| self.operator(site, name, (target, &target_type), Some(value)));
        if let Some(t) = called {
            self.check_not_iterated(target, "assign to", target.span);
            self.expect("S45", &t, &target_type, stmt.span);
            return;
        }
        let value_type = self.value_for(value, &target_type);
        self.check_not_iterated(target, "assign to", target.span);
        if op == AssignOp::Assign {
            self.expect("SEMANTICS.md §5", &value_type, &target_type, value.span);
        } else {
            let sides = [(&target_type, target.span), (&value_type, value.span)];
            if assign_function(op)
                .is_some_and(|f| self.lacks_operands((op.text(), "numbers"), f, sides))
            {
                return;
            }
            self.expect(
                "SEMANTICS.md §3.1",
                &target_type,
                &Type::Number,
                target.span,
            );
            self.expect("SEMANTICS.md §3.1", &value_type, &Type::Number, value.span);
        }
    }
}
