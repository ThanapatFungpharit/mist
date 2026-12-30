//! Expressions and functions, run while compiling (SEMANTICS.md S21).
//!
//! It runs the syntax tree, before anything is checked: the lengths of arrays, and so
//! the types, depend on constants. What it can't make sense of is therefore `Wrong`, and
//! left to the checker to report.

use std::sync::Arc;

use super::analysis::{COPY, NUMBER};
use super::catalog::{CONSTANTS, PACK_COLOR, math_operation};
use super::constants::{
    Constant, Fault, Known, MAX_ELEMENTS, Unknown, applied, index_of, operator,
};
use crate::mlog::OpKind;
use crate::numbers::{Number, pack_color};
use crate::source::Span;
use crate::syntax::ast::{
    AssignOp, BinaryOp, Block, COMPARE, Expr, ExprKind, For, Function, Generic, If, Label, Length,
    MatchArm, NEXT, Param, Path, Pattern, PatternKind, SELF, Stmt, StmtKind, Struct, Target,
    TypeArg, TypeExpr, TypeKind, UnaryOp, assign_function, member_path, operator_function,
    unary_function, value_field,
};
use crate::syntax::parser::{RANGE, VEC};
use crate::syntax::tokens::Str;

/// How many expressions a constant may take.
const STEPS: u32 = 1_000_000;
/// How deep the calls in a constant may go.
const DEPTH: usize = 100;
/// How many elements of an array are copied in the time of a step.
const COPIED: usize = 64;

/// What an expression finds around it.
pub trait Names<'a> {
    /// The value of an operand that depends on what was declared or checked: a name, a
    /// variant, and `a.len` where only the type says it.
    fn named(&self, expr: &Expr) -> Known;

    /// The value of a constant that a function uses.
    fn constant(&self, name: &str, span: Span) -> Option<Known>;

    /// The functions that a call of `name` at `span`, in the body of `inside`, may mean:
    /// the topmost version first (S52).
    fn functions(&self, name: &str, span: Span, inside: &str) -> Vec<&'a Function>;

    /// Whether functions run here. Elsewhere a call has no value.
    fn runs(&self) -> bool;

    /// A struct of the program, also that of an enum whose variants hold values.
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

/// What a type parameter stands for, as far as the call and the values given say it (S29).
#[derive(Clone)]
enum Shown {
    Number(Option<Number>),
    /// A type, by a value of it.
    Type(Option<Constant>),
}

/// The type parameters of what runs. They hide what the program calls the same.
type Open = Vec<(Str, Shown)>;

/// A function that runs.
struct Frame {
    /// Its name, or `""` for a default.
    function: Str,
    variables: Variables,
    open: Open,
}

impl Frame {
    fn variable(&mut self, name: &str) -> Option<&mut Constant> {
        let mut own = self.variables.iter_mut().rev();
        own.find(|(n, _)| **n == *name).map(|(_, value)| value)
    }
}

struct Evaluator<'n, 'a> {
    names: &'n dyn Names<'a>,
    steps: u32,
    calls: Vec<Frame>,
}

/// A part of a variable, from the outside in.
enum Step {
    Field(Str),
    Index(usize),
}

/// A variable, and the way to a part of it.
type Place = (Str, Vec<Step>);

/// What a parameter is given, and where that is, if it has a place.
struct Given {
    value: Constant,
    place: Option<Place>,
}

impl Given {
    /// A value that the function can't change.
    fn value(value: Constant) -> Option<Given> {
        Some(Given { value, place: None })
    }
}

/// The type arguments that a call writes: those of the type, as in `Buf::<3>::new()`, and
/// those of the function.
type Written<'e> = [&'e [TypeArg]; 2];

impl<'a> Evaluator<'_, 'a> {
    fn step(&mut self, span: Span) -> Found<()> {
        take(&mut self.steps, 1, span)
    }

    fn variable(&mut self, name: &str) -> Option<&mut Constant> {
        self.calls.last_mut()?.variable(name)
    }

    fn declare(&mut self, name: &Str, value: Constant) {
        let own = self.calls.last_mut().expect("a function that runs");
        own.variables.push((name.clone(), value));
    }

    /// What the function that runs leaves open under that name.
    fn shown(&self, name: &str) -> Option<&Shown> {
        let open = &self.calls.last()?.open;
        open.iter().find(|(n, _)| **n == *name).map(|(_, x)| x)
    }

    /// The value of a constant or a number parameter, if `name` is one.
    fn constant(&self, name: &str, span: Span) -> Option<Known> {
        match self.shown(name) {
            Some(Shown::Number(n)) => Some(n.map(Constant::Number).ok_or(Unknown::Varies(span))),
            Some(Shown::Type(_)) | None => self.names.constant(name, span),
        }
    }

    /// Runs `code`, and forgets the variables that it declares.
    fn scoped<T>(&mut self, code: impl FnOnce(&mut Self) -> Found<T>) -> Found<T> {
        let depth = self.calls.last().map_or(0, |own| own.variables.len());
        let found = code(self);
        if let Some(own) = self.calls.last_mut() {
            own.variables.truncate(depth);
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
            spine.push((first, *op, right));
            first = left;
        }
        let mut value = self.chain(first)?;
        for (node, op, right) in spine.into_iter().rev() {
            let span = node.span;
            if let Some(name) = operator_function(op) {
                let kind = operator(op).expect("an operator of numbers");
                let right = self.value(right.lent())?;
                let Some(f) = self.operator(name, &value, Some(&right), span)? else {
                    value = applied(kind, &[value, right], span)?;
                    continue;
                };
                value = self.run_operator(node, f, value, Some(right))?;
                if name == COMPARE {
                    let zero = Constant::Number(Number::Int(0));
                    value = applied(kind, &[value, zero], span)?;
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
        // Where the value is, for a method that changes what it is called on.
        let mut root = first;
        while let ExprKind::Unary {
            op: UnaryOp::Deref,
            operand,
        } = &root.kind
        {
            root = operand;
        }
        let mut place = match &root.kind {
            ExprKind::Name(name) => Some((name.clone(), Vec::new())),
            _ => None,
        };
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
                ExprKind::Field { name, .. } => {
                    if let Some((_, path)) = &mut place {
                        path.push(Step::Field(name.clone()));
                    }
                    part(&own, name, link.span)
                }
                ExprKind::Index { index, .. } => {
                    let at = self.index(index)?;
                    if let Some((_, path)) = &mut place {
                        path.push(Step::Index(at as usize));
                    }
                    element(&own, at, index.span)
                }
                ExprKind::Call { callee, args } => {
                    let place = place.take();
                    self.method(link, callee, Given { value: own, place }, args)
                }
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
                let own = own.ok_or(Unknown::Wrong)?;
                take(&mut self.steps, own.len() / COPIED, expr.span)?;
                Constant::Array(Arc::new(own.to_vec()))
            }
            ExprKind::Unit => Constant::unit(),
            ExprKind::Constant(name) => match CONSTANTS.get(&**name) {
                Some(t) if t.is_named() => Constant::Content(name.clone()),
                Some(_) => return varies,
                None => return Err(Unknown::Wrong.into()),
            },
            ExprKind::Name(name) => {
                if let Some(value) = self.variable(name) {
                    return Ok(value.clone());
                }
                if self.calls.is_empty() {
                    return Ok(self.names.named(expr)?);
                }
                match self.constant(name, expr.span) {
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
            ExprKind::Struct { name, .. } if &**name == VEC || self.shown(name).is_some() => {
                return varies;
            }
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
                    let mut left_out = Vec::new();
                    for f in &s.fields {
                        if let Some(default) = &f.default
                            && !is_given(&values, &f.name)
                        {
                            left_out.push((&f.name, default));
                        }
                    }
                    if !left_out.is_empty() {
                        let open = self.open_of(s, values.iter().map(|(n, x)| (n, x)));
                        for (name, default) in left_out {
                            let value = self.default_value(default, &open)?;
                            values.push((name.clone(), value));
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
                if n * value.elements().max(1) as f64 > MAX_ELEMENTS as f64 {
                    return Err(Unknown::Fails(expr.span, Fault::Large).into());
                }
                take(&mut self.steps, n as usize / COPIED, expr.span)?;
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
                if let Some(name) = unary_function(*op)
                    && let Some(f) = self.operator(name, &value, None, expr.span)?
                {
                    return self.run_operator(expr, f, value, None);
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
                // The condition sees what the body declares.
                let is_over = |e: &mut Self| {
                    Ok(e.left_open(label.as_ref(), body)?.is_some() || e.test(condition)?)
                };
                while !self.scoped(is_over)? {}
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
        if self.shown(enumeration).is_some() {
            return Err(Unknown::Varies(expr.span).into()); // of the type it stands for
        }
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
        let owner = match &callee.kind {
            ExprKind::Variant { enumeration, .. } => Some(enumeration),
            ExprKind::Path(path) => path.owner.as_ref().map(|(owner, _)| owner),
            _ => None,
        };
        if owner.is_some_and(|owner| self.shown(owner).is_some()) {
            return varies; // `T::new()`, of the type that `T` stands for
        }
        let (name, written): (Str, Written) = match &callee.kind {
            ExprKind::Name(name) => (name.clone(), Written::default()),
            ExprKind::Variant {
                enumeration,
                variant,
            } => {
                if self.names.held(enumeration, variant).is_some() {
                    let values = self.values(args)?;
                    return self.variant(expr, enumeration, variant, values);
                }
                (member_path(enumeration, variant), Written::default())
            }
            ExprKind::Path(Path {
                owner: Some((owner, of_owner)),
                name,
                args: own,
            }) => {
                if self.names.held(owner, name).is_some() {
                    let values = self.values(args)?;
                    return self.variant(expr, owner, name, values);
                }
                (member_path(owner, name), [of_owner, own])
            }
            ExprKind::Path(path) => (path.name.clone(), [&[], &path.args]),
            _ => return varies,
        };
        let versions = self.names.functions(&name, callee.span, self.inside());
        if !versions.is_empty() {
            return self.run(expr, &versions, None, args, written);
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
    fn method(&mut self, expr: &Expr, callee: &Expr, receiver: Given, args: &[Expr]) -> Found {
        let ExprKind::Field { name, .. } = &callee.kind else {
            unreachable!("a method is called on something");
        };
        let versions = self.functions_of(&receiver.value, name, callee.span);
        if versions.is_empty() {
            return Err(Unknown::Varies(expr.span).into());
        }
        self.run(expr, &versions, Some(receiver), args, Written::default())
    }

    /// The function that runs.
    fn inside(&self) -> &str {
        self.calls.last().map_or("", |frame| &frame.function)
    }

    /// The functions `name` of the type of a value, the topmost version first.
    fn functions_of(&self, value: &Constant, name: &str, span: Span) -> Vec<&'a Function> {
        let owner = match value {
            Constant::Struct { name, .. } if !name.is_empty() => name,
            Constant::Variant { enumeration, .. } | Constant::Made { enumeration, .. } => {
                enumeration
            }
            Constant::Number(_) => "number",
            Constant::Bool(_) => "bool",
            Constant::Str(_) => "str",
            Constant::Array(_) => "Array",
            _ => return Vec::new(),
        };
        let path = member_path(owner, name);
        self.names.functions(&path, span, self.inside())
    }

    /// The operator of the program's that goes with these values (S45): the topmost of the
    /// left one's type that takes the right one, or else the other way around. Between
    /// numbers, there is none.
    fn operator(
        &self,
        name: &str,
        left: &Constant,
        right: Option<&Constant>,
        at: Span,
    ) -> Found<Option<&'a Function>> {
        let is_number = |x: &Constant| matches!(x, Constant::Number(_));
        if is_number(left) && right.is_none_or(is_number) {
            return Ok(None);
        }
        if !self.names.runs() {
            return Err(Unknown::Varies(at).into());
        }
        let on = |value: &Constant, is_right: bool| {
            let mut all = self.functions_of(value, name, at);
            all.retain(|f| f.is_operator && f.is_on_right() == is_right);
            all
        };
        let own = on(left, false);
        let takes_right = |f: &&&Function| {
            right.is_none_or(|right| f.params.get(1).is_some_and(|p| takes(f, p, right)))
        };
        if let Some(f) = own.iter().find(takes_right) {
            return Ok(Some(f));
        }
        let others = right.map_or(Vec::new(), |right| on(right, true));
        let found = others.into_iter().find(|f| takes(f, &f.params[0], left));
        match found {
            None if !own.is_empty() => Err(Unknown::Wrong.into()),
            found => Ok(found),
        }
    }

    /// Runs an operator's function.
    fn run_operator(
        &mut self,
        expr: &Expr,
        f: &'a Function,
        left: Constant,
        right: Option<Constant>,
    ) -> Found {
        let mut given = vec![Given::value(left)];
        given.extend(right.map(Given::value));
        self.run_with(expr, f, given, Written::default())
    }

    /// Runs the function that a call means, on `receiver`: the topmost of `versions` that
    /// takes its arguments (S52).
    fn run(
        &mut self,
        expr: &Expr,
        versions: &[&'a Function],
        receiver: Option<Given>,
        args: &[Expr],
        written: Written,
    ) -> Found {
        if self.calls.len() >= DEPTH {
            return Err(Unknown::Fails(expr.span, Fault::Endless).into());
        }
        let own = usize::from(receiver.is_some());
        let placed = |f: &&'a Function| Some((*f, places(f, own, args)?));
        let placed: Vec<(&Function, Vec<usize>)> = versions.iter().filter_map(placed).collect();
        // Each argument is worked out once, whatever takes it.
        let mut values = Vec::new();
        for (n, arg) in args.iter().enumerate() {
            let is_changed = placed.iter().any(|(f, at)| is_changed(&f.params[at[n]]));
            values.push(self.given(arg.given().lent(), is_changed)?);
        }
        let is_alone = placed.len() == 1;
        let mut fitting = placed.into_iter().filter(|(f, at)| {
            let mut both = at.iter().zip(&values);
            is_alone || both.all(|(&at, given)| takes(f, &f.params[at], &given.value))
        });
        let (f, at) = fitting.next().ok_or(Unknown::Wrong)?;
        let mut given = Vec::new();
        given.resize_with(f.params.len(), || None);
        if let Some(receiver) = receiver {
            *given.get_mut(0).ok_or(Unknown::Wrong)? = Some(receiver);
        }
        for (at, value) in at.into_iter().zip(values) {
            given[at] = Some(value);
        }
        self.run_with(expr, f, given, written)
    }

    /// What an argument gives. Where the function may change it, its place is worked out
    /// once, for the value and for what the function makes of it.
    fn given(&mut self, arg: &Expr, is_changed: bool) -> Found<Given> {
        if is_changed && let Some(place) = self.place(arg)? {
            self.variable(&place.0).ok_or(Unknown::Wrong)?;
            let value = self.stored(&place, arg.span)?.clone();
            let place = Some(place);
            return Ok(Given { value, place });
        }
        let value = self.value(arg)?;
        Ok(Given { value, place: None })
    }

    /// Runs the function `f` with the value of each parameter that is given one.
    fn run_with(
        &mut self,
        expr: &Expr,
        f: &'a Function,
        given: Vec<Option<Given>>,
        written: Written,
    ) -> Found {
        // Where to put what the function makes of its `&mut` parameters.
        let mut places = Vec::new();
        let mut values = Vec::new();
        for (p, given) in f.params.iter().zip(given) {
            let (value, place) = given.map(|g| (g.value, g.place)).unzip();
            if let Some(place) = place.flatten().filter(|_| is_changed(p)) {
                places.push((&p.name, place));
            }
            values.push(value);
        }
        let (value, variables) = self.ran(expr, f, values, written)?;
        for (name, place) in places {
            let own = variables.iter().rev().find(|(n, _)| n == name);
            let value = own.expect("a parameter").1.clone();
            self.variable(&place.0).ok_or(Unknown::Wrong)?;
            *self.stored(&place, expr.span)? = value;
        }
        Ok(value)
    }

    /// What the function `f` gives, and its parameters afterwards.
    fn ran(
        &mut self,
        expr: &Expr,
        f: &'a Function,
        given: Vec<Option<Constant>>,
        written: Written,
    ) -> Found<(Constant, Variables)> {
        if self.calls.len() >= DEPTH {
            return Err(Unknown::Fails(expr.span, Fault::Endless).into());
        }
        let mut open = self.written(f, written)?;
        let mut variables = Variables::new();
        let mut left_out = Vec::new();
        for (p, given) in f.params.iter().zip(given) {
            let Some(value) = given else {
                left_out.push(p);
                continue;
            };
            self.show(&p.ty, &value, &mut open);
            variables.push((p.name.clone(), value));
        }
        // Outside of functions, the call is what isn't constant.
        let is_first = self.calls.is_empty();
        let blamed = |why| match why {
            Unknown::Varies(at) | Unknown::Null(at) if is_first => {
                Unknown::Fails(expr.span, Fault::Varies(at))
            }
            Unknown::Fails(_, fault) if is_first => Unknown::Fails(expr.span, fault),
            why => why,
        };
        for p in left_out {
            let default = p.default.as_ref().ok_or(Unknown::Wrong)?;
            let value = self.default_value(default, &open);
            let value = value.map_err(|stop| match stop {
                Stop::Unknown(why) => blamed(why).into(),
                stop => stop,
            })?;
            variables.push((p.name.clone(), value));
        }
        self.calls.push(Frame {
            function: f.name.clone(),
            variables,
            open,
        });
        let found = self.block(&f.body);
        let variables = self.calls.pop().expect("the call").variables;
        let value = match found {
            Ok(value) | Err(Stop::Return(value)) => value,
            Err(Stop::Unknown(why)) => return Err(blamed(why).into()),
            Err(_) => return Err(Unknown::Wrong.into()),
        };
        Ok((value, variables))
    }

    /// The value of a default. It sees the program's constants and the numbers of what it
    /// is a default of, and nothing of the function around it (S27, S37).
    fn default_value(&mut self, default: &Expr, open: &Open) -> Found {
        // One may contain itself. The deepest call can still leave fields out.
        if self.calls.len() > DEPTH {
            return Err(Unknown::Fails(default.span, Fault::Endless).into());
        }
        self.calls.push(Frame {
            function: "".into(),
            variables: Variables::new(),
            open: open.clone(),
        });
        let value = self.value(default);
        self.calls.pop();
        value
    }

    // What type parameters stand for (S29).

    /// The type parameters of `f`, with the numbers that the call writes.
    fn written(&self, f: &Function, written: Written) -> Found<Open> {
        if f.generics.params.is_empty() {
            return Ok(Open::new());
        }
        // The list of an `impl` block only names those of its type.
        let owner = f.owner.as_ref().and_then(|name| self.names.structure(name));
        let of_owner = owner.map_or(&[][..], |s| &s.generics);
        let own = f.generics.own();
        let (outer, _) = f.generics.params.split_at(f.generics.outer);
        let mut open = Open::new();
        for (n, g) in outer.iter().enumerate() {
            open.push(unknown(&g.name, of_owner.get(n).unwrap_or(g)));
        }
        open.extend(own.iter().map(|g| unknown(&g.name, g)));
        let (of_outer, of_own) = open.split_at_mut(outer.len());
        for (open, args) in [of_outer, of_own].into_iter().zip(written) {
            for ((_, shown), arg) in open.iter_mut().zip(args) {
                if let Shown::Number(n) = shown {
                    *n = self.size(arg)?;
                }
            }
        }
        Ok(open)
    }

    /// The number that a type argument is, where it is known. In a type, a name is that of
    /// a constant or a number parameter, never of a variable (S21).
    fn size(&self, arg: &TypeArg) -> Found<Option<Number>> {
        match arg {
            TypeArg::Size(n) => Ok(Some(Number::Int(*n))),
            TypeArg::Type(t) => self.size_named(t),
            TypeArg::Length(length) => self.length(length),
        }
    }

    fn size_named(&self, t: &TypeExpr) -> Found<Option<Number>> {
        let known = plain_name(t).and_then(|name| self.constant(name, t.span));
        Ok(match known.transpose()? {
            Some(Constant::Number(n)) => Some(n),
            _ => None,
        })
    }

    fn length(&self, length: &Length) -> Found<Option<Number>> {
        let (first, rest) = match length {
            Length::Number(n) => return Ok(Some(Number::Int(*n))),
            Length::Name(t) => return self.size_named(t),
            Length::Chain(first, rest) => (first, rest),
        };
        let Some(mut value) = self.length(first)? else {
            return Ok(None);
        };
        for (op, right) in rest {
            let Some(right) = self.length(right)? else {
                return Ok(None);
            };
            let kind = operator(*op).expect("an operator of numbers");
            let args = [Constant::Number(value), Constant::Number(right)];
            let Ok(Constant::Number(n)) = applied(kind, &args, Span::default()) else {
                return Ok(None);
            };
            value = n;
        }
        Ok(Some(value))
    }

    /// The type parameters of a struct, by the values that it holds.
    fn open_of<'v>(
        &self,
        s: &Struct,
        values: impl Iterator<Item = (&'v Str, &'v Constant)>,
    ) -> Open {
        let mut open: Open = s.generics.iter().map(|g| unknown(&g.name, g)).collect();
        if !open.is_empty() {
            for (name, value) in values {
                if let Some(f) = s.fields.iter().find(|f| f.name == *name) {
                    self.show(&f.ty, value, &mut open);
                }
            }
        }
        open
    }

    /// Finds what `ty` leaves open, as in `&Array<T, N>`, from a value of that type. What is
    /// known already stays.
    fn show(&self, ty: &TypeExpr, value: &Constant, open: &mut Open) {
        if open.is_empty() {
            return;
        }
        let (name, args) = match (&ty.kind, value) {
            (TypeKind::Ref { inner, .. }, _) => return self.show(inner, value, open),
            (TypeKind::Tuple(parts), Constant::Struct { fields, .. }) => {
                for (part, (_, value)) in parts.iter().zip(fields.iter()) {
                    self.show(part, value, open);
                }
                return;
            }
            (TypeKind::Named { name, args }, _) => (name, args),
            _ => return,
        };
        if args.is_empty() {
            if let Some(Shown::Type(t @ None)) = of(open, name) {
                *t = Some(value.clone());
            }
            return;
        }
        // What the arguments are, from the parts of the value.
        let args_shown: Open = match value {
            Constant::Array(elements) if &**name == "Array" => {
                let length = Number::Int(elements.len() as i128);
                vec![
                    ("".into(), Shown::Type(elements.first().cloned())),
                    ("".into(), Shown::Number(Some(length))),
                ]
            }
            Constant::Struct { name: own, fields } if own == name => {
                let Some(s) = self.names.structure(name) else {
                    return;
                };
                self.open_of(s, fields.iter().map(|(n, x)| (n, x)))
            }
            Constant::Made {
                enumeration,
                variant,
                values,
            } if enumeration == name => {
                let Some(s) = self.names.structure(name) else {
                    return;
                };
                let names: Vec<Str> = (0..values.len()).map(|n| value_field(variant, n)).collect();
                self.open_of(s, names.iter().zip(values.iter()))
            }
            _ => return,
        };
        for (arg, (_, shown)) in args.iter().zip(args_shown) {
            let TypeArg::Type(t) = arg else {
                continue; // `N + 1` doesn't say what `N` is
            };
            match shown {
                Shown::Type(Some(value)) => self.show(t, &value, open),
                Shown::Number(Some(length)) => {
                    let own = plain_name(t).and_then(|name| of(open, name));
                    if let Some(Shown::Number(n @ None)) = own {
                        *n = Some(length);
                    }
                }
                _ => {}
            }
        }
    }

    // Statements.

    fn block(&mut self, block: &Block) -> Found {
        self.scoped(|e| e.open_block(block))
    }

    /// Runs a block, and keeps the variables that it declares.
    fn open_block(&mut self, block: &Block) -> Found {
        for stmt in &block.statements {
            self.statement(stmt)?;
        }
        match &block.tail {
            Some(tail) => self.value(tail),
            None => Ok(Constant::unit()),
        }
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
                let at = self.place(target)?.ok_or(Unknown::Varies(target.span))?;
                if let Some(name) = assign_function(*op) {
                    let current = self.stored(&at, target.span)?.clone();
                    if let Some(f) = self.operator(name, &current, Some(&value), stmt.span)? {
                        let made = self.run_operator(right, f, current, Some(value))?;
                        *self.stored(&at, target.span)? = made;
                        return Ok(());
                    }
                }
                let place = self.stored(&at, target.span)?;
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
                    let at = self.place(place)?.ok_or(Unknown::Varies(place.span))?;
                    *self.stored(&at, place.span)? = part.clone();
                }
                Target::Parts(_, targets) => self.assign_parts(targets, part)?,
            }
        }
        Ok(())
    }

    /// What is at a place.
    fn stored(&mut self, (root, path): &Place, span: Span) -> Found<&mut Constant> {
        let own = self.calls.last_mut().and_then(|own| own.variable(root));
        inside(
            own.ok_or(Unknown::Varies(span))?,
            path,
            span,
            &mut self.steps,
        )
    }

    /// The place that `expr` names, its indices worked out from left to right. `None` for a
    /// temporary value, of which nothing has run yet.
    fn place(&mut self, expr: &Expr) -> Found<Option<Place>> {
        let mut links = Vec::new();
        let mut node = expr;
        let root = loop {
            node = match &node.kind {
                ExprKind::Name(name) => break name.clone(),
                ExprKind::Field { target, .. } | ExprKind::Index { target, .. } => {
                    links.push(node);
                    target
                }
                ExprKind::Unary {
                    op: UnaryOp::Deref,
                    operand,
                } => operand,
                _ => return Ok(None),
            }
        };
        let mut path = Vec::new();
        for link in links.into_iter().rev() {
            path.push(match &link.kind {
                ExprKind::Field { name, .. } => Step::Field(name.clone()),
                ExprKind::Index { index, .. } => {
                    let at = self.index(index)?;
                    if at.trunc() < 0.0 {
                        return Err(Unknown::Fails(index.span, Fault::Index).into());
                    }
                    Step::Index(at as usize)
                }
                _ => unreachable!("a link"),
            });
        }
        Ok(Some((root, path)))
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
                let constant = self.constant(text, name.span);
                if let Some(known) = constant.filter(|_| !is_let && !mutable) {
                    return Ok(
                        applied(OpKind::Equal, &[known?, value.clone()], pattern.span)?
                            == Constant::Bool(true),
                    );
                }
                named.push((text.clone(), value.clone()));
                return Ok(true);
            }
            (PatternKind::Variant { enumeration, .. }, _) if self.shown(enumeration).is_some() => {
                return Err(Unknown::Varies(pattern.span).into());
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
        self.scoped(|e| e.left_open(label, body))
    }

    /// [`Self::left`], and keeps the variables that the body declares.
    fn left_open(&mut self, label: Option<&Label>, body: &Block) -> Found<Option<Constant>> {
        self.step(body.span)?;
        let is_own = |name: &Option<Str>| {
            name.is_none() || label.is_some_and(|l| Some(&l.name) == name.as_ref())
        };
        match self.open_block(body) {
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
                value
                    if let versions = self.functions_of(&value, NEXT, node.iterable.span)
                        && let alone = versions.iter().find(|f| f.params.len() == 1)
                        && let Some(f) = alone.or(versions.first()) =>
                {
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
            let (found, variables) = self.ran(at, next, vec![Some(value)], Written::default())?;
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

/// Takes `n` steps of those left.
fn take(steps: &mut u32, n: usize, span: Span) -> Found<()> {
    let left = u32::try_from(n).ok().and_then(|n| steps.checked_sub(n));
    *steps = left.ok_or(Unknown::Fails(span, Fault::Endless))?;
    Ok(())
}

/// The part of `value` that `path` leads to. What else has the arrays on the way keeps
/// them as they are, so they are copied, which takes some of the `steps` left.
fn inside<'c>(
    value: &'c mut Constant,
    path: &[Step],
    span: Span,
    steps: &mut u32,
) -> Found<&'c mut Constant> {
    let mut own = value;
    for step in path {
        own = match (step, own) {
            (Step::Field(name), Constant::Struct { fields, .. }) => {
                let mut fields = Arc::make_mut(fields).iter_mut();
                let own = fields.find(|(n, _)| n == name);
                own.map(|(_, x)| x).ok_or(Unknown::Wrong)?
            }
            (Step::Index(n), Constant::Array(elements)) => {
                if Arc::strong_count(elements) > 1 {
                    take(steps, elements.len() / COPIED, span)?;
                }
                let own = Arc::make_mut(elements).get_mut(*n);
                own.ok_or(Unknown::Fails(span, Fault::Index))?
            }
            _ => return Err(Unknown::Varies(span).into()),
        };
    }
    Ok(own)
}

/// The parameters of `f`, after the first `own`, that arguments are for. `None` if it
/// doesn't take them.
fn places(f: &Function, own: usize, args: &[Expr]) -> Option<Vec<usize>> {
    let mut at = Vec::new();
    for (n, arg) in args.iter().enumerate() {
        let place = match arg.parameter() {
            Some(name) => f.params.iter().position(|p| p.name == *name)?,
            None => n + own,
        };
        if !(own..f.params.len()).contains(&place) || at.contains(&place) {
            return None;
        }
        at.push(place);
    }
    let mut left = f.params.iter().enumerate().skip(own);
    let is_whole = left.all(|(n, p)| p.default.is_some() || at.contains(&n));
    is_whole.then_some(at)
}

/// Whether the parameter `p` of `f` can be given a value, as far as its type says: the
/// checker tells the rest.
fn takes(f: &Function, p: &Param, value: &Constant) -> bool {
    let t = match &p.ty.kind {
        TypeKind::Ref { inner, .. } => inner,
        _ => &p.ty,
    };
    let (TypeKind::Named { name, .. }, value) = (&t.kind, value) else {
        let is_tuple = matches!(value, Constant::Struct { name, .. } if name.is_empty());
        return is_tuple == matches!(t.kind, TypeKind::Tuple(_));
    };
    let own = match value {
        Constant::Number(_) => "number",
        Constant::Bool(_) => "bool",
        Constant::Str(_) => "str",
        Constant::Array(_) => "Array",
        Constant::Struct { name, .. } => name,
        Constant::Variant { enumeration, .. } | Constant::Made { enumeration, .. } => enumeration,
        Constant::Content(_) => return !matches!(&**name, "number" | "bool" | "str" | "Array"),
    };
    f.generics.params.iter().any(|g| g.name == *name) || **name == *own
}

/// Whether a function may change what it is given for `p`.
fn is_changed(p: &Param) -> bool {
    matches!(p.ty.kind, TypeKind::Ref { mutable: true, .. })
}

/// A type parameter of which nothing is known yet. `declared` says whether it is a number.
fn unknown(name: &Str, declared: &Generic) -> (Str, Shown) {
    let shown = if declared.is_const {
        Shown::Number(None)
    } else {
        Shown::Type(None)
    };
    (name.clone(), shown)
}

fn of<'o>(open: &'o mut Open, name: &str) -> Option<&'o mut Shown> {
    open.iter_mut().find(|(n, _)| **n == *name).map(|(_, x)| x)
}

/// The name that a type is, without arguments.
fn plain_name(t: &TypeExpr) -> Option<&Str> {
    match &t.kind {
        TypeKind::Named { name, args } if args.is_empty() => Some(name),
        _ => None,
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
