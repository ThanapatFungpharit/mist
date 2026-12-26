//! Expressions and functions, run while compiling (SEMANTICS.md S21).
//!
//! It runs the syntax tree, before anything is checked: the lengths of arrays, and so
//! the types, depend on constants. What it can't make sense of is therefore `Wrong`, and
//! left to the checker to report.

use std::sync::Arc;

use super::analysis::{COPY, NUMBER};
use super::catalog::{CONSTANTS, PACK_COLOR, math_constant, math_operation};
use super::constants::{Constant, Fault, Known, Unknown, applied, index_of, operator};
use crate::mlog::OpKind;
use crate::numbers::{Number, pack_color};
use crate::source::Span;
use crate::syntax::ast::{
    AssignOp, BinaryOp, Block, COMPARE, Expr, ExprKind, For, Function, If, Label, MatchArm, NEGATE,
    NEXT, Path, Pattern, PatternKind, SELF, Stmt, StmtKind, Struct, Target, TypeArg, TypeExpr,
    TypeKind, UnaryOp, assign_function, member_path, operator_function,
};
use crate::syntax::parser::{RANGE, VEC};
use crate::syntax::tokens::Str;

/// How many expressions a constant may take.
const STEPS: u32 = 1_000_000;
/// How deep the calls in a constant may go.
const DEPTH: usize = 100;
/// How many elements an array may have while compiling: no processor holds as many.
const ELEMENTS: usize = 100_000;

/// What an expression finds around it.
pub trait Names<'a> {
    /// The value of an operand that depends on what was declared or checked: a name, a
    /// variant, and `a.len` where only the type says it.
    fn named(&self, expr: &Expr) -> Known;

    /// The value of a constant that a function uses.
    fn constant(&self, name: &str, span: Span) -> Option<Known>;

    /// A function that may be called.
    fn function(&self, name: &str, span: Span) -> Option<&'a Function>;

    /// Whether functions run here. Elsewhere a call has no value.
    fn runs(&self) -> bool;

    /// The struct of a literal.
    fn structure(&self, name: &str) -> Option<&'a Struct>;

    /// The number of a variant.
    fn number(&self, enumeration: &str, variant: &str) -> Option<i64>;

    /// How many values a variant holds, for an enum with values.
    fn held(&self, enumeration: &str, variant: &str) -> Option<usize>;
}

/// The value of `expr`, computed as MLOG computes it.
pub fn known<'a>(expr: &Expr, names: &dyn Names<'a>) -> Known {
    let mut evaluator = Evaluator {
        names,
        steps: STEPS,
        calls: Vec::new(),
    };
    evaluator.value(expr).map_err(|stop| match stop {
        Stop::Unknown(why) => why,
        _ => Unknown::Wrong, // a `return` or a `break` outside of what it leaves
    })
}

/// Why the code that runs doesn't go on.
enum Stop {
    Unknown(Unknown),
    Return(Constant),
    /// What a `break` leaves, and gives.
    Break(Option<Str>, Constant),
    Continue(Option<Str>),
}

impl From<Unknown> for Stop {
    fn from(why: Unknown) -> Stop {
        Stop::Unknown(why)
    }
}

type Found<T = Constant> = Result<T, Stop>;

/// The variables of a function that runs, the innermost last.
type Variables = Vec<(Str, Constant)>;

struct Evaluator<'n, 'a> {
    names: &'n dyn Names<'a>,
    steps: u32,
    calls: Vec<Variables>,
}

/// A part of a variable, from the outside in.
enum Step {
    Field(Str),
    Index(usize),
}

impl<'a> Evaluator<'_, 'a> {
    fn step(&mut self, span: Span) -> Found<()> {
        let left = self.steps.checked_sub(1);
        self.steps = left.ok_or(Unknown::Fails(span, Fault::Endless))?;
        Ok(())
    }

    fn variable(&mut self, name: &str) -> Option<&mut Constant> {
        let mut own = self.calls.last_mut()?.iter_mut().rev();
        own.find(|(n, _)| **n == *name).map(|(_, value)| value)
    }

    fn declare(&mut self, name: &Str, value: Constant) {
        let own = self.calls.last_mut().expect("a function that runs");
        own.push((name.clone(), value));
    }

    /// Runs `code`, and forgets the variables that it declares.
    fn scoped<T>(&mut self, code: impl FnOnce(&mut Self) -> Found<T>) -> Found<T> {
        let depth = self.calls.last().map_or(0, Vec::len);
        let found = code(self);
        if let Some(own) = self.calls.last_mut() {
            own.truncate(depth);
        }
        found
    }

    // Expressions.

    fn value(&mut self, expr: &Expr) -> Found {
        // A chain of operators can be any length (GRAMMAR.md D16).
        let mut spine = Vec::new();
        let mut first = expr;
        while let ExprKind::Binary { op, left, right } = &first.kind {
            if op.is_range() {
                break;
            }
            spine.push((first, *op, left, right));
            first = left;
        }
        let mut value = self.chain(first)?;
        for (node, op, left, right) in spine.into_iter().rev() {
            let span = node.span;
            if let Some(name) = operator_function(op)
                && let Some(f) = self.operator(&value, name, span)?
            {
                let right = (self.value(right.lent())?, right.lent());
                value = self.run_with(node, f, vec![Some((value, &**left)), Some(right)], &[])?;
                if name == COMPARE {
                    let zero = Constant::Number(Number::Int(0));
                    value = applied(operator(op).expect("a comparison"), &[value, zero], span)?;
                }
                continue;
            }
            // In a function, the right side may not be meant to run.
            let settled = Constant::Bool(op == BinaryOp::Or);
            if matches!(op, BinaryOp::And | BinaryOp::Or)
                && value == settled
                && !self.calls.is_empty()
            {
                continue;
            }
            let right = self.value(right)?;
            let kind = match op {
                BinaryOp::And => OpKind::And,
                BinaryOp::Or => OpKind::Or,
                op => operator(op).expect("not a range"),
            };
            value = match op {
                BinaryOp::Eq | BinaryOp::Ne if value.has_parts() => {
                    let same = self.same(&value, &right, span)?;
                    Constant::Bool(same == (op == BinaryOp::Eq))
                }
                _ => applied(kind, &[value, right], span)?,
            };
        }
        Ok(value)
    }

    /// Whether two values are equal, part by part (S5).
    fn same(&mut self, a: &Constant, b: &Constant, span: Span) -> Found<bool> {
        self.step(span)?;
        let parts: Vec<(&Constant, &Constant)> = match (a, b) {
            (Constant::Array(a), Constant::Array(b)) => a.iter().zip(b.iter()).collect(),
            (Constant::Struct { fields: a, .. }, Constant::Struct { fields: b, .. }) => {
                let other = |name: &Str| b.iter().find(|(n, _)| n == name).map(|(_, x)| x);
                let parts = a.iter().map(|(name, x)| Some((x, other(name)?)));
                parts.collect::<Option<_>>().ok_or(Unknown::Wrong)?
            }
            (
                Constant::Made {
                    variant, values, ..
                },
                Constant::Made {
                    variant: other,
                    values: others,
                    ..
                },
            ) => {
                if variant != other {
                    return Ok(false);
                }
                values.iter().zip(others.iter()).collect()
            }
            _ => {
                let same = applied(OpKind::Equal, &[a.clone(), b.clone()], span)?;
                return Ok(same == Constant::Bool(true));
            }
        };
        for (a, b) in parts {
            if !self.same(a, b, span)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Fields, elements and calls of methods, one after the other: as many as there are,
    /// without recursing down them.
    fn chain(&mut self, expr: &Expr) -> Found {
        let mut spine = Vec::new();
        let mut first = expr;
        loop {
            let target = match &first.kind {
                ExprKind::Field { target, .. } | ExprKind::Index { target, .. } => target,
                ExprKind::Call { callee, .. } => match &callee.kind {
                    ExprKind::Field { target, .. } => target,
                    _ => break,
                },
                _ => break,
            };
            spine.push(first);
            first = target;
        }
        if spine.is_empty() {
            return self.operand(first);
        }
        // The length of an array is known where its elements aren't (S22).
        let mut value = self.operand(first);
        for link in spine.into_iter().rev() {
            if self.calls.is_empty() && matches!(value, Err(Stop::Unknown(Unknown::Varies(_)))) {
                value = match &link.kind {
                    ExprKind::Field { .. } => self.names.named(link).map_err(Stop::from),
                    _ => Err(Unknown::Varies(link.span).into()),
                };
                continue;
            }
            let own = value?;
            value = match &link.kind {
                ExprKind::Field { name, .. } => part(&own, name, link.span),
                ExprKind::Index { index, .. } => {
                    let at = self.index(index)?;
                    element(&own, at, index.span)
                }
                ExprKind::Call { callee, args } => self.method(link, callee, own, args),
                _ => unreachable!("a link"),
            };
        }
        value
    }

    fn index(&mut self, index: &Expr) -> Found<f64> {
        let index = self.value(index)?;
        let number = index_of(&index, |e, v| self.names.number(e, v));
        Ok(number.ok_or(Unknown::Wrong)?.to_f64())
    }

    fn operand(&mut self, expr: &Expr) -> Found {
        self.step(expr.span)?;
        let varies = Err(Unknown::Varies(expr.span).into());
        Ok(match &expr.kind {
            ExprKind::Number(n) => Constant::Number(*n),
            ExprKind::Bool(b) => Constant::Bool(*b),
            ExprKind::Str(text) => Constant::Str(text.clone()),
            ExprKind::Binary { left, right, .. } => {
                let ends = [("start", self.value(left)?), ("end", self.value(right)?)];
                Constant::Struct {
                    name: RANGE.into(),
                    fields: Arc::new(ends.map(|(name, x)| (name.into(), x)).into()),
                }
            }
            ExprKind::Slice {
                target,
                ends: [start, end],
                is_inclusive,
            } => {
                let Constant::Array(elements) = self.value(target)? else {
                    return varies;
                };
                let first = start.as_ref().map_or(Ok(0.0), |e| self.index(e))?;
                let size = elements.len() as f64;
                let end = end.as_ref().map_or(Ok(size), |e| self.index(e))?;
                let end = end + f64::from(u8::from(*is_inclusive));
                let own = elements.get(first as usize..end as usize);
                Constant::Array(Arc::new(own.ok_or(Unknown::Wrong)?.to_vec()))
            }
            ExprKind::Unit => Constant::unit(),
            ExprKind::Constant(name) => match (math_constant(name), CONSTANTS.get(&**name)) {
                (Some(x), _) => Constant::Number(Number::Float(x)),
                (_, Some(t)) if t.is_named() => Constant::Content(name.clone()),
                (_, Some(_)) => return varies,
                (_, None) => return Err(Unknown::Wrong.into()),
            },
            ExprKind::Name(name) => {
                if let Some(value) = self.variable(name) {
                    return Ok(value.clone());
                }
                if self.calls.is_empty() {
                    return Ok(self.names.named(expr)?);
                }
                match self.names.constant(name, expr.span) {
                    Some(known) => known?,
                    None => return varies,
                }
            }
            ExprKind::Variant {
                enumeration,
                variant,
            } => return self.variant(expr, enumeration, variant, Vec::new()),
            ExprKind::Path(path) => match &path.owner {
                Some((owner, _)) => return self.variant(expr, owner, &path.name, Vec::new()),
                None => return varies,
            },
            ExprKind::Struct { name, .. } if &**name == VEC => return varies,
            ExprKind::Struct { name, fields, base } => {
                let mut values = Vec::new();
                for f in fields {
                    values.push((f.name.clone(), self.value(&f.value)?));
                }
                if let Some(base) = base {
                    let Constant::Struct { fields, .. } = self.value(base)? else {
                        return Err(Unknown::Wrong.into());
                    };
                    let rest = fields.iter().filter(|(n, _)| !is_given(&values, n));
                    let rest: Vec<_> = rest.cloned().collect();
                    values.extend(rest);
                } else if let Some(s) = self.names.structure(name) {
                    for f in &s.fields {
                        if let Some(default) = &f.default
                            && !is_given(&values, &f.name)
                        {
                            // It sees nothing of the function around it.
                            self.calls.push(Variables::new());
                            let value = self.value(default);
                            self.calls.pop();
                            values.push((f.name.clone(), value?));
                        }
                    }
                }
                Constant::Struct {
                    name: name.clone(),
                    fields: Arc::new(values),
                }
            }
            ExprKind::Tuple(parts) => {
                let values = self.values(parts)?.into_iter().enumerate();
                Constant::Struct {
                    name: "".into(),
                    fields: Arc::new(values.map(|(n, x)| (n.to_string().into(), x)).collect()),
                }
            }
            ExprKind::Array(elements) => Constant::Array(Arc::new(self.values(elements)?)),
            ExprKind::ArrayRepeat { value, count } => {
                let value = self.value(value)?;
                let Constant::Number(n) = self.value(count)? else {
                    return Err(Unknown::Wrong.into());
                };
                let n = n.to_f64();
                if n.fract() != 0.0 || n < 1.0 {
                    return Err(Unknown::Wrong.into());
                }
                if n > ELEMENTS as f64 {
                    return varies;
                }
                Constant::Array(Arc::new(vec![value; n as usize]))
            }
            ExprKind::Unary { op, operand } => {
                let kind = match op {
                    UnaryOp::Neg => OpKind::Neg,
                    UnaryOp::BitNot => OpKind::BitNot,
                    UnaryOp::Not => OpKind::Not,
                    // A reference is a copy, written back where it may change.
                    UnaryOp::Deref | UnaryOp::Borrow if !self.calls.is_empty() => {
                        return self.value(operand);
                    }
                    _ => return varies,
                };
                let value = self.value(operand)?;
                if kind == OpKind::Neg
                    && let Some(f) = self.operator(&value, NEGATE, expr.span)?
                {
                    return self.run_with(expr, f, vec![Some((value, operand))], &[]);
                }
                applied(kind, &[value], expr.span)?
            }
            ExprKind::Call { callee, args } => return self.call(expr, callee, args),
            ExprKind::Block(block) if !self.calls.is_empty() => return self.block(block),
            ExprKind::If(node) if !self.calls.is_empty() => return self.if_(node),
            ExprKind::Match {
                scrutinee, arms, ..
            } if !self.calls.is_empty() => {
                let value = self.value(scrutinee)?;
                return self.match_(expr, &value, arms);
            }
            ExprKind::While {
                label,
                condition,
                body,
            } if !self.calls.is_empty() => {
                while self.test(condition)? {
                    if self.lap(label.as_ref(), body)? {
                        break;
                    }
                }
                Constant::unit()
            }
            ExprKind::Repeat {
                label,
                body,
                condition,
            } if !self.calls.is_empty() => {
                while !self.lap(label.as_ref(), body)? && !self.test(condition)? {}
                Constant::unit()
            }
            ExprKind::Loop { label, body } if !self.calls.is_empty() => loop {
                if let Some(value) = self.left(label.as_ref(), body)? {
                    return Ok(value);
                }
            },
            ExprKind::For(node) if !self.calls.is_empty() => return self.for_(node),
            _ => return varies,
        })
    }

    fn values(&mut self, exprs: &[Expr]) -> Found<Vec<Constant>> {
        exprs.iter().map(|e| self.value(e)).collect()
    }

    fn test(&mut self, condition: &Expr) -> Found<bool> {
        match self.value(condition)? {
            Constant::Bool(b) => Ok(b),
            _ => Err(Unknown::Wrong.into()),
        }
    }

    /// `Shape::Circle(2)`, or one without values.
    fn variant(
        &mut self,
        expr: &Expr,
        enumeration: &Str,
        variant: &Str,
        values: Vec<Constant>,
    ) -> Found {
        if let Some(held) = self.names.held(enumeration, variant) {
            if held != values.len() {
                return Err(Unknown::Wrong.into());
            }
            return Ok(Constant::Made {
                enumeration: enumeration.clone(),
                variant: variant.clone(),
                values: Arc::new(values),
            });
        }
        if let Some(known) = self
            .names
            .constant(&member_path(enumeration, variant), expr.span)
        {
            return Ok(known?);
        }
        Ok(Constant::Variant {
            enumeration: enumeration.clone(),
            variant: variant.clone(),
        })
    }

    // Calls.

    fn call(&mut self, expr: &Expr, callee: &Expr, args: &[Expr]) -> Found {
        let varies = Err(Unknown::Varies(expr.span).into());
        let (name, sizes): (Str, &[TypeArg]) = match &callee.kind {
            ExprKind::Name(name) => (name.clone(), &[]),
            ExprKind::Variant {
                enumeration,
                variant,
            } => {
                if self.names.held(enumeration, variant).is_some() {
                    let values = self.values(args)?;
                    return self.variant(expr, enumeration, variant, values);
                }
                (member_path(enumeration, variant), &[])
            }
            ExprKind::Path(Path {
                owner: Some((owner, _)),
                name,
                args: sizes,
            }) => {
                if self.names.held(owner, name).is_some() {
                    let values = self.values(args)?;
                    return self.variant(expr, owner, name, values);
                }
                (member_path(owner, name), sizes)
            }
            ExprKind::Path(path) => (path.name.clone(), &path.args),
            _ => return varies,
        };
        if let Some(f) = self.names.function(&name, callee.span) {
            return self.run(expr, f, None, args, sizes);
        }
        match (&*name, args) {
            (NUMBER, [arg]) => {
                let number = match self.value(arg)? {
                    Constant::Bool(b) => i128::from(b),
                    Constant::Variant {
                        enumeration,
                        variant,
                    } => {
                        let number = self.names.number(&enumeration, &variant);
                        number.ok_or(Unknown::Wrong)?.into()
                    }
                    _ => return Err(Unknown::Wrong.into()),
                };
                Ok(Constant::Number(Number::Int(number)))
            }
            (NUMBER, _) => Err(Unknown::Wrong.into()),
            (COPY, [arg]) if !self.calls.is_empty() => self.value(arg),
            ("stop", []) if !self.calls.is_empty() => {
                Err(Unknown::Fails(expr.span, Fault::Stops).into())
            }
            (PACK_COLOR, args) => match self.values(args)?[..] {
                [
                    Constant::Number(r),
                    Constant::Number(g),
                    Constant::Number(b),
                    Constant::Number(a),
                ] => {
                    let color = pack_color([r, g, b, a].map(Number::to_f64));
                    Ok(Constant::Number(Number::Float(color)))
                }
                _ => Err(Unknown::Wrong.into()),
            },
            _ => {
                let Some(kind) = math_operation(&name).filter(|k| k.is_exact()) else {
                    return varies;
                };
                let args = self.values(args)?;
                if args.len() != if kind.is_unary() { 1 } else { 2 } {
                    return Err(Unknown::Wrong.into());
                }
                Ok(applied(kind, &args, expr.span)?)
            }
        }
    }

    /// `v.f(…)`, on a value of a type that the program declares.
    fn method(&mut self, expr: &Expr, callee: &Expr, value: Constant, args: &[Expr]) -> Found {
        let ExprKind::Field { target, name } = &callee.kind else {
            unreachable!("a method is called on something");
        };
        match self.function_of(&value, name, callee.span) {
            Some(f) => self.run(expr, f, Some((target, value)), args, &[]),
            None => Err(Unknown::Varies(expr.span).into()),
        }
    }

    /// The function `name` of the type of a value.
    fn function_of(&self, value: &Constant, name: &str, span: Span) -> Option<&'a Function> {
        let owner = match value {
            Constant::Struct { name, .. } if !name.is_empty() => name,
            Constant::Variant { enumeration, .. } | Constant::Made { enumeration, .. } => {
                enumeration
            }
            Constant::Number(_) => "number",
            Constant::Bool(_) => "bool",
            Constant::Str(_) => "str",
            Constant::Array(_) => "Array",
            _ => return None,
        };
        self.names.function(&member_path(owner, name), span)
    }

    /// The function that an operator on `value` calls, if it calls one (S45).
    fn operator(&self, value: &Constant, name: &str, at: Span) -> Found<Option<&'a Function>> {
        if matches!(value, Constant::Number(_)) {
            return Ok(None);
        }
        if !self.names.runs() {
            return Err(Unknown::Varies(at).into());
        }
        Ok(self.function_of(value, name, at))
    }

    /// Runs the function `f`, called on `receiver`.
    fn run(
        &mut self,
        expr: &Expr,
        f: &'a Function,
        receiver: Option<(&Expr, Constant)>,
        args: &[Expr],
        sizes: &[TypeArg],
    ) -> Found {
        if self.calls.len() >= DEPTH {
            return Err(Unknown::Fails(expr.span, Fault::Endless).into());
        }
        let mut given = Vec::new();
        given.resize_with(f.params.len(), || None);
        let own = usize::from(receiver.is_some());
        if let Some((target, value)) = receiver {
            *given.get_mut(0).ok_or(Unknown::Wrong)? = Some((value, target));
        }
        for (n, arg) in args.iter().enumerate() {
            let at = match arg.parameter() {
                Some(name) => f.params.iter().position(|p| p.name == *name),
                None => Some(n + own),
            };
            let inner = arg.given().lent();
            let value = self.value(inner)?;
            let place = at.and_then(|at| given.get_mut(at));
            *place.ok_or(Unknown::Wrong)? = Some((value, inner));
        }
        self.run_with(expr, f, given, sizes)
    }

    /// Runs the function `f` with the value of each parameter that is given one.
    fn run_with(
        &mut self,
        expr: &Expr,
        f: &'a Function,
        given: Vec<Option<(Constant, &Expr)>>,
        sizes: &[TypeArg],
    ) -> Found {
        // Where to put what the function makes of its `&mut` parameters.
        let mut places = Vec::new();
        let mut values = Vec::new();
        for (p, given) in f.params.iter().zip(given) {
            let (value, arg) = given.unzip();
            if let Some(arg) = arg
                && matches!(p.ty.kind, TypeKind::Ref { mutable: true, .. })
            {
                places.push((p.name.clone(), self.place(arg)?));
            }
            values.push(value);
        }
        let (value, variables) = self.ran(expr, f, values, sizes)?;
        for (name, (root, path)) in places {
            let own = variables.iter().rev().find(|(n, _)| *n == name);
            let value = own.expect("a parameter").1.clone();
            if let Some(root) = root {
                let variable = self.variable(&root).ok_or(Unknown::Wrong)?;
                *inside(variable, &path, expr.span)? = value;
            }
        }
        Ok(value)
    }

    /// What the function `f` gives, and its parameters afterwards.
    fn ran(
        &mut self,
        expr: &Expr,
        f: &'a Function,
        given: Vec<Option<Constant>>,
        sizes: &[TypeArg],
    ) -> Found<(Constant, Variables)> {
        if self.calls.len() >= DEPTH {
            return Err(Unknown::Fails(expr.span, Fault::Endless).into());
        }
        let mut variables = Variables::new();
        for (g, size) in f.generics.written().iter().zip(sizes) {
            if let TypeArg::Size(n) = size {
                variables.push((g.name.clone(), Constant::Number(Number::Int(*n))));
            }
        }
        let mut left_out = Vec::new();
        for (p, given) in f.params.iter().zip(given) {
            let Some(value) = given else {
                left_out.push(p);
                continue;
            };
            lengths(&p.ty, &value, &mut variables);
            variables.push((p.name.clone(), value));
        }
        for p in left_out {
            let default = p.default.as_ref().ok_or(Unknown::Wrong)?;
            variables.push((p.name.clone(), self.value(default)?));
        }
        // What a type parameter stands for is seen first.
        let shared = variables.len();
        self.calls.push(variables);
        let found = self.block(&f.body);
        let mut variables = self.calls.pop().expect("the call");
        variables.truncate(shared);
        let value = match found {
            Ok(value) | Err(Stop::Return(value)) => value,
            Err(Stop::Unknown(why)) => {
                // Outside of functions, the call is what isn't constant.
                let is_first = self.calls.is_empty();
                return Err(match why {
                    Unknown::Varies(at) | Unknown::Null(at) if is_first => {
                        Unknown::Fails(expr.span, Fault::Varies(at.line, at.column))
                    }
                    Unknown::Fails(_, fault) if is_first => Unknown::Fails(expr.span, fault),
                    why => why,
                }
                .into());
            }
            Err(_) => return Err(Unknown::Wrong.into()),
        };
        Ok((value, variables))
    }

    // Statements.

    fn block(&mut self, block: &Block) -> Found {
        self.scoped(|e| {
            for stmt in &block.statements {
                e.statement(stmt)?;
            }
            match &block.tail {
                Some(tail) => e.value(tail),
                None => Ok(Constant::unit()),
            }
        })
    }

    fn statement(&mut self, stmt: &Stmt) -> Found<()> {
        self.step(stmt.span)?;
        let name = |label: &Option<Label>| label.as_ref().map(|l| l.name.clone());
        match &stmt.kind {
            StmtKind::Let(l) => {
                let value = match &l.value {
                    Some(value) => self.value(value)?,
                    // Nothing reads it before it has one, which the checker sees to.
                    None => Constant::unit(),
                };
                self.declare(&l.name, value);
            }
            StmtKind::Destructure(d) => {
                let value = self.value(&d.value)?;
                let mut named = Variables::new();
                if self.matches(&d.pattern, &value, d.otherwise.is_none(), &mut named)? {
                    named.iter().for_each(|(n, x)| self.declare(n, x.clone()));
                } else if let Some(otherwise) = &d.otherwise {
                    self.block(otherwise)?;
                    return Err(Unknown::Wrong.into()); // it can't go on
                } else {
                    return Err(Unknown::Wrong.into());
                }
            }
            StmtKind::Assign { target, op, value } => {
                let right = value.lent();
                let mut value = self.value(right)?;
                let (root, path) = self.place(target)?;
                if let Some(name) = assign_function(*op) {
                    let current = self.stored(root.clone(), &path, target.span)?.clone();
                    if let Some(f) = self.operator(&current, name, stmt.span)? {
                        let given = vec![Some((current, target)), Some((value, right))];
                        let made = self.run_with(right, f, given, &[])?;
                        *self.stored(root, &path, target.span)? = made;
                        return Ok(());
                    }
                }
                let place = self.stored(root, &path, target.span)?;
                if let Some(kind) = compound(*op) {
                    value = applied(kind, &[place.clone(), value], stmt.span)?;
                }
                *place = value;
            }
            StmtKind::AssignParts { targets, value } => {
                let value = self.value(value)?;
                self.assign_parts(targets, &value)?;
            }
            StmtKind::Return(value) => {
                let value = match value {
                    Some(value) => self.value(value)?,
                    None => Constant::unit(),
                };
                return Err(Stop::Return(value));
            }
            StmtKind::Break { label, value } => {
                let value = match value {
                    Some(value) => self.value(value)?,
                    None => Constant::unit(),
                };
                return Err(Stop::Break(name(label), value));
            }
            StmtKind::Continue(label) => return Err(Stop::Continue(name(label))),
            StmtKind::Expr { expr, .. } => {
                self.value(expr)?;
            }
        }
        Ok(())
    }

    fn assign_parts(&mut self, targets: &[Target], value: &Constant) -> Found<()> {
        let Constant::Struct { fields, .. } = value else {
            return Err(Unknown::Wrong.into());
        };
        for (target, (_, part)) in targets.iter().zip(fields.iter()) {
            match target {
                Target::Nowhere => {}
                Target::Place(place) => {
                    let (root, path) = self.place(place)?;
                    *self.stored(root, &path, place.span)? = part.clone();
                }
                Target::Parts(_, targets) => self.assign_parts(targets, part)?,
            }
        }
        Ok(())
    }

    /// What the variable `root` has at `path`.
    fn stored(&mut self, root: Option<Str>, path: &[Step], span: Span) -> Found<&mut Constant> {
        let name = root.ok_or(Unknown::Varies(span))?;
        let variable = self.variable(&name).ok_or(Unknown::Varies(span))?;
        inside(variable, path, span)
    }

    /// The variable that a place is in, if it is in one, and the way to it from there.
    fn place(&mut self, expr: &Expr) -> Found<(Option<Str>, Vec<Step>)> {
        let mut path = Vec::new();
        let mut node = expr;
        loop {
            match &node.kind {
                ExprKind::Name(name) => {
                    path.reverse();
                    return Ok((Some(name.clone()), path));
                }
                ExprKind::Field { target, name } => {
                    path.push(Step::Field(name.clone()));
                    node = target;
                }
                ExprKind::Index { target, index } => {
                    let at = self.index(index)?;
                    if at.trunc() < 0.0 {
                        return Err(Unknown::Fails(index.span, Fault::Index).into());
                    }
                    path.push(Step::Index(at as usize));
                    node = target;
                }
                ExprKind::Unary {
                    op: UnaryOp::Deref,
                    operand,
                } => node = operand,
                _ => return Ok((None, path)),
            }
        }
    }

    // Branches and loops.

    fn if_(&mut self, node: &If) -> Found {
        if self.test(&node.condition)? {
            return self.block(&node.then);
        }
        match &node.otherwise {
            Some(otherwise) => self.value(otherwise),
            None => Ok(Constant::unit()),
        }
    }

    fn match_(&mut self, expr: &Expr, value: &Constant, arms: &[MatchArm]) -> Found {
        for arm in arms {
            for pattern in &arm.patterns {
                let mut named = Variables::new();
                if !self.matches(pattern, value, false, &mut named)? {
                    continue;
                }
                let found = self.scoped(|e| {
                    named.iter().for_each(|(n, x)| e.declare(n, x.clone()));
                    if let Some(guard) = &arm.guard
                        && !e.test(guard)?
                    {
                        return Ok(None);
                    }
                    e.value(&arm.body).map(Some)
                })?;
                if let Some(value) = found {
                    return Ok(value);
                }
                break; // the condition is one for all patterns of the arm
            }
        }
        Err(Unknown::Varies(expr.span).into())
    }

    /// Whether `value` matches, with what the pattern names. With `is_let`, every name is
    /// one for a part (GRAMMAR.md D33).
    fn matches(
        &mut self,
        pattern: &Pattern,
        value: &Constant,
        is_let: bool,
        named: &mut Variables,
    ) -> Found<bool> {
        let parts: Vec<(&Pattern, &Constant)> = match (&pattern.kind, value) {
            (PatternKind::Wildcard, _) => return Ok(true),
            (PatternKind::Name { name, mutable }, _) => {
                let ExprKind::Name(text) = &name.kind else {
                    unreachable!("a name");
                };
                let constant = self.names.constant(text, name.span);
                if let Some(known) = constant.filter(|_| !is_let && !mutable) {
                    return Ok(
                        applied(OpKind::Equal, &[known?, value.clone()], pattern.span)?
                            == Constant::Bool(true),
                    );
                }
                named.push((text.clone(), value.clone()));
                return Ok(true);
            }
            (
                PatternKind::Variant {
                    enumeration,
                    variant,
                    ..
                },
                _,
            ) if let Some(known) =
                (self.names).constant(&member_path(enumeration, variant), pattern.span) =>
            {
                return Ok(
                    applied(OpKind::Equal, &[known?, value.clone()], pattern.span)?
                        == Constant::Bool(true),
                );
            }
            (PatternKind::Literal(literal), _) => {
                let literal = self.value(literal)?;
                return Ok(
                    applied(OpKind::Equal, &[literal, value.clone()], pattern.span)?
                        == Constant::Bool(true),
                );
            }
            (
                PatternKind::Range {
                    start,
                    end,
                    inclusive,
                },
                Constant::Number(x),
            ) => {
                let x = x.to_f64();
                let start = start.as_ref().map(|e| self.index(e)).transpose()?;
                let end = end.as_ref().map(|e| self.index(e)).transpose()?;
                let is_below = |end: f64| x < end || *inclusive && x <= end;
                return Ok(start.is_none_or(|start| start <= x) && end.is_none_or(is_below));
            }
            (
                PatternKind::Variant {
                    variant, values, ..
                },
                Constant::Made {
                    variant: own,
                    values: held,
                    ..
                },
            ) => {
                if variant != own {
                    return Ok(false);
                }
                let values = values.as_deref().unwrap_or_default();
                values.iter().zip(held.iter()).collect()
            }
            (PatternKind::Variant { variant, .. }, Constant::Variant { variant: own, .. }) => {
                return Ok(variant == own);
            }
            (PatternKind::Tuple(parts), Constant::Struct { fields, .. }) => {
                parts.iter().zip(fields.iter().map(|(_, x)| x)).collect()
            }
            (PatternKind::Struct { fields, .. }, Constant::Struct { fields: held, .. }) => {
                let part = |name: &Str| held.iter().find(|(n, _)| n == name).map(|(_, x)| x);
                let parts = fields.iter().map(|f| Some((&f.pattern, part(&f.name)?)));
                parts.collect::<Option<_>>().ok_or(Unknown::Wrong)?
            }
            _ => return Err(Unknown::Wrong.into()),
        };
        for (pattern, value) in parts {
            if !self.matches(pattern, value, is_let, named)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Runs the body of a loop once. Whether the loop then ends.
    fn lap(&mut self, label: Option<&Label>, body: &Block) -> Found<bool> {
        Ok(self.left(label, body)?.is_some())
    }

    /// Runs the body of a loop once. What a `break` gives, if one ends the loop.
    fn left(&mut self, label: Option<&Label>, body: &Block) -> Found<Option<Constant>> {
        self.step(body.span)?;
        let is_own = |name: &Option<Str>| {
            name.is_none() || label.is_some_and(|l| Some(&l.name) == name.as_ref())
        };
        match self.block(body) {
            Ok(_) => Ok(None),
            Err(Stop::Break(name, value)) if is_own(&name) => Ok(Some(value)),
            Err(Stop::Continue(name)) if is_own(&name) => Ok(None),
            Err(stop) => Err(stop),
        }
    }

    fn for_(&mut self, node: &For) -> Found {
        let label = node.label.as_ref();
        let Some((start, end, is_inclusive)) = node.range() else {
            let value = self.value(&node.iterable)?;
            let elements = match value {
                Constant::Array(elements) => elements,
                value if let Some(f) = self.function_of(&value, NEXT, node.iterable.span) => {
                    return self.for_next(node, f, value);
                }
                range @ Constant::Struct { .. } => {
                    let end = |name| match part(&range, name, node.iterable.span)? {
                        Constant::Number(n) => Ok(n.to_f64()),
                        _ => Err(Stop::from(Unknown::Wrong)),
                    };
                    let ends = (end("start")?, end("end")?);
                    return self.count(node, ends, false);
                }
                _ => return Err(Unknown::Varies(node.iterable.span).into()),
            };
            for (n, x) in elements.iter().enumerate() {
                let ends = self.scoped(|e| {
                    if let Some(index) = &node.index {
                        e.declare(&index.name, Constant::Number(Number::Int(n as i128)));
                    }
                    e.declare(&node.var, x.clone());
                    e.lap(label, &node.body)
                })?;
                if ends {
                    break;
                }
            }
            return Ok(Constant::unit());
        };
        let ends = (self.index(start)?, self.index(end)?);
        self.count(node, ends, is_inclusive)
    }

    /// Runs a loop over what the method `next` of `value` gives (S46).
    fn for_next(&mut self, node: &For, next: &'a Function, mut value: Constant) -> Found {
        let at = &node.iterable;
        loop {
            self.step(at.span)?;
            let (found, variables) = self.ran(at, next, vec![Some(value)], &[])?;
            let own = variables
                .into_iter()
                .rev()
                .find(|(name, _)| **name == *SELF);
            value = own.ok_or(Unknown::Wrong)?.1;
            let Constant::Made { values, .. } = found else {
                return Err(Unknown::Wrong.into());
            };
            let Some(element) = values.first() else {
                return Ok(Constant::unit()); // `Option::None`
            };
            let ends = self.scoped(|e| {
                e.declare(&node.var, element.clone());
                e.lap(node.label.as_ref(), &node.body)
            })?;
            if ends {
                return Ok(Constant::unit());
            }
        }
    }

    /// Runs a loop over the numbers of a range.
    fn count(&mut self, node: &For, (mut at, end): (f64, f64), is_inclusive: bool) -> Found {
        let label = node.label.as_ref();
        let step = match &node.step {
            Some(step) => self.index(step)?,
            None => 1.0,
        };
        loop {
            let goes_on = if step < 0.0 { at > end } else { at < end };
            if !(goes_on || is_inclusive && at.total_cmp(&end).is_eq()) {
                return Ok(Constant::unit());
            }
            let ends = self.scoped(|e| {
                e.declare(&node.var, Constant::number(at));
                e.lap(label, &node.body)
            })?;
            if ends {
                return Ok(Constant::unit());
            }
            at += step;
        }
    }
}

fn is_given(values: &Variables, name: &Str) -> bool {
    values.iter().any(|(n, _)| n == name)
}

/// `value.name`.
fn part(value: &Constant, name: &str, span: Span) -> Found {
    match value {
        Constant::Array(elements) if name == "len" => {
            Ok(Constant::Number(Number::Int(elements.len() as i128)))
        }
        Constant::Struct { fields, .. } => {
            let own = fields.iter().find(|(n, _)| **n == *name);
            own.map(|(_, x)| x.clone()).ok_or(Unknown::Wrong.into())
        }
        _ => Err(Unknown::Varies(span).into()),
    }
}

fn element(value: &Constant, at: f64, span: Span) -> Found {
    let Constant::Array(elements) = value else {
        return Err(Unknown::Varies(span).into());
    };
    let at = at.trunc();
    let own = (at >= 0.0).then(|| elements.get(at as usize)).flatten();
    own.cloned()
        .ok_or(Unknown::Fails(span, Fault::Index).into())
}

/// The part of `value` that `path` leads to.
fn inside<'c>(value: &'c mut Constant, path: &[Step], span: Span) -> Found<&'c mut Constant> {
    let mut own = value;
    for step in path {
        own = match (step, own) {
            (Step::Field(name), Constant::Struct { fields, .. }) => {
                let mut fields = Arc::make_mut(fields).iter_mut();
                let own = fields.find(|(n, _)| n == name);
                own.map(|(_, x)| x).ok_or(Unknown::Wrong)?
            }
            (Step::Index(n), Constant::Array(elements)) => {
                let own = Arc::make_mut(elements).get_mut(*n);
                own.ok_or(Unknown::Fails(span, Fault::Index))?
            }
            _ => return Err(Unknown::Varies(span).into()),
        };
    }
    Ok(own)
}

/// Finds what the lengths that `ty` leaves open are, as in `&Array<T, N>`, from a value of
/// that type (S29).
fn lengths(ty: &TypeExpr, value: &Constant, found: &mut Variables) {
    match (&ty.kind, value) {
        (TypeKind::Ref { inner, .. }, _) => lengths(inner, value, found),
        (TypeKind::Named { name, args }, Constant::Array(elements)) if &**name == "Array" => {
            let [TypeArg::Type(element), length] = &args[..] else {
                return;
            };
            if let TypeArg::Type(TypeExpr {
                kind: TypeKind::Named { name, .. },
                ..
            }) = length
            {
                let length = Number::Int(elements.len() as i128);
                found.push((name.clone(), Constant::Number(length)));
            }
            if let Some(first) = elements.first() {
                lengths(element, first, found);
            }
        }
        _ => {}
    }
}

/// The operation of a compound assignment, `None` for `=`.
pub fn compound(op: AssignOp) -> Option<OpKind> {
    Some(match op {
        AssignOp::Assign => return None,
        AssignOp::Add => OpKind::Add,
        AssignOp::Sub => OpKind::Sub,
        AssignOp::Mul => OpKind::Mul,
        AssignOp::Div => OpKind::Div,
        AssignOp::Mod => OpKind::Mod,
        AssignOp::Pow => OpKind::Pow,
        AssignOp::BitAnd => OpKind::BitAnd,
        AssignOp::BitOr => OpKind::BitOr,
        AssignOp::BitXor => OpKind::BitXor,
        AssignOp::Shl => OpKind::Shl,
        AssignOp::Shr => OpKind::Shr,
    })
}
