//! Going over a syntax tree without recursion: a chain of operators nests
//! without limit (GRAMMAR.md D16).

use super::ast::{
    Block, Expr, ExprKind, FieldInit, Generic, Item, ItemKind, MatchArm, Param, Pattern,
    PatternKind, Program, Stmt, StmtKind, StructField, Target, TopLevel, TypeArg, TypeExpr,
    TypeKind,
};
use crate::source::Span;

/// Any node of the tree. A block expression is an [`Expr`](Node::Expr) whose
/// child is the [`Block`](Node::Block).
#[derive(Clone, Copy, Debug)]
pub enum Node<'a> {
    Program(&'a Program),
    Item(&'a Item),
    Param(&'a Param),
    Generic(&'a Generic),
    StructField(&'a StructField),
    Stmt(&'a Stmt),
    Block(&'a Block),
    Expr(&'a Expr),
    FieldInit(&'a FieldInit),
    Arm(&'a MatchArm),
    Pattern(&'a Pattern),
    Type(&'a TypeExpr),
}

/// Every node under `root`, parents first and in the order of the source.
pub fn walk(root: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    let mut stack = vec![root];
    std::iter::from_fn(move || {
        let node = stack.pop()?;
        let from = stack.len();
        node.children(&mut stack);
        stack[from..].reverse();
        Some(node)
    })
}

impl<'a> Node<'a> {
    pub fn span(self) -> Span {
        match self {
            Node::Program(n) => n.span,
            Node::Item(n) => n.span,
            Node::Param(n) => n.span,
            Node::Generic(n) => n.span,
            Node::StructField(n) => n.span,
            Node::Stmt(n) => n.span,
            Node::Block(n) => n.span,
            Node::Expr(n) => n.span,
            Node::FieldInit(n) => n.span,
            Node::Arm(n) => n.span,
            Node::Pattern(n) => n.span,
            Node::Type(n) => n.span,
        }
    }

    /// Adds the nodes right under this one to `out`, in order.
    pub fn children(self, out: &mut Vec<Node<'a>>) {
        match self {
            Node::Program(p) => out.extend(p.body.iter().map(|n| match n {
                TopLevel::Item(item) => Node::Item(item),
                TopLevel::Stmt(stmt) => Node::Stmt(stmt),
            })),
            Node::Item(item) => match &item.kind {
                ItemKind::Function(f) => {
                    out.extend(f.generics.own().iter().map(Node::Generic));
                    out.extend(f.params.iter().map(Node::Param));
                    out.extend(f.return_type.as_ref().map(Node::Type));
                    out.push(Node::Block(&f.body));
                }
                ItemKind::Struct(s) => {
                    out.extend(s.generics.iter().map(Node::Generic));
                    out.extend(s.fields.iter().map(Node::StructField));
                }
                ItemKind::Remote(r) => out.extend(r.fields.iter().map(Node::StructField)),
                ItemKind::Expose(e) => out.push(Node::Type(&e.ty)),
                ItemKind::Const(c) => {
                    out.extend(c.ty.as_ref().map(Node::Type));
                    out.push(Node::Expr(&c.value));
                }
                ItemKind::Impl(i) => {
                    out.extend(i.generics.iter().map(Node::Generic));
                    out.extend(i.members.iter().map(Node::Item));
                }
                ItemKind::Enum(e) => {
                    if let Some(data) = &e.data {
                        out.extend(data.generics.iter().map(Node::Generic));
                        out.extend(data.fields.iter().map(|f| Node::Type(&f.ty)));
                    }
                }
                ItemKind::Trait(t) => out.extend(t.members.iter().map(Node::Item)),
                ItemKind::Alias(a) => {
                    out.extend(a.generics.iter().map(Node::Generic));
                    out.push(Node::Type(&a.ty));
                }
                ItemKind::Link(_) | ItemKind::Processors(_) | ItemKind::Import(_) => {}
            },
            Node::Param(p) => {
                out.push(Node::Type(&p.ty));
                out.extend(p.default.as_ref().map(Node::Expr));
            }
            Node::Generic(_) => {}
            Node::StructField(f) => {
                out.push(Node::Type(&f.ty));
                out.extend(f.default.iter().map(Node::Expr));
            }
            Node::Stmt(stmt) => match &stmt.kind {
                StmtKind::Let(l) => {
                    out.extend(l.ty.as_ref().map(Node::Type));
                    out.extend(l.value.as_ref().map(Node::Expr));
                }
                StmtKind::Destructure(d) => {
                    out.push(Node::Pattern(&d.pattern));
                    out.extend(d.ty.as_ref().map(Node::Type));
                    out.push(Node::Expr(&d.value));
                    out.extend(d.otherwise.as_ref().map(Node::Block));
                }
                StmtKind::Assign { target, value, .. } => {
                    out.extend([Node::Expr(target), Node::Expr(value)]);
                }
                StmtKind::AssignParts { targets, value } => {
                    out.extend(targets.iter().flat_map(Target::places).map(Node::Expr));
                    out.push(Node::Expr(value));
                }
                StmtKind::Return(value) => out.extend(value.as_ref().map(Node::Expr)),
                StmtKind::Expr { expr, .. } => out.push(Node::Expr(expr)),
                StmtKind::Break { value, .. } => out.extend(value.as_ref().map(Node::Expr)),
                StmtKind::Continue(_) => {}
            },
            Node::Block(b) => {
                out.extend(b.statements.iter().map(Node::Stmt));
                out.extend(b.tail.as_deref().map(Node::Expr));
            }
            Node::Expr(e) => expr_children(e, out),
            Node::FieldInit(f) => out.push(Node::Expr(&f.value)),
            Node::Arm(arm) => {
                out.extend(arm.patterns.iter().map(Node::Pattern));
                out.extend(arm.guard.iter().map(Node::Expr));
                out.push(Node::Expr(&arm.body));
            }
            Node::Pattern(p) => match &p.kind {
                PatternKind::Literal(value) => out.push(Node::Expr(value)),
                PatternKind::Range { start, end, .. } => {
                    out.extend(start.iter().chain(end).map(Node::Expr));
                }
                PatternKind::Name { name, .. } => out.push(Node::Expr(name)),
                PatternKind::Variant { values, .. } => {
                    out.extend(values.iter().flatten().map(Node::Pattern));
                }
                PatternKind::Tuple(parts) => out.extend(parts.iter().map(Node::Pattern)),
                PatternKind::Struct { fields, .. } => {
                    out.extend(fields.iter().map(|f| Node::Pattern(&f.pattern)));
                }
                PatternKind::Wildcard => {}
            },
            Node::Type(t) => match &t.kind {
                TypeKind::Named { args, .. } => {
                    out.extend(args.iter().flat_map(types_of));
                }
                TypeKind::Ref { inner, .. } => out.push(Node::Type(inner)),
                TypeKind::Tuple(parts) => out.extend(parts.iter().map(Node::Type)),
                TypeKind::Function { params, result, .. } => {
                    out.extend(params.iter().chain(result.as_deref()).map(Node::Type));
                }
                TypeKind::Unit | TypeKind::Inferred => {}
            },
        }
    }
}

/// The type in an argument, or the names in a length.
fn types_of(arg: &TypeArg) -> Vec<Node<'_>> {
    match arg {
        TypeArg::Type(t) => vec![Node::Type(t)],
        TypeArg::Size(_) => Vec::new(),
        TypeArg::Length(length) => length.names().into_iter().map(Node::Type).collect(),
    }
}

fn expr_children<'a>(expr: &'a Expr, out: &mut Vec<Node<'a>>) {
    match &expr.kind {
        ExprKind::Number(_)
        | ExprKind::Str(_)
        | ExprKind::Bool(_)
        | ExprKind::Null
        | ExprKind::Constant(_)
        | ExprKind::Unit
        | ExprKind::Name(_)
        | ExprKind::Variant { .. } => {}
        ExprKind::Path(path) => {
            let owner = path.owner.iter().flat_map(|(_, args)| args);
            out.extend(owner.chain(&path.args).flat_map(types_of));
        }
        ExprKind::Struct { fields, base, .. } => {
            out.extend(fields.iter().map(Node::FieldInit));
            out.extend(base.as_deref().map(Node::Expr));
        }
        ExprKind::Array(items) | ExprKind::Tuple(items) | ExprKind::Format(items) => {
            out.extend(items.iter().map(Node::Expr))
        }
        ExprKind::Unary { operand: inner, .. } | ExprKind::Field { target: inner, .. } => {
            out.push(Node::Expr(inner))
        }
        ExprKind::ArrayRepeat { value: a, count: b }
        | ExprKind::Binary {
            left: a, right: b, ..
        }
        | ExprKind::Index {
            target: a,
            index: b,
        } => out.extend([Node::Expr(a), Node::Expr(b)]),
        ExprKind::Slice { target, ends, .. } => {
            out.push(Node::Expr(target));
            out.extend(ends.iter().flatten().map(|e| Node::Expr(e)));
        }
        ExprKind::Call { callee, args } => {
            out.push(Node::Expr(callee));
            out.extend(args.iter().map(Node::Expr));
        }
        ExprKind::Named { value, .. } => out.push(Node::Expr(value)),
        ExprKind::Closure(c) => {
            out.extend(c.params.iter().map(Node::Param));
            out.extend(c.result.as_ref().map(Node::Type));
            out.push(Node::Expr(&c.body));
        }
        ExprKind::Block(b) => out.push(Node::Block(b)),
        ExprKind::If(i) => {
            out.extend([Node::Expr(&i.condition), Node::Block(&i.then)]);
            out.extend(i.otherwise.as_deref().map(Node::Expr));
        }
        ExprKind::Bind(b) => {
            out.extend([Node::Expr(&b.target), Node::Block(&b.body)]);
            out.extend(b.otherwise.as_ref().map(Node::Block));
        }
        ExprKind::Draw(d) => out.extend([Node::Expr(&d.display), Node::Block(&d.body)]),
        ExprKind::While {
            condition, body, ..
        } => {
            out.extend([Node::Expr(condition), Node::Block(body)]);
        }
        ExprKind::Repeat {
            body, condition, ..
        } => {
            out.extend([Node::Block(body), Node::Expr(condition)]);
        }
        ExprKind::Loop { body, .. } => out.push(Node::Block(body)),
        ExprKind::For(node) => {
            out.push(Node::Expr(&node.iterable));
            out.extend(node.step.as_deref().map(Node::Expr));
            out.push(Node::Block(&node.body));
        }
        ExprKind::Match {
            scrutinee, arms, ..
        } => {
            out.push(Node::Expr(scrutinee));
            out.extend(arms.iter().map(Node::Arm));
        }
    }
}
