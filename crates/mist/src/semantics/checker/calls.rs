//! Calls and borrowing (SEMANTICS.md §3.5, §7, §9).

use std::sync::Arc;

use super::closures::shown;
use super::expressions::is_variant;
use super::generics::Arguments;
use super::overloads::{Target, Way};
use super::places::Place;
use super::statements::value_of;
use super::units::UnitCall;
use super::{Checker, a, quote_all};
use crate::semantics::analysis::{BindingKind, COPY, FunctionSig, NUMBER, Resolved, TypeArgument};
use crate::semantics::catalog::{
    CONTENT_TYPES, Operation, SET_PROP, SYNC, content_properties, function, is_world_property,
    method, property, renamed, settable,
};
use crate::semantics::layers::is_in;
use crate::semantics::types::Type;
use crate::source::Span;
use crate::syntax::ast::{
    COMPARE, Expr, ExprKind, NodeId, SELF, SHOW, TypeKind, UnaryOp, member_path, shown_name,
};
use crate::syntax::parser::{MATH_MODULE, print_hint};
use crate::syntax::tokens::{Str, TokenKind};

/// `x`, `x or y`, `x, y or z`.
fn either(names: &[String]) -> String {
    match names {
        [start @ .., last] if !start.is_empty() => format!("{} or {last}", start.join(", ")),
        names => names.concat(),
    }
}

/// Whether the game prints a value of the type `t` as it is (S13).
fn is_printed(t: &Type) -> bool {
    *t != Type::Unit && t.is_copy()
}

const NOT_A_FUNCTION: &str = "only named functions can be called";

/// A place borrowed for a call.
pub(super) struct Borrow {
    pub place: Place,
    pub mutable: bool,
    pub span: Span,
    /// Whether a closure uses it: another may too, as one runs at a time (S32).
    pub is_capture: bool,
}

/// Where a call is: an expression, or a statement such as `a += b` (S45).
#[derive(Clone, Copy)]
pub(super) struct Site {
    pub id: NodeId,
    /// What gets the function's name.
    pub callee: NodeId,
    pub span: Span,
}

impl Site {
    pub fn of(call: &Expr, callee: &Expr) -> Site {
        Site {
            id: call.id,
            callee: callee.id,
            span: call.span,
        }
    }
}

impl<'a> Checker<'a> {
    /// `f(…)`. Method calls are links of postfix chains.
    pub(super) fn call(&mut self, expr: &'a Expr, callee: &'a Expr, args: &'a [Expr]) -> Type {
        if let ExprKind::Variant {
            enumeration,
            variant,
        } = &callee.kind
        {
            return self.associated_call(expr, callee, (enumeration, variant), args);
        }
        if let ExprKind::Path(path) = &callee.kind {
            return self.path_call(expr, callee, path, args);
        }
        let ExprKind::Name(name) = &callee.kind else {
            if matches!(callee.kind, ExprKind::Call { .. }) {
                let message = "only named functions can be called: keep the function that a call \
                               gives with 'let' first";
                self.error("S48", message, callee.span);
            } else {
                self.error("S6", NOT_A_FUNCTION, callee.span);
            }
            self.check_all(args);
            return Type::Error;
        };
        // A parameter hides a function of the same name.
        let module = &self.program.files[self.file].module;
        let own = name
            .strip_prefix(&**module)
            .and_then(|n| n.strip_prefix("::"));
        let mut inner = self.program.files[self.file].nested.iter();
        let own = inner.find(|n| n.full == *name).map(|n| &*n.name).or(own);
        if let Some(id) = self.lookup(own.unwrap_or(name))
            && let Type::Closure(given) = &self.result.binding(id).ty
        {
            let sig = self.result.signature(given).expect("a function").clone();
            self.result.given.insert(callee.id, id);
            self.use_function(id, callee.span);
            self.hint = None;
            // Its type has no names for them.
            if args.iter().any(|a| a.parameter().is_some()) {
                args.iter().for_each(|arg| {
                    self.value(arg);
                });
                return sig.returns;
            }
            return self.program_call(Site::of(expr, callee), &sig, None, args);
        }
        let is_hidden = self.is_hidden_function(name);
        if let Some(op) = function(name)
            && (is_hidden || !self.result.functions.contains_key(name))
        {
            return self.operation(expr, args, op, None);
        }
        if let Some(&generic) = self.generic.functions.get(name)
            && !is_hidden
        {
            return self.generic_call(
                Site::of(expr, callee),
                generic,
                Arguments::new(),
                None,
                args,
            );
        }
        // What the call is for says nothing about its arguments.
        self.hint = None;
        let sig = self.result.signature(name).filter(|_| !is_hidden);
        let Some(sig) = sig.cloned() else {
            let variable = self.lookup(name).map(|id| &self.result.binding(id).ty);
            if variable == Some(&Type::Error) {
                self.check_all(args);
                return Type::Error; // already reported
            }
            let message = if variable.is_some() {
                format!("'{name}' is a variable, not a function")
            } else {
                let hint = match name.rsplit_once("::") {
                    Some((MATH_MODULE, own)) if self.result.signature(own).is_some() => {
                        format!(": write '{own}'")
                    }
                    _ if matches!(&**name, "println" | "printf") => print_hint(name).to_owned(),
                    _ => match self.variant_owner(name) {
                        Some(owner) => is_variant(name, owner),
                        None => renamed(name, None),
                    },
                };
                format!("unknown function '{name}'{hint}")
            };
            self.error_about(name, "S1", message, callee.span);
            self.check_all(args);
            return Type::Error;
        };
        if sig.node.is_some() {
            return self.program_call(Site::of(expr, callee), &sig, None, args);
        }
        self.result
            .names
            .insert(callee.id, Resolved::Function(name.clone()));
        if &**name == "print" {
            if args.is_empty() {
                self.error("S13", "'print' takes at least 1 argument", expr.span);
            }
            for arg in args {
                self.printed(arg);
            }
            return sig.returns;
        }
        self.check_count(name, sig.params.len(), args.len(), expr.span);
        if &**name == COPY {
            let copied = args.iter().map(|arg| self.copied(arg)).next();
            return copied.unwrap_or(Type::Error);
        }
        if &**name == NUMBER {
            for arg in args {
                self.numbered(arg);
            }
            return sig.returns;
        }
        for (i, arg) in args.iter().enumerate() {
            let expected = sig.params.get(i).map_or(&Type::Error, |(_, t)| t);
            self.argument(arg, expected, &mut Vec::new());
        }
        sig.returns
    }

    /// A call of a function that the program declares. A method called on
    /// `receiver`, which is already checked, takes it as its first argument (S26).
    fn program_call(
        &mut self,
        site: Site,
        sig: &FunctionSig,
        receiver: Option<&'a Expr>,
        args: &'a [Expr],
    ) -> Type {
        let name = &sig.name;
        let params = &sig.params[usize::from(receiver.is_some())..];
        let required = sig
            .required()
            .saturating_sub(usize::from(receiver.is_some()));
        let names: Vec<(&Str, bool)> = (params.iter().enumerate())
            .map(|(n, (name, _))| (name, n >= required))
            .collect();
        let (at, _) = self.placed(site, name, &names, args);
        let mut borrows = Vec::new();
        self.lend_captures(name, site.span, &mut borrows);
        if let Some(receiver) = receiver {
            self.receiver(receiver, name, &sig.params[0].1, &mut borrows);
        }
        for (i, arg) in args.iter().enumerate() {
            let expected = params.get(at[i]).map_or(&Type::Error, |(_, t)| t);
            self.argument(arg.given(), expected, &mut borrows);
        }
        self.finish_call(site, sig, (receiver, args), &borrows)
    }

    /// The rest of a call whose arguments are checked: gives its type.
    pub(super) fn finish_call(
        &mut self,
        site: Site,
        sig: &FunctionSig,
        (receiver, args): (Option<&'a Expr>, &'a [Expr]),
        borrows: &[Borrow],
    ) -> Type {
        let name = &sig.name;
        self.result
            .names
            .insert(site.callee, Resolved::Function(name.clone()));
        self.ctx.calls.insert(name.clone());
        self.check_borrows(borrows);
        let own = usize::from(receiver.is_some());
        let mut given = vec![None; sig.params.len().max(own)];
        if let Some(receiver) = receiver {
            given[0] = self.result.named_binding(receiver.id);
        }
        for (n, arg) in args.iter().enumerate() {
            let at = self.result.parameter_of(site.id, n).saturating_add(own);
            if let Some(place) = given.get_mut(at) {
                *place = self.result.named_binding(arg.given().id);
            }
        }
        self.unit_calls.push(UnitCall {
            caller: match &self.ctx.function {
                Some(f) => f.name.clone(),
                None => "".into(),
            },
            callee: name.clone(),
            bound: self.ctx.bound,
            canvas: self.ctx.canvas,
            searching: self.ctx.searching,
            args: given,
            span: site.span,
        });
        self.obtained(site, &sig.returns, borrows)
    }

    // The functions of a type (S26).

    /// Whether `callee`, on a value of the type `t`, is a function that the program
    /// declares: one of its own type, or one that an `impl` block gives a built-in type
    /// (S44).
    pub(super) fn has_methods(&self, t: &Type, callee: &Expr) -> bool {
        let is_own = match t {
            Type::Struct(name) => self.result.structs[name].node.is_some(),
            Type::Enum(name) => self.result.enums[name].node.is_some(),
            _ => false,
        };
        let is_given =
            |t| matches!(&callee.kind, ExprKind::Field { name, .. } if self.has_function(t, name));
        let may_have_more = |t| {
            matches!(&callee.kind, ExprKind::Field { name, .. } if method(t, name).is_some()
                && self.may_have_more(&self.base_name(t), name))
        };
        is_own || !t.is_lenient() && (is_given(t) || may_have_more(t))
    }

    // Operators (S45).

    /// The call of the program's operator `name` between `left`, of the type `t`, and
    /// `right`, or before `left` (S45). `None` if there is none for them. A reference
    /// parameter borrows its operand by itself.
    pub(super) fn operator(
        &mut self,
        site: Site,
        name: &str,
        (left, t): (&'a Expr, &Type),
        right: Option<&'a Expr>,
    ) -> Option<Type> {
        let t = t.referent();
        if t.is_lenient() {
            return None;
        }
        let args = right.map_or(&[][..], std::slice::from_ref);
        let other = right.and_then(|right| self.right_type(site.id, name, right));
        let on_right = other
            .as_ref()
            .and_then(|other| self.right_operator((t, name, other), site.span));
        let (owner, target) = if let (Some(target), Some(other)) = (on_right, &other) {
            (other.clone(), target)
        } else {
            let versions = self.operators(t, name, false);
            if versions.is_empty() {
                if other.is_some_and(|t| t.is_lenient()) {
                    // The right side has an error, which is the only one (S15).
                    self.check_all(args);
                    return Some(Type::Error);
                }
                return None;
            }
            self.hint = None;
            let owner = t.to_string();
            let found = self.chosen(site, (&owner, name), versions, Way::Operator, args);
            let Some(target) = found else {
                return Some(Type::Error);
            };
            (t.clone(), target)
        };
        self.hint = None;
        let is_lent = match &target {
            Target::Program(sig) => {
                let second = sig.params.get(1);
                second.is_some_and(|(_, t)| matches!(t, Type::Ref { .. }))
            }
            Target::Generic((_, f), _) => {
                let second = f.params.get(1);
                second.is_some_and(|p| matches!(p.ty.kind, TypeKind::Ref { .. }))
            }
            Target::Game(_) => unreachable!("a function of the program"),
        };
        self.lent = right.filter(|_| is_lent).map(|e| e.id);
        let returns = self.called(site, target, Some(left), args);
        self.lent = None;
        if name != COMPARE {
            return Some(returns);
        }
        let path = member_path(&owner.to_string(), name);
        self.expect_with("S45", &returns, &Type::Number, site.span, || {
            format!(
                "'{path}' must give a number, below, at or above 0, to compare with: it gives {}",
                a(&returns)
            )
        });
        Some(Type::Bool)
    }

    /// A call of a function of the program that is chosen.
    fn called(
        &mut self,
        site: Site,
        target: Target<'a>,
        receiver: Option<&'a Expr>,
        args: &'a [Expr],
    ) -> Type {
        match target {
            Target::Program(sig) => self.program_call(site, &sig, receiver, args),
            Target::Generic(f, found) => self.generic_call(site, f, found, receiver, args),
            Target::Game(_) => unreachable!("a function of the program"),
        }
    }

    /// The right side of an operator, borrowed without a `&` (S45).
    fn lend(&mut self, arg: &'a Expr, hint: Option<Type>, borrows: &mut Vec<Borrow>) -> Type {
        let t = if arg.is_place() {
            self.place(arg, false, false)
        } else {
            self.hint = hint.map(|t| t.referent().clone());
            self.expr(arg)
        };
        if let Some(shared) = self.shared_place(arg) {
            let message = format!(
                "cannot borrow {shared}: another processor may change it; copy it into a 'let' \
                 first"
            );
            self.error("W6", message, arg.span);
            return Type::Error;
        }
        borrows.extend(self.borrowed_place(arg).map(|place| Borrow {
            place,
            mutable: false,
            span: arg.span,
            is_capture: false,
        }));
        match t {
            Type::Ref { inner, .. } => Type::Ref {
                inner,
                mutable: false,
            },
            t if t.is_lenient() => Type::Error,
            t => Type::Ref {
                inner: Arc::new(t),
                mutable: false,
            },
        }
    }

    /// The type that is called `name`, without type arguments.
    fn type_called(&self, name: &Str) -> Option<Type> {
        if self.result.structs.contains_key(name) {
            Some(Type::Struct(name.clone()))
        } else if self.result.enums.contains_key(name) {
            Some(Type::Enum(name.clone()))
        } else {
            Type::builtin(name)
        }
    }

    /// `Position::new(…)`.
    fn associated_call(
        &mut self,
        expr: &'a Expr,
        callee: &'a Expr,
        (owner, name): (&Str, &Str),
        args: &'a [Expr],
    ) -> Type {
        if self.is_not_imported(owner, callee.span) {
            self.check_all(args);
            return Type::Error;
        }
        // `T::new()`, in a generic function (S29).
        let mut given = self.type_called(owner);
        let owner = match self.env.args.get(owner) {
            Some(TypeArgument::Type(t)) => {
                given = Some(t.clone());
                &t.to_string().into()
            }
            _ if self.is_hidden_type(owner) => {
                self.error("S26", format!("unknown type '{owner}'"), callee.span);
                self.check_all(args);
                return Type::Error;
            }
            _ => owner,
        };
        if let Some(holds) = self.held_by(owner, name) {
            let hint = self.hint.take();
            return self.values(expr, (owner, None, name, holds), Some(args), hint);
        }
        let path = member_path(owner, name);
        let base = given.as_ref().map_or(owner.clone(), |t| self.base_name(t));
        let mut versions = self.versions(&base, given.as_ref(), name);
        versions.extend(function(&path).map(Target::Game));
        if !versions.is_empty() {
            let site = Site::of(expr, callee);
            let hint = self.hint.clone();
            return match self.chosen(site, (owner, name), versions, Way::Path, args) {
                Some(Target::Game(op)) => self.operation(expr, args, op, None),
                Some(target) => {
                    // What it is for says something about a generic one only.
                    let is_generic = matches!(target, Target::Generic(..));
                    self.hint = hint.filter(|_| is_generic);
                    self.called(site, target, None, args)
                }
                None => Type::Error,
            };
        }
        let message = if self.is_trait(owner) {
            format!("'{owner}' is a trait: call '{name}' on a value, or as a function of its type")
        } else if let Some(info) = self.result.enums.get(owner) {
            if info.variants.contains_key(name) {
                format!("'{path}' is a variant, not a function")
            } else {
                let hint = self.import_hint(&base, name);
                format!("enum '{owner}' has no function '{name}'{hint}")
            }
        } else if self.result.structs.contains_key(owner)
            || self.generic.structs.contains_key(owner)
        {
            let hint = self.import_hint(&base, name);
            format!("struct '{owner}' has no function '{name}'{hint}")
        } else {
            let is_type = Type::builtin(owner).is_some() || &**owner == "Array";
            if is_type {
                let hint = self.import_hint(&base, name);
                format!("'{owner}' has no function '{name}'{hint}")
            } else {
                let why = self.why_no_map(owner);
                format!("unknown type '{owner}'{}{why}", renamed(owner, None))
            }
        };
        let is_known = given.is_some() || self.generic.structs.contains_key(owner);
        if !(is_known && self.has_lost_import()) {
            self.error_about(owner, "S26", message, callee.span);
        }
        self.check_all(args);
        Type::Error
    }

    /// `receiver.m(…)`, on a value of a type that may have an `impl` block.
    /// The receiver, of type `t`, is already checked.
    pub(super) fn own_method(
        &mut self,
        expr: &'a Expr,
        callee: &'a Expr,
        receiver: &'a Expr,
        args: &'a [Expr],
        t: &Type,
    ) -> Type {
        let ExprKind::Field { name, .. } = &callee.kind else {
            unreachable!("a method call's callee is a field access");
        };
        let t = t.referent();
        let owner: &Str = &t.to_string().into();
        let mut versions = self.methods(t, name);
        let has_any = !versions.is_empty();
        versions.retain(Target::takes_self);
        if !versions.is_empty() {
            let site = Site::of(expr, callee);
            let hint = self.hint.take();
            return match self.chosen(site, (owner, name), versions, Way::Method, args) {
                Some(Target::Game(_)) => self.method_call(expr, callee, args, t),
                Some(target) => {
                    self.hint = hint;
                    self.called(site, target, Some(receiver), args)
                }
                None => Type::Error,
            };
        }
        let structs = &self.result.structs;
        let message = if has_any {
            let path = member_path(owner, name);
            format!("'{path}' takes no 'self': call it as '{path}(…)'")
        } else if structs
            .get(owner)
            .is_some_and(|s| s.fields.contains_key(name))
        {
            format!("'{name}' is a field of {}, not a method", a(t))
        } else {
            self.no_method(t, name)
        };
        self.lacks_function("S26", message, callee.span);
        self.check_all(args);
        Type::Error
    }

    fn no_method(&self, t: &Type, name: &str) -> String {
        let hint = self.import_hint(&self.base_name(t), name);
        format!("{} has no method '{name}'{hint}", a(t))
    }

    /// What a method is called on, as its argument `self`. It is borrowed as the
    /// method asks, without a `&` (S26).
    pub(super) fn receiver(
        &mut self,
        receiver: &'a Expr,
        method: &str,
        expected: &Type,
        borrows: &mut Vec<Borrow>,
    ) {
        let t = self.result.types.get(&receiver.id).cloned();
        let lent = match &t {
            Some(Type::Ref { mutable, .. }) => Some(*mutable),
            _ => None,
        };
        let Type::Ref { mutable, .. } = expected else {
            // The parts of what a reference refers to can't be moved out (S12).
            if lent.is_some() && !expected.is_copy() && !expected.is_lenient() {
                self.error(
                    "S12",
                    format!(
                        "'{method}' takes 'self' by value, which can't be moved out of a \
                         reference; declare it with '&self', or call it on a 'copy(…)'"
                    ),
                    receiver.span,
                );
            }
            return;
        };
        if *mutable {
            let problem = if lent == Some(true) {
                None
            } else if lent == Some(false) {
                Some(("S11", self.shared_write(receiver)))
            } else if receiver.is_place() {
                self.fixed(receiver, false).map(|reason| ("S9", reason))
            } else {
                let message = format!(
                    "'{method}' changes what it is called on, which is a temporary value here; \
                     put it in a 'let mut' first"
                );
                Some(("S11", message))
            };
            if let Some((rule, message)) = problem {
                self.error(rule, message, receiver.span);
                return;
            }
            self.capture_written(receiver);
            self.check_not_iterated(receiver, "borrow '&mut'", receiver.span);
        }
        borrows.extend(self.borrowed_place(receiver).map(|place| Borrow {
            place,
            mutable: *mutable,
            span: receiver.span,
            is_capture: false,
        }));
    }

    /// The parameter that each argument of a call is for, and whether all that need one
    /// have one. Of the parameters, each may say that it has a default (S40).
    pub(super) fn placed(
        &mut self,
        call: Site,
        function: &str,
        params: &[(&Str, bool)],
        args: &'a [Expr],
    ) -> (Vec<usize>, bool) {
        let ordered = args.iter().take_while(|a| a.parameter().is_none()).count();
        let mut at: Vec<usize> = (0..ordered).collect();
        let needed = params.iter().filter(|(_, optional)| !optional).count();
        if ordered == args.len() {
            let optional = params.len() - needed;
            self.check_counts(function, params.len(), optional, args.len(), call.span);
            return (at, args.len() >= needed);
        }
        if ordered > params.len() {
            self.check_counts(function, params.len(), 0, args.len(), call.span);
            at.resize(args.len(), usize::MAX);
            self.result.arguments.insert(call.id, at.clone());
            return (at, false);
        }
        for arg in &args[ordered..] {
            let name = arg.parameter().expect("the rest have names");
            let found = params.iter().position(|(p, _)| *p == name);
            let message = match found {
                None => format!("{} has no parameter '{name}'", shown(function)),
                Some(n) if at.contains(&n) => format!("'{name}' is given twice"),
                Some(n) => {
                    at.push(n);
                    continue;
                }
            };
            self.error("S40", message, arg.span);
            at.push(usize::MAX);
        }
        let is_wrong = at.contains(&usize::MAX);
        let left = params.iter().enumerate();
        let left = left.filter(|(n, (_, optional))| !optional && !at.contains(n));
        let left: Vec<&str> = left.map(|(_, (name, _))| shown_name(name)).collect();
        if !left.is_empty() && !is_wrong {
            let message = format!("{} also needs {}", shown(function), quote_all(&left));
            self.error("S40", message, call.span);
        }
        self.result.arguments.insert(call.id, at.clone());
        (at, left.is_empty())
    }

    fn check_count(&mut self, name: &str, takes: usize, given: usize, span: Span) {
        self.check_counts(name, takes, 0, given, span);
    }

    /// Of the `takes` arguments, the last `optional` can be left out (S27).
    pub(super) fn check_counts(
        &mut self,
        name: &str,
        takes: usize,
        optional: usize,
        given: usize,
        span: Span,
    ) {
        let least = takes.saturating_sub(optional);
        if !(least..=takes).contains(&given) {
            let takes = if least == takes {
                takes.to_string()
            } else {
                format!("{least} to {takes}")
            };
            self.error(
                "SEMANTICS.md §3.5",
                format!(
                    "{} takes {takes} argument(s), but {given} were given",
                    shown(name)
                ),
                span,
            );
        }
    }

    /// The argument of `copy`: the type that it refers to (S24).
    fn copied(&mut self, arg: &'a Expr) -> Type {
        let t = match &arg.kind {
            ExprKind::Unary {
                op: op @ (UnaryOp::Borrow | UnaryOp::BorrowMut),
                operand,
            } => {
                if *op == UnaryOp::BorrowMut {
                    self.error("S24", "'copy' only reads: pass '&', not '&mut'", arg.span);
                }
                let found = self.borrow(arg, operand, false, &mut Vec::new());
                found.unwrap_or(Type::Error)
            }
            _ => self.expr(arg),
        };
        match t {
            Type::Ref { inner, .. } => (*inner).clone(),
            t if t.is_lenient() => Type::Error,
            t => {
                let message = format!("'copy' takes a reference, such as '&x', not {}", a(&t));
                self.error("S24", message, arg.span);
                Type::Error
            }
        }
    }

    /// The argument of `number` (S25).
    fn numbered(&mut self, arg: &'a Expr) {
        let t = self.value(arg);
        let is_numbered = match &t {
            Type::Bool => true,
            Type::Enum(name) => self.result.enums[name].node.is_some(),
            t => t.is_lenient(),
        };
        if !is_numbered {
            let message = format!(
                "'number' takes a bool or an enum that the program declares, not {}",
                a(&t)
            );
            self.error("S25", message, arg.span);
        }
    }

    pub(super) fn printed(&mut self, arg: &'a Expr) {
        if let ExprKind::Format(parts) = &arg.kind {
            return parts.iter().for_each(|part| self.printed(part));
        }
        if let ExprKind::Unary {
            op: UnaryOp::Borrow | UnaryOp::BorrowMut,
            operand,
        } = &arg.kind
        {
            self.error("S13", "'print' takes a value, not a borrow", arg.span);
            self.expr(operand);
            return;
        }
        let t = self.expr(arg);
        let own = self.shown_by(&t, arg.span);
        if let Some(Some(sig)) = &own {
            let declared = self.result.declared_function(&sig.name);
            let is_itself = is_in(&self.body, declared);
            if is_itself && matches!(&arg.kind, ExprKind::Name(name) if **name == *SELF) {
                let message = format!("'{SHOW}' would print 'self' with itself, again and again");
                self.error("S53", message + ": print its parts", arg.span);
            }
            return self.show_value(arg, sig);
        }
        let t = self.as_value(arg, t);
        // `f"{print_char(@copper)} {n}"`: it prints in its place (MINDUSTRY.md W13).
        if self
            .result
            .operations
            .get(&arg.id)
            .is_some_and(|op| op.prints())
        {
            return;
        }
        if !t.is_lenient() && !is_printed(&t) {
            let hint = match own {
                Some(_) => format!(": its '{SHOW}' isn't 'func {SHOW}(&self)', which prints it"),
                None => match self.import_hint(&self.base_name(&t), SHOW) {
                    hint if hint.is_empty() && self.is_own_struct(&t) => {
                        format!(": give it a 'func {SHOW}(&self)' that prints its parts")
                    }
                    hint => hint,
                },
            };
            self.error("S13", format!("cannot print {}{hint}", a(&t)), arg.span);
        }
    }

    /// Whether the program declares the struct, or the enum with values, `t`.
    fn is_own_struct(&self, t: &Type) -> bool {
        let Type::Struct(name) = t else { return false };
        let is_library = self.program.is_library_type(&self.base_name(t));
        self.result.structs[name].node.is_some() && !is_library
    }

    /// The function `show` that prints a value of the type `t`, if that has one here (S53),
    /// and whether it can: it takes the value alone, and gives nothing.
    fn shown_by(&mut self, t: &Type, span: Span) -> Option<Option<FunctionSig>> {
        let is_lent = matches!(t, Type::Ref { .. });
        let t = t.referent();
        if t.is_lenient() || matches!(t, Type::Number | Type::Bool | Type::Str) {
            return None;
        }
        if self.versions(&self.base_name(t), Some(t), SHOW).is_empty() {
            return None;
        }
        let sig = self.method_of(t, SHOW, span)?;
        // In it, what the game prints of the value.
        let declared = self.result.declared_function(&sig.name);
        if is_printed(t) && is_in(&self.body, declared) {
            return None;
        }
        let takes = match &sig.params[..] {
            [(name, takes)] if **name == *SELF => takes,
            _ => return Some(None),
        };
        let is_right = match takes {
            Type::Ref { mutable, .. } => !mutable,
            // What a reference refers to stays where it is.
            t => t.is_copy() || !is_lent,
        };
        Some(Some(sig).filter(|sig| is_right && sig.returns == Type::Unit))
    }

    /// Whether the value of an argument can be printed.
    pub(super) fn can_print(&mut self, t: &Type, span: Span) -> bool {
        let is_value = !matches!(t, Type::Ref { .. }) && is_printed(t);
        is_value || matches!(self.shown_by(t, span), Some(Some(_)))
    }

    /// The call of the function that prints the value of `arg`, which is checked.
    fn show_value(&mut self, arg: &'a Expr, sig: &FunctionSig) {
        self.receiver(arg, &sig.name, &sig.params[0].1, &mut Vec::new());
        self.result.shows.insert(arg.id, sig.name.clone());
        self.ctx.calls.insert(sig.name.clone());
        self.unit_calls.push(UnitCall {
            caller: match &self.ctx.function {
                Some(f) => f.name.clone(),
                None => "".into(),
            },
            callee: sig.name.clone(),
            bound: self.ctx.bound,
            canvas: self.ctx.canvas,
            searching: self.ctx.searching,
            args: vec![self.result.named_binding(arg.id)],
            span: arg.span,
        });
    }

    // Operations of the game (MINDUSTRY.md §2).

    /// `r.m(…)`, its receiver `r` already checked as a value.
    pub(super) fn method_call(
        &mut self,
        expr: &'a Expr,
        callee: &'a Expr,
        args: &'a [Expr],
        receiver: &Type,
    ) -> Type {
        let ExprKind::Field { target, name } = &callee.kind else {
            unreachable!("a method call's callee is a field access");
        };
        let Some(op) = method(receiver, name) else {
            if matches!(
                receiver,
                Type::Building | Type::UnitRef | Type::Canvas | Type::Marker
            ) {
                let message = match renamed(name, Some(receiver)) {
                    hint if hint.is_empty() => self.no_method(receiver, name),
                    hint => format!("{} has no method '{name}'{hint}", a(receiver)),
                };
                self.lacks_function("W2", message, callee.span);
            } else if !receiver.is_lenient() {
                let message = self.no_method(receiver, name);
                self.lacks_function("S26", message, callee.span);
            }
            for arg in args {
                // `sensor(@health)` on something else: the property is fine (S15).
                let sensed =
                    matches!(&arg.kind, ExprKind::Constant(name) if property(name).is_some());
                if !sensed {
                    self.value(arg);
                }
            }
            return Type::Error;
        };
        if op.binds() {
            self.controlled(target, op);
        }
        self.operation(expr, args, op, Some(receiver))
    }

    /// Check a call of a Mindustry operation.
    fn operation(
        &mut self,
        expr: &Expr,
        args: &'a [Expr],
        op: &'static Operation,
        receiver: Option<&Type>,
    ) -> Type {
        self.result.operations.insert(expr.id, op);
        if op.world && !self.result.world {
            self.only_world(&op.path(), expr.span);
        }
        if op.is_walked_only() && self.walked != Some(expr.id) {
            let given = if op.params.is_empty() { "" } else { "…" };
            let message = format!(
                "'{}' is what a loop goes over: write 'for x in {}({given}) {{ … }}'",
                op.name, op.name
            );
            self.error("W14", message, expr.span);
            self.check_all(args);
            return Type::Error;
        }
        if op.searches() {
            self.search(expr.span);
        }
        if op.text().is_some() && args.len() + 1 == op.params.len() {
            // As they were before they took their text.
            let names: Vec<&str> = op.params.iter().map(|(name, _)| *name).collect();
            let message = format!(
                "'{}' takes the text that it shows: {}({})",
                op.shown(),
                op.shown(),
                names.join(", ")
            );
            self.error("W13", message, expr.span);
            self.check_all(args);
            // The text only borrows what it shows, which stays there for the rest (S15).
            let text = op.text();
            if let Some(arg) = text.and_then(|at| args.get(at))
                && let Some(t) = self.result.types.get(&arg.id).cloned()
                && let Some(Some(sig)) = self.shown_by(&t, arg.span)
            {
                self.show_value(arg, &sig);
            }
            return op.returns.clone();
        }
        let (takes, given) = (op.params.len(), args.len());
        self.check_counts(&op.path(), takes, op.optional, given, expr.span);
        if op.method() == SET_PROP {
            self.set_property(args, receiver);
            return Type::Unit;
        }
        if op.name == SYNC {
            self.synced(args);
            return Type::Unit;
        }
        if op.method() == "sensor" {
            return self.sensed(args, receiver);
        }
        for (arg, (_, expected)) in args.iter().zip(&op.params) {
            if expected.is_empty() {
                self.printed(arg);
                continue;
            }
            // Radar filters and the like are MLOG keywords: constants.
            if let [Type::Enum(name)] = &expected[..]
                && !matches!(&arg.kind, ExprKind::Variant { enumeration, .. } if enumeration == name)
            {
                self.error(
                    "W4",
                    format!("expected a constant {name}::… variant"),
                    arg.span,
                );
                self.expr(arg);
                continue;
            }
            let t = self.value(arg);
            if let [expected] = &expected[..] {
                self.expect("W2", &t, expected, arg.span);
            } else if !(t.is_lenient()
                || expected.contains(&t)
                || t == Type::Null && expected.iter().any(Type::is_nullable))
            {
                let types: Vec<String> = expected.iter().map(a).collect();
                let message = format!("expected {}, found {}", either(&types), a(&t));
                self.error("W2", message, arg.span);
            }
        }
        self.check_all(args.get(op.params.len()..).unwrap_or_default());
        op.returns.clone()
    }

    /// Report the use of what only a world processor can do (MINDUSTRY.md W10).
    pub(super) fn only_world(&mut self, name: &str, span: Span) {
        let message =
            format!("only a world processor has '{name}': write 'processors {{ main: world }}'");
        self.error("W10", message, span);
    }

    /// `set_prop` takes a property that can be changed and its new value, or
    /// content and its new amount (MINDUSTRY.md W10).
    fn set_property(&mut self, args: &'a [Expr], receiver: Option<&Type>) {
        let [changed, value] = args else {
            return self.check_all(args);
        };
        let receiver = receiver.expect("a method's receiver");
        let table = settable(receiver);
        let mut expected: &[Type] = &[Type::Number];
        match &changed.kind {
            ExprKind::Constant(name)
                if let Some((_, types)) = table.iter().find(|p| p.0 == &**name) =>
            {
                self.record(changed.id, Type::Property);
                expected = types;
            }
            ExprKind::Constant(name) if property(name).is_some() => {
                self.record(changed.id, Type::Property);
                let names: Vec<String> = table.iter().map(|(n, _)| format!("@{n}")).collect();
                let message = format!(
                    "'@{name}' of {} can't be changed, only {}",
                    a(receiver),
                    names.join(", ")
                );
                self.error("W10", message, changed.span);
                expected = &[];
            }
            _ => {
                let t = self.value(changed);
                let is_held = t == Type::Item || t == Type::Liquid && *receiver == Type::Building;
                if !is_held && !t.is_lenient() {
                    let message = format!(
                        "'set_prop' takes a property, such as @health, or an item or liquid, not {}",
                        a(&t)
                    );
                    self.error("W10", message, changed.span);
                }
            }
        }
        let t = self.value(value);
        let fits = expected.is_empty()
            || t.is_lenient()
            || expected.contains(&t)
            || t == Type::Null && expected.iter().any(Type::is_nullable);
        if !fits {
            let types: Vec<String> = expected.iter().map(a).collect();
            let message = format!("expected {}, found {}", either(&types), a(&t));
            self.error("W2", message, value.span);
        }
    }

    /// `sync` takes an exposed variable (MINDUSTRY.md W10).
    fn synced(&mut self, args: &'a [Expr]) {
        for arg in args {
            let t = self.value(arg);
            let is_exposed = matches!(&arg.kind, ExprKind::Name(name) if self.result.exposed.contains_key(name))
                && self
                    .result
                    .named_binding(arg.id)
                    .is_some_and(|b| self.result.binding(b).kind == BindingKind::Expose);
            if !is_exposed && !t.is_lenient() {
                self.error(
                    "W10",
                    "'sync' takes the name of an exposed variable",
                    arg.span,
                );
            }
        }
    }

    /// `sensor` takes a property, which sets the type, or content, whose amount it
    /// gives (MINDUSTRY.md W3). Content has fewer properties (W9).
    fn sensed(&mut self, args: &'a [Expr], receiver: Option<&Type>) -> Type {
        let [arg] = args else {
            return Type::Error;
        };
        let of = receiver.filter(|t| t.is_content());
        if let ExprKind::Constant(name) = &arg.kind {
            // A building's block, or a unit's type.
            let sensed = match (&**name, receiver) {
                (name, Some(t)) if of.is_some() => {
                    let is_property = property(name).is_some() || name == "type";
                    if is_property && !content_properties(t).contains(&name) {
                        let message = format!("{} has no property '@{name}'", a(t));
                        self.error("W9", message, arg.span);
                        self.record(arg.id, Type::Property);
                        return Type::Error;
                    }
                    property(name).cloned()
                }
                ("id", _) => {
                    let message = "only content, such as @copper, has '@id'";
                    self.error("W9", message, arg.span);
                    self.record(arg.id, Type::Property);
                    return Type::Error;
                }
                ("type", Some(Type::UnitRef)) => Some(Type::UnitType),
                ("type", _) => Some(Type::Block),
                _ => property(name).cloned(),
            };
            if let Some(t) = sensed {
                if is_world_property(name) && !self.result.world {
                    self.only_world(&format!("@{name}"), arg.span);
                }
                self.record(arg.id, Type::Property);
                return t;
            }
        }
        let t = self.value(arg);
        // What building a block takes is an amount of items (W9).
        let is_amount = match of {
            None => CONTENT_TYPES.contains(&t),
            Some(of) => (of, &t) == (&Type::Block, &Type::Item),
        };
        if is_amount {
            return Type::Number;
        }
        if !t.is_lenient() {
            let what = match of {
                None => "a property, such as @health, or content, such as @copper",
                Some(Type::Block) => "a property, such as @size, or an item",
                Some(_) => "a property, such as @id",
            };
            let message = format!("'sensor' takes {what}, not {}", a(&t));
            self.error("W3", message, arg.span);
        }
        Type::Error
    }

    // Arguments and borrows (§7).

    /// Call-local borrow check (§7.2).
    fn check_borrows(&mut self, borrows: &[Borrow]) {
        for (i, b) in borrows.iter().enumerate() {
            let clash = borrows[..i]
                .iter()
                .filter(|other| !(b.is_capture && other.is_capture))
                .find(|other| (b.mutable || other.mutable) && b.place.overlaps(&other.place));
            if let Some(other) = clash {
                let name = &self.result.binding(b.place.root).name;
                if b.is_capture || other.is_capture {
                    let message = format!(
                        "'{name}' is borrowed in a call that is also given a closure which uses \
                         it, and one of the two may change it"
                    );
                    self.error("S32", message, b.span);
                    continue;
                }
                let kind = if b.mutable && other.mutable {
                    "mutably "
                } else {
                    ""
                };
                let message = format!(
                    "'{name}' is {kind}borrowed twice in one call while one borrow is '&mut'"
                );
                self.error("SEMANTICS.md §7.2", message, b.span);
            }
        }
    }

    fn argument(&mut self, arg: &'a Expr, expected: &Type, borrows: &mut Vec<Borrow>) {
        let is_lent = self.lent == Some(arg.id);
        let t = self.argument_type(arg, Some(expected.clone()), borrows);
        if is_lent {
            self.check_operand(arg, &t, expected);
        } else {
            self.check_argument(arg, &t, expected);
        }
    }

    /// As [`Self::check_argument`], for the right side of an operator, which is borrowed
    /// without a `&` (S45).
    pub(super) fn check_operand(&mut self, arg: &Expr, t: &Type, expected: &Type) {
        self.expect("S45", t.referent(), expected.referent(), arg.span);
    }

    /// The type of an argument, which should be `expected` if that is known. What it
    /// borrows is added to `borrows`.
    pub(super) fn argument_type(
        &mut self,
        arg: &'a Expr,
        expected: Option<Type>,
        borrows: &mut Vec<Borrow>,
    ) -> Type {
        if let ExprKind::Unary {
            op: op @ (UnaryOp::Borrow | UnaryOp::BorrowMut),
            operand,
        } = &arg.kind
        {
            let mutable = *op == UnaryOp::BorrowMut;
            let t = self.borrow(arg, operand, mutable, borrows);
            return t.unwrap_or(Type::Error);
        }
        if self.lent == Some(arg.id) {
            self.lent = None;
            return self.lend(arg, expected, borrows);
        }
        self.hint = expected;
        let t = self.expr(arg);
        if matches!(t, Type::Closure(_)) {
            return self.as_value(arg, t); // no parameter of a `func` type
        }
        if let Type::Ref { mutable, .. } = t {
            // Passing a reference parameter on: an implicit re-borrow (S11).
            borrows.extend(self.borrowed_place(arg).map(|place| Borrow {
                place,
                mutable,
                span: arg.span,
                is_capture: false,
            }));
            if mutable {
                self.capture_written(arg);
                self.check_not_iterated(arg, "pass '&mut'", arg.span);
            }
        }
        t
    }

    /// Report an argument of a type `t` that its parameter doesn't take.
    pub(super) fn check_argument(&mut self, arg: &Expr, t: &Type, expected: &Type) {
        if matches!(t, Type::Ref { .. }) {
            self.check_reference(t, expected, arg.span);
        } else if let Type::Ref { mutable, .. } = expected {
            if !t.is_lenient() {
                let amp = if *mutable { "&mut " } else { "&" };
                self.error(
                    "S11",
                    format!("expected {}; pass a borrow such as '{amp}x'", a(expected)),
                    arg.span,
                );
            }
        } else {
            self.expect("SEMANTICS.md §3.5", t, expected, arg.span);
        }
    }

    /// `&operand` or `&mut operand` as an argument: its type, unless it
    /// can't be borrowed at all. `&` also takes a temporary value, which
    /// overlaps no place (S11).
    fn borrow(
        &mut self,
        arg: &Expr,
        operand: &'a Expr,
        mutable: bool,
        borrows: &mut Vec<Borrow>,
    ) -> Option<Type> {
        let is_place = operand.is_place();
        if !is_place && mutable {
            self.error(
                "S11",
                "cannot borrow a temporary value with '&mut': what is written to it would be \
                 lost; put it in a 'let mut' first",
                operand.span,
            );
            self.expr(operand);
            self.record(arg.id, Type::Error);
            return None;
        }
        let mut t = if is_place {
            self.place(operand, mutable, false)
        } else {
            self.value(operand)
        };
        if matches!(t, Type::Closure(_)) {
            t = self.as_value(operand, t);
        }
        if let Some(shared) = self.shared_place(operand) {
            self.error(
                "W6",
                format!(
                    "cannot borrow {shared}: another processor may change it; copy it into a \
                     'let' first"
                ),
                operand.span,
            );
            self.record(arg.id, Type::Error);
            return None;
        }
        if matches!(t, Type::Ref { .. }) {
            self.error(
                "S11",
                "cannot borrow a reference; pass it directly, or borrow what it points to with \
                 '&*' or '&mut *'",
                operand.span,
            );
            t = Type::Error;
        }
        let actual = if t.is_lenient() {
            Type::Error
        } else {
            Type::Ref {
                inner: Arc::new(t),
                mutable,
            }
        };
        self.record(arg.id, actual.clone());
        borrows.extend(self.borrowed_place(operand).map(|place| Borrow {
            place,
            mutable,
            span: arg.span,
            is_capture: false,
        }));
        if mutable {
            self.check_not_iterated(operand, "borrow '&mut'", arg.span);
        }
        Some(actual)
    }

    /// Report a reference that isn't what the parameter takes.
    fn check_reference(&mut self, actual: &Type, expected: &Type, span: Span) {
        let Type::Ref { inner, mutable } = actual else {
            return; // already reported
        };
        let message = match expected {
            t if t.is_lenient() => return,
            Type::Ref {
                inner: wanted,
                mutable: must,
            } => {
                let null = **inner == Type::Null && wanted.is_nullable();
                if inner != wanted && !inner.is_lenient() && !null {
                    format!("expected {expected}, found {actual}")
                } else if *must && !mutable {
                    format!("expected {expected}, found {actual}; borrow with '&mut'")
                } else {
                    return;
                }
            }
            _ => {
                let tokens = &self.program.tokens;
                let name = tokens
                    .iter()
                    .find(|t| t.span == span && t.kind == TokenKind::Ident);
                let hint = name.map_or_else(String::new, |t| value_of(&t.text, inner));
                format!("expected {}, found a reference {actual}{hint}", a(expected))
            }
        };
        self.error("S11", message, span);
    }
}
