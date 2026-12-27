//! Inlay hints: the types and parameter names left out (LSP.md L8).

use mist::semantics::{Analysis, Resolved, Type};
use mist::syntax::ast::{Expr, ExprKind, NOTHING, StmtKind, TypeKind, UnaryOp, shown_name};
use mist::syntax::tokens::TokenKind;
use mist::syntax::walk::{Node, walk};

use crate::document::{Checked, Document};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HintKind {
    Type,
    Parameter,
}

/// What the source leaves out, shown at an offset in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hint {
    pub offset: usize,
    pub label: String,
    pub kind: HintKind,
}

impl Document {
    /// The hints between two offsets.
    pub fn hints(&self, start: usize, end: usize) -> Vec<Hint> {
        self.legible().left_out(start, end)
    }

    fn left_out(&self, start: usize, end: usize) -> Vec<Hint> {
        let Some(Checked { program, analysis }) = &self.checked else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for node in walk(Node::Program(program)) {
            let span = node.span();
            if span.end < start || span.start > end {
                continue;
            }
            let declares = match node {
                Node::Expr(e) => match &e.kind {
                    ExprKind::Call { callee, args } => {
                        self.argument_hints(analysis, e, callee, args, &mut found);
                        continue;
                    }
                    ExprKind::For(_) => e.id,
                    _ => continue,
                },
                Node::Pattern(p) => p.id,
                Node::Param(p) if matches!(p.ty.kind, TypeKind::Inferred) => p.id,
                Node::Stmt(s) => match &s.kind {
                    StmtKind::Let(l) if l.ty.is_none() && !names_its_type(l.value.as_ref()) => s.id,
                    _ => continue,
                },
                _ => continue,
            };
            let Some(&id) = analysis.declared.get(&declares) else {
                continue;
            };
            let binding = analysis.binding(id);
            if is_known(&binding.ty)
                && let Some(name) = self.name(span, &binding.name)
            {
                found.push(Hint {
                    offset: name.end,
                    label: self.shortened(&format!(": {}", binding.ty)),
                    kind: HintKind::Type,
                });
            }
        }
        found.retain(|h| (start..=end).contains(&h.offset));
        found.sort_by_key(|h| h.offset);
        found
    }

    fn argument_hints(
        &self,
        analysis: &Analysis,
        call: &Expr,
        callee: &Expr,
        args: &[Expr],
        found: &mut Vec<Hint>,
    ) {
        // And how many of them can be left out.
        let mut optional = 0;
        let names: Vec<&str> = if let Some(op) = analysis.operations.get(&call.id) {
            op.params.iter().map(|(name, _)| *name).collect()
        } else if let Some(Resolved::Function(name)) = analysis.names.get(&callee.id)
            && let Some(sig) = analysis.functions.get(name)
        {
            // What a method is called on is no argument in the parentheses.
            let receiver = usize::from(matches!(callee.kind, ExprKind::Field { .. }));
            let params = sig.params[receiver..].iter();
            optional = sig.defaults.len();
            params.map(|(name, _)| &**name).collect()
        } else {
            // The built-in functions are mathematics: `min(a: 1, b: 2)` says
            // nothing.
            return;
        };
        if !(names.len().saturating_sub(optional)..=names.len()).contains(&args.len()) {
            return;
        }
        let starts = self.argument_starts(callee, args);
        for ((name, arg), offset) in names.iter().zip(args).zip(starts) {
            // The function's name is enough to tell what a lone argument is,
            // unless it is a bare value.
            let bare = matches!(
                arg.kind,
                ExprKind::Number(_) | ExprKind::Bool(_) | ExprKind::Null
            );
            if arg.parameter().is_some() {
                break; // it says so, and so do the rest
            }
            let is_named = shown_name(name) != NOTHING;
            if is_named && written_name(arg) != Some(name) && (names.len() > 1 || bare) {
                found.push(Hint {
                    offset,
                    label: format!("{name}:"),
                    kind: HintKind::Parameter,
                });
            }
        }
    }

    /// Where each argument begins, with the parentheses around it, which its
    /// span may leave out.
    fn argument_starts(&self, callee: &Expr, args: &[Expr]) -> Vec<usize> {
        use TokenKind::*;
        let mut tokens = self
            .tokens
            .iter()
            .skip_while(|t| t.span.start < callee.span.end || t.kind != LParen)
            .skip(1)
            .peekable();
        let mut starts: Vec<usize> = tokens.peek().map(|t| t.span.start).into_iter().collect();
        let mut depth = 0;
        while let Some(token) = tokens.next() {
            match token.kind {
                LParen | LBracket | LBrace => depth += 1,
                RParen | RBracket | RBrace if depth == 0 => break,
                RParen | RBracket | RBrace => depth -= 1,
                // One of a closure's parameters.
                Comma
                    if args
                        .iter()
                        .any(|a| (a.span.start..a.span.end).contains(&token.span.start)) => {}
                Comma if depth == 0 => starts.extend(tokens.peek().map(|t| t.span.start)),
                _ => {}
            }
        }
        starts
    }
}

fn names_its_type(value: Option<&Expr>) -> bool {
    value.is_some_and(|v| matches!(v.kind, ExprKind::Struct { .. } | ExprKind::Variant { .. }))
}

/// Whether a type is worth showing: no part of it is an error, and it has
/// values.
fn is_known(t: &Type) -> bool {
    match t {
        Type::Array(inner, _) | Type::Ref { inner, .. } => is_known(inner),
        Type::Closure(_) => false, // it has no name
        t => !t.is_lenient() && *t != Type::Unit,
    }
}

/// The name an argument ends with: `x` in `x`, `&mut x`, `p.x` and
/// `b.sensor(@x)`.
fn written_name(arg: &Expr) -> Option<&str> {
    let mut arg = arg;
    while let ExprKind::Unary {
        op: UnaryOp::Borrow | UnaryOp::BorrowMut | UnaryOp::Deref,
        operand,
    } = &arg.kind
    {
        arg = operand;
    }
    match &arg.kind {
        ExprKind::Name(name) | ExprKind::Field { name, .. } => Some(name),
        ExprKind::Call { callee, args } => match (&callee.kind, &args[..]) {
            (ExprKind::Field { name, .. }, [arg]) if &**name == "sensor" => match &arg.kind {
                ExprKind::Constant(name) => Some(name),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}
