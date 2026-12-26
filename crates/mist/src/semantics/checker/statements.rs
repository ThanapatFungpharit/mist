//! Statements and blocks (SEMANTICS.md §3.3).

use super::{Checker, a};
use crate::semantics::analysis::{Binding, BindingKind};
use crate::semantics::types::Type;
use crate::source::Span;
use crate::syntax::ast::{AssignOp, Block, Expr, ExprKind, Label, Let, Parts, Stmt, StmtKind};
use crate::syntax::parser::ends_at_brace;
use crate::syntax::tokens::{Str, TokenKind};

const LOOSE_REFERENCE: &str = "a reference can only be dereferenced or passed to a call";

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
        self.scopes.pop();
        self.record(block.id, result)
    }

    /// Check a statement. Whether it diverges.
    pub(super) fn statement(&mut self, stmt: &'a Stmt) -> bool {
        match &stmt.kind {
            StmtKind::Let(l) => {
                self.let_(stmt, l);
                false
            }
            StmtKind::Parts(p) => {
                self.parts(p);
                false
            }
            StmtKind::Assign { target, op, value } => {
                self.assign(target, *op, value);
                false
            }
            StmtKind::Return(value) => {
                self.return_(stmt, value.as_ref());
                true
            }
            StmtKind::Break(label) | StmtKind::Continue(label) => {
                if self.ctx.loops.is_empty() {
                    let keyword = if matches!(stmt.kind, StmtKind::Break(_)) {
                        "break"
                    } else {
                        "continue"
                    };
                    self.error("S6", format!("'{keyword}' outside of a loop"), stmt.span);
                } else if let Some(Label { name, span }) = label {
                    let named = |(label, _): &&(Option<Str>, _)| label.as_ref() == Some(name);
                    if let Some(&(_, node)) = self.ctx.loops.iter().find(named) {
                        self.result.labels.insert(stmt.id, node);
                    } else {
                        self.error(
                            "D22",
                            format!("no loop around this has the label '{name}'"),
                            *span,
                        );
                    }
                }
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
                }
                t == Type::Never
            }
        }
    }

    /// Reports the reference `expr`, of type `t`, used as a value (S11).
    pub(super) fn loose_reference(&mut self, expr: &Expr, t: &Type) {
        let message = match (&expr.kind, t) {
            (ExprKind::Name(name), Type::Ref { inner, .. }) => {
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
        let declared = l.ty.as_ref().map(|t| self.resolve_type(t, false));
        let value = l.value.as_ref().map(|value| {
            self.hint.clone_from(&declared);
            let t = self.value(value);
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

    /// `let (a, b) = value;` (S28).
    fn parts(&mut self, p: &'a Parts) {
        let declared = p.ty.as_ref().map(|t| self.resolve_type(t, false));
        self.hint.clone_from(&declared);
        let t = self.value(&p.value);
        if let Some(declared) = &declared {
            self.expect("SEMANTICS.md §6", &t, declared, p.value.span);
        }
        let t = declared.unwrap_or(t);
        let mut types = match self.parts_of(&t) {
            Some(types) if types.len() == p.parts.len() => types,
            Some(types) => {
                let message = format!(
                    "{} has {} parts, but {} are named",
                    a(&t),
                    types.len(),
                    p.parts.len()
                );
                self.error("S28", message, p.value.span);
                Vec::new()
            }
            None => {
                if !t.is_lenient() {
                    let message = format!(
                        "expected a tuple of {} parts, found {}",
                        p.parts.len(),
                        a(&t)
                    );
                    self.error("S28", message, p.value.span);
                }
                Vec::new()
            }
        };
        types.resize(p.parts.len(), Type::Error);
        let mut named: Vec<&Str> = Vec::new();
        for (part, ty) in p.parts.iter().zip(types) {
            let Some(name) = &part.name else {
                continue;
            };
            if named.contains(&name) {
                self.error("S28", format!("'{name}' names two parts"), part.span);
            }
            named.push(name);
            self.declare(
                part.id,
                Binding {
                    name: name.clone(),
                    ty,
                    kind: BindingKind::Let,
                    mutable: part.mutable,
                    declared_without_value: false,
                    node: part.id,
                    span: part.span,
                },
            );
        }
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

    fn assign(&mut self, target: &'a Expr, op: AssignOp, value: &'a Expr) {
        let mut target_type = self.place(target, true, op == AssignOp::Assign);
        if matches!(target_type, Type::Ref { .. }) {
            target_type = Type::Error; // assigning to a reference is already reported
        }
        let value_type = self.value_for(value, &target_type);
        self.check_not_iterated(target, "assign to", target.span);
        if op == AssignOp::Assign {
            self.expect("SEMANTICS.md §5", &value_type, &target_type, value.span);
        } else {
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
