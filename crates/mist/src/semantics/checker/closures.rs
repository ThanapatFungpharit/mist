//! Functions given to functions: closures, and functions by name (SEMANTICS.md S32).
//!
//! What is given is part of the type of its parameter, so that a function is an
//! instance of its own for each one, as for a type argument (S29). A closure
//! becomes a function too. The variables around it that it uses, its captures, are
//! passed to it by reference, through every function on the way.

use indexmap::IndexMap;

use super::calls::Borrow;
use super::generics::Arguments;
use super::places::Place;
use super::{Checker, Context, Enclosing, a};
use crate::semantics::analysis::{
    Binding, BindingId, BindingKind, COPY, Captures, ClosureInfo, FunctionSig, NUMBER, Resolved,
};
use crate::semantics::types::Type;
use crate::source::Span;
use crate::syntax::ast::{
    Closure, Expr, ExprKind, Generic, Param, TypeExpr, TypeKind, member_path,
};
use crate::syntax::tokens::Str;

/// What a parameter that is a function takes and gives, as far as it is known.
pub(super) struct Expected {
    params: Vec<Option<Type>>,
    result: Option<Type>,
}

impl<'a> Checker<'a> {
    // Arguments.

    /// An argument for a parameter declared as `declared`, a `func` type of the
    /// generic function `name`. Its type names the function that is given.
    pub(super) fn function_argument(
        &mut self,
        arg: &'a Expr,
        (name, declared): (&Str, &TypeExpr),
        generics: &[Generic],
        found: &Arguments,
        borrows: &mut Vec<Borrow>,
    ) -> Type {
        let TypeKind::Function { params, result, .. } = &declared.kind else {
            unreachable!("the type of a function");
        };
        let settled = |c: &mut Self, t| c.settled(name, t, generics, found, arg.span);
        let expected = Expected {
            params: params.iter().map(|t| settled(self, t)).collect(),
            result: match result {
                Some(t) => settled(self, t),
                None => Some(Type::Unit),
            },
        };
        let t = match &arg.kind {
            ExprKind::Closure(c) => self.closure(arg, c, Some(&expected)),
            _ => self.named_function(arg, &expected),
        };
        if let Type::Closure(given) = &t {
            for (id, mutable) in self.captured_here(given) {
                borrows.push(Borrow {
                    place: Place::whole(id),
                    mutable,
                    span: arg.span,
                    is_capture: true,
                });
            }
        }
        self.record(arg.id, t)
    }

    /// What `function`, given in this body, uses of the variables that can be named
    /// here.
    fn captured_here(&self, function: &str) -> Captures {
        let info = self.result.closures.values().find(|c| *c.name == *function);
        info.map(|c| c.uses.clone()).unwrap_or_default()
    }

    /// A function given by its name, or the parameter of this one that is a function.
    fn named_function(&mut self, arg: &'a Expr, expected: &Expected) -> Type {
        let name = match &arg.kind {
            ExprKind::Name(name) => {
                if let Some(id) = self.lookup(name) {
                    let t = self.result.binding(id).ty.clone();
                    let Type::Closure(given) = &t else {
                        return self.not_a_function(arg);
                    };
                    self.result.names.insert(arg.id, Resolved::Binding(id));
                    let given = given.clone();
                    return self.fitting(&given, expected, arg.span);
                }
                let names = &self.program.files[self.file];
                if let Some(full) = names.inner(name, arg.span.start) {
                    full.clone()
                } else if names.functions.contains(name) {
                    names.full(name)
                } else {
                    name.clone()
                }
            }
            ExprKind::Variant {
                enumeration,
                variant,
            } => member_path(enumeration, variant),
            _ => return self.not_a_function(arg),
        };
        let is_special = matches!(&*name, "print" | COPY | NUMBER);
        let is_hidden = match &arg.kind {
            ExprKind::Variant { enumeration, .. } => self.is_hidden_type(enumeration),
            _ => self.is_hidden_function(&name),
        };
        if self.generic.functions.contains_key(&name) && !is_hidden || is_special {
            let given: Vec<String> = (0..expected.params.len())
                .map(|n| format!("x{n}"))
                .collect();
            let given = given.join(", ");
            let message = format!(
                "'{name}' is no function of one type: give a closure that calls it, such as \
                 '|{given}| {name}({given})'"
            );
            self.error("S32", message, arg.span);
            return Type::Error;
        }
        if self.result.signature(&name).is_none() || is_hidden {
            return self.not_a_function(arg);
        }
        self.result
            .names
            .insert(arg.id, Resolved::Function(name.clone()));
        self.fitting(&name, expected, arg.span)
    }

    /// Reports an argument that is no function.
    fn not_a_function(&mut self, arg: &'a Expr) -> Type {
        let errors = self.result.errors.len();
        let t = self.value(arg);
        if self.result.errors.len() == errors && !t.is_lenient() {
            let message = format!(
                "expected a function, such as the closure '|x| …' or the name of one, found {}",
                a(&t)
            );
            self.error("S32", message, arg.span);
        }
        Type::Error
    }

    /// The type of the function `name`, if it takes and gives what is expected.
    fn fitting(&mut self, name: &Str, expected: &Expected, span: Span) -> Type {
        let sig = self.result.signature(name).expect("a function").clone();
        let shown = shown(name);
        if sig.params.len() != expected.params.len() {
            self.wrong_count(&shown, sig.params.len(), expected.params.len(), span);
            return Type::Error;
        }
        let params = sig.params.iter().zip(&expected.params);
        let params = params.map(|((_, t), wanted)| ("takes", t, wanted));
        let result = [("returns", &sig.returns, &expected.result)];
        for (what, t, wanted) in params.chain(result) {
            let Some(wanted) = wanted else {
                continue;
            };
            if t.is_lenient() || wanted.is_lenient() {
                return Type::Error; // already reported
            }
            if t != wanted {
                let message = format!("{shown} {what} {}, not {}", a(t), a(wanted));
                self.error("S32", message, span);
                return Type::Error;
            }
        }
        Type::Closure(name.clone())
    }

    fn wrong_count(&mut self, what: &str, takes: usize, given: usize, span: Span) {
        let message = format!("{what} takes {takes} argument(s), but is called with {given}");
        self.error("S32", message, span);
    }

    // Closures.

    /// A closure where nothing takes one.
    pub(super) fn loose_closure(&mut self, expr: &'a Expr, c: &'a Closure) -> Type {
        let message = "a closure can only be given to a function, for a parameter of a 'func' type";
        self.error("S32", message, expr.span);
        self.closure(expr, c, None);
        Type::Error
    }

    /// A closure, whose body becomes that of a function. `expected` is `None` if it is
    /// at a wrong place, which is reported.
    pub(super) fn closure(
        &mut self,
        expr: &'a Expr,
        c: &'a Closure,
        expected: Option<&Expected>,
    ) -> Type {
        let errors = self.result.errors.len();
        let params = self.closure_params(expr, &c.params, expected);
        let wanted = expected.and_then(|e| e.result.clone());
        let written = (c.result.as_ref()).map(|t| (self.resolve_type(t, false), t.span));
        if let (Some((t, span)), Some(wanted)) = (&written, &wanted) {
            self.expect("S32", t, wanted, *span);
        }
        let known = match (written, expected) {
            (Some((t, _)), _) => Some(t),
            (None, None) => Some(Type::Error),
            (None, Some(_)) => wanted,
        };

        let name = self.closure_name(expr);
        let context = Context {
            function: Some(Enclosing {
                name: name.clone(),
                returns: known.clone().unwrap_or(Type::Error),
            }),
            has_open_result: known.is_none(),
            // The function it is given to may call it in the loops around.
            iterated: self.ctx.iterated.clone(),
            method_depth: self.ctx.method_depth,
            is_unused: self.ctx.is_unused,
            ..Context::default()
        };
        let outer = std::mem::replace(&mut self.ctx, context);
        self.scopes.push(Default::default());
        let mut declared = Vec::new();
        for (p, t) in c.params.iter().zip(&params) {
            declared.push(self.declare(
                p.id,
                Binding {
                    name: p.name.clone(),
                    ty: t.clone(),
                    kind: BindingKind::Param,
                    mutable: false,
                    declared_without_value: false,
                    node: p.id,
                    span: p.span,
                },
            ));
        }
        self.hint.clone_from(&known);
        let body = self.value(&c.body);
        self.scopes.pop();
        let returns = match known {
            Some(returns) => {
                self.expect_with("S32", &body, &returns, c.body.span, || {
                    let drop = if returns == Type::Unit {
                        "; to drop it, write '{ …; }'"
                    } else {
                        ""
                    };
                    format!(
                        "the closure should give {}, not {}{drop}",
                        a(&returns),
                        a(&body)
                    )
                });
                returns
            }
            None if body == Type::Null => {
                let message = "cannot infer a type from 'null'; write the closure's result, as in \
                               '|| -> Unit { null }'";
                self.error("S19", message, c.body.span);
                Type::Error
            }
            None if body == Type::Never => Type::Unit,
            None => body,
        };

        let has_error = self.result.errors.len() > errors;
        let sig = FunctionSig {
            name: name.clone(),
            params: (c.params.iter().map(|p| p.name.clone()).zip(params)).collect(),
            defaults: Vec::new(),
            returns: returns.clone(),
            node: Some(expr.id),
            origin: None,
        };
        self.result.functions.insert(name.clone(), sig);
        self.call_graph
            .insert(name.clone(), std::mem::take(&mut self.ctx.calls));
        let uses = std::mem::take(&mut self.ctx.captures);
        self.leave_body(name.clone());
        self.ctx = outer;
        // What it uses of the bodies further out, the one around it uses too.
        for (&id, &mutable) in &uses {
            self.capture(id, mutable);
        }
        let info = ClosureInfo {
            name: name.clone(),
            span: expr.span,
            params: declared,
            uses,
        };
        self.result.closures.insert(expr.id, info);
        if has_error || returns.is_lenient() {
            return Type::Error;
        }
        Type::Closure(name)
    }

    /// The types of a closure's parameters: those written, or else expected.
    fn closure_params(
        &mut self,
        expr: &Expr,
        params: &[Param],
        expected: Option<&Expected>,
    ) -> Vec<Type> {
        if let Some(expected) = expected
            && expected.params.len() != params.len()
        {
            let (takes, given) = (params.len(), expected.params.len());
            self.wrong_count("the closure", takes, given, expr.span);
        }
        let mut types = Vec::new();
        for (n, p) in params.iter().enumerate() {
            if params[..n].iter().any(|other| other.name == p.name) {
                let message = format!("parameter '{}' is declared twice", p.name);
                self.error("S1", message, p.span);
            }
            let wanted = expected.map(|e| e.params.get(n));
            let is_inferred = matches!(p.ty.kind, TypeKind::Inferred);
            types.push(match wanted {
                Some(Some(Some(wanted))) if is_inferred => wanted.clone(),
                Some(Some(None)) if is_inferred => {
                    let message = format!(
                        "nothing here says what '{0}' is: write its type, as in '|{0}: number|'",
                        p.name
                    );
                    self.error("S32", message, p.span);
                    Type::Error
                }
                _ if is_inferred => Type::Error,
                wanted => {
                    let t = self.resolve_type(&p.ty, true);
                    if let Some(Some(Some(wanted))) = wanted {
                        self.expect("S32", &t, wanted, p.ty.span);
                    }
                    t
                }
            });
        }
        types
    }

    /// Where it is written, and its node where that isn't enough: in an instance of a
    /// generic function, or in a module.
    fn closure_name(&self, expr: &Expr) -> Str {
        if self.env.instance.is_some() || expr.span.file > 0 {
            return format!("closure@{}#{}", expr.span, expr.id.0).into();
        }
        format!("closure@{}", expr.span).into()
    }

    // Captures.

    /// Notes that the body being checked uses the variable `id`, and may change it if
    /// `mutable`. One of a body further out is captured.
    pub(super) fn capture(&mut self, id: BindingId, mutable: bool) {
        let Some(owner) = self.owners.get(&id) else {
            return; // seen everywhere, such as a constant
        };
        let is_own = match &self.ctx.function {
            Some(f) => f.name == *owner,
            None => owner.is_empty(),
        };
        // What is given for a parameter that is a function has no value.
        if !is_own && !matches!(self.result.binding(id).ty, Type::Closure(_)) {
            *self.ctx.captures.entry(id).or_default() |= mutable;
        }
    }

    /// Notes that the body may change the place `expr`.
    pub(super) fn capture_written(&mut self, expr: &Expr) {
        if let Some(place) = self.borrowed_place(expr) {
            self.capture(place.root, true);
        }
    }

    /// Gives every function the captures of those it calls, but for its own
    /// variables: it passes them on.
    pub(super) fn pass_captures(&mut self) {
        let mut all: IndexMap<Str, Captures> = IndexMap::new();
        for c in self.result.closures.values() {
            all.insert(c.name.clone(), c.uses.clone());
        }
        // Outside of closures, only constants are of another body (S21).
        for (name, body) in &self.unit_bodies {
            if !name.is_empty() && !body.captures.is_empty() {
                all.entry(name.clone()).or_default().extend(&body.captures);
            }
        }
        let mut changed = !all.is_empty();
        while changed {
            changed = false;
            for (caller, calls) in &self.call_graph {
                let passed = calls.iter().filter_map(|callee| all.get(callee));
                let passed: Vec<(BindingId, bool)> = (passed.flatten())
                    .filter(|(id, _)| self.owners.get(*id) != Some(caller))
                    .map(|(id, mutable)| (*id, *mutable))
                    .collect();
                if passed.is_empty() {
                    continue;
                }
                let own = all.entry(caller.clone()).or_default();
                for (id, mutable) in passed {
                    let is_new = !own.contains_key(&id);
                    let known = own.entry(id).or_default();
                    changed |= is_new || mutable && !*known;
                    *known |= mutable;
                }
            }
        }
        self.result.captures = all;
    }
}

/// How to call the function `name` in a message.
pub(super) fn shown(name: &str) -> String {
    match name.strip_prefix("closure@") {
        Some(place) => {
            let place = place.split('#').next().unwrap_or(place);
            format!("the closure at {place}")
        }
        None => format!("'{name}'"),
    }
}
