//! Functions given to functions: closures, and functions by name (SEMANTICS.md S32).
//!
//! What is given is part of the type of its parameter, so that a function is an
//! instance of its own for each one, as for a type argument (S29). A closure
//! becomes a function too. The variables around it that it uses, its captures, are
//! passed to it by reference, through every function on the way.

use indexmap::{IndexMap, IndexSet};

use super::calls::{Borrow, Site};
use super::generics::Arguments;
use super::overloads::Target;
use super::places::Place;
use super::{Checker, Context, Enclosing, a};
use crate::semantics::analysis::{
    Binding, BindingId, BindingKind, COPY, Captures, ClosureInfo, FunctionSig, NUMBER, Obtained,
    Resolved, Returned,
};
use crate::semantics::types::Type;
use crate::source::Span;
use crate::syntax::ast::{
    Closure, Expr, ExprKind, Function, Generic, Item, NOTHING, NodeId, Param, TypeExpr, TypeKind,
    member_path, shown_name,
};
use crate::syntax::tokens::Str;

/// What a function that is given or kept takes and gives, as far as it is known.
#[derive(Default)]
pub(super) struct Expected {
    /// `None` if nothing says how many it takes.
    params: Option<Vec<Option<Type>>>,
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
            params: Some(params.iter().map(|t| settled(self, t)).collect()),
            result: match result {
                Some(t) => settled(self, t),
                None => Some(Type::Unit),
            },
        };
        let t = self.function_value(arg, &expected);
        if let Type::Closure(given) = &t {
            self.lend_captures(given, arg.span, borrows);
        }
        t
    }

    /// A function used as one, which should be as `expected`: a closure, or a name.
    fn function_value(&mut self, expr: &'a Expr, expected: &Expected) -> Type {
        let t = match &expr.kind {
            ExprKind::Closure(c) => self.closure(expr, c, Some(expected)),
            _ => self.named_function(expr, expected),
        };
        self.record(expr.id, t)
    }

    /// What the function `given` uses of the variables here counts as borrowed by the
    /// call that it takes part in.
    pub(super) fn lend_captures(&self, given: &str, span: Span, borrows: &mut Vec<Borrow>) {
        for (id, mutable) in self.captured_here(given) {
            borrows.push(Borrow {
                place: Place::whole(id),
                mutable,
                span,
                is_capture: true,
            });
        }
    }

    // Variables that hold functions (S47).

    /// The type of the function `value`, which a `let` keeps, if it is one. `declared` is
    /// the type written for it.
    pub(super) fn kept_function(
        &mut self,
        declared: Option<&TypeExpr>,
        value: Option<&'a Expr>,
        (mutable, span): (bool, Span),
    ) -> Option<Type> {
        let expected = match declared.map(|t| &t.kind) {
            Some(TypeKind::Function { params, result, .. }) => Expected {
                params: Some(
                    (params.iter())
                        .map(|t| Some(self.resolve_type(t, true)))
                        .collect(),
                ),
                result: Some(match result {
                    Some(t) => self.resolve_type(t, false),
                    None => Type::Unit,
                }),
            },
            None if value.is_some_and(|v| self.is_function(v)) => Expected::default(),
            _ => return None,
        };
        let Some(value) = value else {
            let message =
                "a variable that holds a function always holds the same one: give it here";
            self.error("S47", message, span);
            return Some(Type::Error);
        };
        let t = self.function_value(value, &expected);
        self.never_mutable(mutable, span);
        Some(t)
    }

    /// A variable that holds a function isn't `let mut`.
    pub(super) fn never_mutable(&mut self, mutable: bool, span: Span) {
        if mutable {
            let message =
                "a variable that holds a function always holds the same one: leave out 'mut'";
            self.error("S47", message, span);
        }
    }

    // Functions as results (S48).

    /// The type of what `f` gives, a function declared as `t`. Which one that is, its body
    /// says.
    pub(super) fn returned_type(&mut self, item: &Item, f: &Function, t: &TypeExpr) -> Type {
        let TypeKind::Function { params, result, .. } = &t.kind else {
            unreachable!("the type of a function");
        };
        let name: Str = format!("result@{}", f.name).into();
        let params = (params.iter().enumerate())
            .map(|(n, t)| (format!("x{n}").into(), self.resolve_type(t, true)))
            .collect();
        let sig = FunctionSig {
            name: name.clone(),
            params,
            defaults: Vec::new(),
            returns: match result {
                Some(t) => self.resolve_type(t, false),
                None => Type::Unit,
            },
            node: Some(item.id),
            origin: None,
        };
        let returned = Returned {
            of: f.name.clone(),
            sig,
            function: None,
            carried: Vec::new(),
        };
        self.result.returned.entry(name.clone()).or_insert(returned);
        Type::Closure(name)
    }

    /// `expr`, given by a function that gives the function `result`.
    pub(super) fn returned_function(&mut self, expr: &'a Expr, result: Str) -> Type {
        let sig = &self.result.returned[&result].sig;
        let expected = Expected {
            params: Some(sig.params.iter().map(|(_, t)| Some(t.clone())).collect()),
            result: Some(sig.returns.clone()),
        };
        let Type::Closure(given) = self.function_value(expr, &expected) else {
            return Type::Error;
        };
        let returned = &mut self.result.returned[&result];
        let known = returned.function.get_or_insert_with(|| given.clone());
        if *known != given {
            let message = format!(
                "'{}' gives another function elsewhere: which one is called is known when the \
                 program is compiled, so put the choice in the closure",
                returned.of
            );
            self.error("S48", message, expr.span);
            return Type::Error;
        }
        Type::Closure(result)
    }

    /// The type of the call `site`, whose function gives `returns`: the function that a
    /// call gives is one of its own.
    pub(super) fn obtained(&mut self, site: Site, returns: &Type, borrows: &[Borrow]) -> Type {
        let Type::Closure(from) = returns else {
            return returns.clone();
        };
        let mut uses = Captures::new();
        for b in borrows.iter().filter(|b| b.is_capture) {
            *uses.entry(b.place.root).or_default() |= b.mutable;
        }
        let name = self.closure_name(site.span, site.id);
        let mut sig = self.result.returned[from].sig.clone();
        sig.name = name.clone();
        let obtained = Obtained {
            sig,
            from: from.clone(),
            call: site.id,
            caller: (self.ctx.function.as_ref()).map_or_else(|| "".into(), |f| f.name.clone()),
            uses,
            variables: IndexMap::new(),
        };
        self.result.obtained.insert(name.clone(), obtained);
        Type::Closure(name)
    }

    /// Finds the function that each function which gives one does. Whether all are known.
    pub(super) fn trace_results(&mut self) -> bool {
        let mut lost = Vec::new();
        for (name, first) in &self.result.returned {
            let mut seen = IndexSet::from([name]);
            let mut function = first.function.as_ref();
            while let Some(o) = function.and_then(|f| self.result.obtained.get(f)) {
                if !seen.insert(&o.from) {
                    function = None;
                    break;
                }
                function = self.result.returned[&o.from].function.as_ref();
            }
            if function.is_none() {
                lost.push((first.of.clone(), first.sig.node));
            }
        }
        // It may have an error that says more.
        if self.result.errors.is_empty() {
            for (name, node) in &lost {
                let span = self.body_span(node.expect("a function of the program"));
                let message = format!("'{name}' never comes to a function that it gives");
                self.error("S48", message, span);
            }
        }
        for (name, o) in &self.result.obtained {
            if let Some(function) = &self.result.returned[&o.from].function {
                let runs = IndexSet::from([function.clone()]);
                self.call_graph.insert(name.clone(), runs);
            }
        }
        lost.is_empty()
    }

    /// Gives the function `name`, which a call gave, what the one that it is captures: the
    /// variables of the function called are held by its caller. Whether any is new.
    fn obtain_captures(&mut self, name: &Str, all: &mut IndexMap<Str, Captures>) -> bool {
        let o = &self.result.obtained[name];
        let returned = &self.result.returned[&o.from];
        let function = returned.function.as_ref().expect("a function returned");
        let (of, caller, call) = (returned.of.clone(), o.caller.clone(), o.call);
        let mut changed = false;
        for (id, mutable) in all.get(function).cloned().unwrap_or_default() {
            let mut here = id;
            if self.owners.get(&id) == Some(&of) {
                let known = self.result.obtained[name].variables.get(&id).copied();
                here = known.unwrap_or_else(|| {
                    let held = Binding {
                        kind: BindingKind::Let,
                        mutable: true,
                        node: call,
                        ..self.result.binding(id).clone()
                    };
                    let held = self.bind(held);
                    self.owners.insert(held, caller.clone());
                    self.result.obtained[name].variables.insert(id, held);
                    held
                });
            }
            let own = all.entry(name.clone()).or_default();
            let is_new = !own.contains_key(&here);
            let known = own.entry(here).or_default();
            changed |= is_new || mutable && !*known;
            *known |= mutable;
        }
        changed
    }

    /// Finds the variables whose values each function that gives a function gives with it.
    fn carry(&mut self, all: &IndexMap<Str, Captures>) {
        let mut errors = Vec::new();
        for returned in self.result.returned.values_mut() {
            let function = returned.function.as_ref().expect("a function returned");
            let captures = all.get(function).into_iter().flat_map(|c| c.keys());
            returned.carried = captures
                .filter(|id| self.owners.get(*id) == Some(&returned.of))
                .copied()
                .collect();
            for id in &returned.carried {
                let binding = &self.result.bindings[id.0];
                if matches!(binding.ty, Type::Ref { .. }) {
                    let message = format!(
                        "the function that '{}' gives uses '{1}', a reference that ends with the \
                         call: let it use a copy, as after 'let own = copy({1});'",
                        returned.of, binding.name
                    );
                    errors.push((message, binding.span));
                }
            }
        }
        for (message, span) in errors {
            self.error("S48", message, span);
        }
    }

    /// Whether `expr` can only be a function: a closure, or the name of one.
    pub(super) fn is_function(&self, expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Closure(_) => return true,
            ExprKind::Name(name) => {
                if let Some(id) = self.lookup(name) {
                    return matches!(self.result.binding(id).ty, Type::Closure(_));
                }
            }
            ExprKind::Variant { enumeration, .. } if self.is_hidden_type(enumeration) => {
                return false;
            }
            ExprKind::Variant { .. } => {}
            _ => return false,
        }
        let name = self.function_name(expr, None).expect("a name");
        let is_declared =
            self.result.signature(&name).is_some() || self.generic.functions.contains_key(&name);
        is_declared && !self.is_hidden_function(&name)
    }

    /// The full name of the function that `expr` names, if it names one. Of the versions
    /// of a function of a type, it is the topmost that takes what is `expected` (S52).
    fn function_name(&self, expr: &Expr, expected: Option<&Expected>) -> Option<Str> {
        match &expr.kind {
            ExprKind::Name(name) => {
                let names = &self.program.files[self.file];
                Some(if let Some(full) = names.inner(name, expr.span.start) {
                    full.clone()
                } else if names.functions.contains(name) {
                    names.full(name)
                } else {
                    name.clone()
                })
            }
            ExprKind::Variant {
                enumeration,
                variant,
            } => {
                let takes = expected.and_then(|e| e.params.as_deref());
                let versions = self.versions(enumeration, None, variant);
                let found = versions.iter().find(|v| match (v, takes) {
                    (Target::Program(sig), Some(takes)) => {
                        let mut both = sig.params.iter().zip(takes);
                        sig.params.len() == takes.len()
                            && both.all(|((_, t), wanted)| wanted.as_ref().is_none_or(|w| w == t))
                    }
                    _ => true,
                });
                Some(match found.or(versions.first()) {
                    Some(Target::Program(sig)) => sig.name.clone(),
                    Some(Target::Generic((_, f), _)) => f.name.clone(),
                    _ => member_path(enumeration, variant),
                })
            }
            _ => None,
        }
    }

    /// Notes that the function in the variable `id` is called or given to another here: it
    /// uses its variables as they are now.
    pub(super) fn use_function(&mut self, id: BindingId, span: Span) {
        let binding = self.result.binding(id);
        let (Type::Closure(given), BindingKind::Let) = (&binding.ty, binding.kind) else {
            return; // a parameter's are passed on (`pass_captures`)
        };
        for (id, mutable) in self.captured_here(given) {
            self.capture(id, mutable);
            let place = Place::whole(id);
            if mutable && self.ctx.iterated.iter().any(|i| place.overlaps(i)) {
                let message = format!(
                    "this function may change '{}', which a 'for' loop iterates over",
                    self.result.binding(id).name
                );
                self.error("S17", message, span);
            }
        }
    }

    /// What `function`, given in this body, uses of the variables that can be named
    /// here.
    fn captured_here(&self, function: &str) -> Captures {
        let info = self.result.closures.values().find(|c| *c.name == *function);
        let obtained = || self.result.obtained.get(function).map(|o| &o.uses);
        info.map(|c| &c.uses)
            .or_else(obtained)
            .cloned()
            .unwrap_or_default()
    }

    /// A function given by its name, or the parameter of this one that is a function.
    fn named_function(&mut self, arg: &'a Expr, expected: &Expected) -> Type {
        if let ExprKind::Name(name) = &arg.kind
            && let Some(id) = self.lookup(name)
        {
            let t = self.result.binding(id).ty.clone();
            let Type::Closure(given) = &t else {
                return self.unnamed_function(arg, expected);
            };
            self.result.names.insert(arg.id, Resolved::Binding(id));
            self.use_function(id, arg.span);
            return self.fitting(given, expected, arg.span);
        }
        let Some(name) = self.function_name(arg, Some(expected)) else {
            return self.unnamed_function(arg, expected);
        };
        let is_special = matches!(&*name, "print" | COPY | NUMBER);
        let is_hidden = match &arg.kind {
            ExprKind::Variant { enumeration, .. } => self.is_hidden_type(enumeration),
            _ => self.is_hidden_function(&name),
        };
        if self.generic.functions.contains_key(&name) && !is_hidden || is_special {
            let given = match &expected.params {
                Some(params) => {
                    let names: Vec<String> = (0..params.len()).map(|n| format!("x{n}")).collect();
                    names.join(", ")
                }
                None => "x".to_owned(),
            };
            let message = format!(
                "'{name}' is no function of one type: give a closure that calls it, such as \
                 '|{given}| {name}({given})'"
            );
            self.error("S32", message, arg.span);
            return Type::Error;
        }
        if self.result.signature(&name).is_none() || is_hidden {
            return self.unnamed_function(arg, expected);
        }
        self.result
            .names
            .insert(arg.id, Resolved::Function(name.clone()));
        self.fitting(&name, expected, arg.span)
    }

    /// An argument that names no function: a call may give one (S48).
    fn unnamed_function(&mut self, arg: &'a Expr, expected: &Expected) -> Type {
        let errors = self.result.errors.len();
        let t = self.expr(arg);
        if let Type::Closure(given) = &t {
            return self.fitting(given, expected, arg.span);
        }
        let t = self.as_value(arg, t);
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
        let wanted = expected.params.as_deref();
        if let Some(wanted) = wanted
            && sig.params.len() != wanted.len()
        {
            self.wrong_count(&shown, sig.params.len(), wanted.len(), span);
            return Type::Error;
        }
        let params = sig.params.iter().zip(wanted.into_iter().flatten());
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
        let message = "which function is called is known when the program is compiled: a closure can \
                       only be kept with 'let', or given to a function";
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

        let name = self.closure_name(expr.span, expr.id);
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
        let given = expected.map(|e| e.params.as_deref());
        if let Some(Some(given)) = given
            && given.len() != params.len()
        {
            let (takes, given) = (params.len(), given.len());
            self.wrong_count("the closure", takes, given, expr.span);
        }
        let mut types = Vec::new();
        for (n, p) in params.iter().enumerate() {
            if *p.name != *NOTHING && params[..n].iter().any(|other| other.name == p.name) {
                let message = format!("parameter '{}' is declared twice", p.name);
                self.error("S1", message, p.span);
            }
            let wanted = given.map(|given| match given {
                Some(given) => given.get(n),
                None => Some(&None),
            });
            let is_inferred = matches!(p.ty.kind, TypeKind::Inferred);
            types.push(match wanted {
                Some(Some(Some(wanted))) if is_inferred => wanted.clone(),
                Some(Some(None)) if is_inferred => {
                    let message = format!(
                        "nothing here says what '{0}' is: write its type, as in '|{0}: number|'",
                        shown_name(&p.name)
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
    fn closure_name(&self, span: Span, id: NodeId) -> Str {
        if self.env.instance.is_some() || span.file > 0 {
            return format!("closure@{span}#{}", id.0).into();
        }
        format!("closure@{span}").into()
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
        let mut changed = !all.is_empty() || !self.result.obtained.is_empty();
        while changed {
            changed = false;
            for n in 0..self.result.obtained.len() {
                let name = self
                    .result
                    .obtained
                    .get_index(n)
                    .expect("a function")
                    .0
                    .clone();
                changed |= self.obtain_captures(&name, &mut all);
            }
            for (caller, calls) in &self.call_graph {
                if self.result.obtained.contains_key(caller) {
                    continue;
                }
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
        self.carry(&all);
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
