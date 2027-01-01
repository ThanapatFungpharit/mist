//! Which version of a function of a type a call means (SEMANTICS.md S52).

use super::calls::Site;
use super::generics::Arguments;
use super::{Checker, a};
use crate::semantics::analysis::{FunctionSig, TypeArgument};
use crate::semantics::catalog::{Operation, function, method, property};
use crate::semantics::layers::{Version, Viewer};
use crate::semantics::types::Type;
use crate::source::{Rule, Span};
use crate::syntax::ast::{
    Expr, ExprKind, Function, Generic, Item, NodeId, SELF, TypeExpr, TypeKind, member_path,
};
use crate::syntax::parser::{OPERATOR, library_module_with};
use crate::syntax::printer::type_text;
use crate::syntax::tokens::Str;

/// A function that a call may mean.
#[derive(Clone)]
pub(super) enum Target<'a> {
    Program(FunctionSig),
    Generic((&'a Item, &'a Function), Arguments),
    /// One of the game's, which is below all others.
    Game(&'static Operation),
}

impl Target<'_> {
    /// How many parameters it has, with its `self`.
    pub fn parameters(&self) -> usize {
        match self {
            Target::Program(sig) => sig.params.len(),
            Target::Generic((_, f), _) => f.params.len(),
            Target::Game(op) => op.params.len() + usize::from(op.receiver.is_some()),
        }
    }

    pub fn takes_self(&self) -> bool {
        match self {
            Target::Program(sig) => sig.params.first().is_some_and(|(n, _)| **n == *SELF),
            Target::Generic((_, f), _) => Checker::takes_self(f),
            Target::Game(op) => op.receiver.is_some(),
        }
    }
}

/// What a parameter takes, as far as that can tell versions apart.
enum Takes {
    /// Any of these types.
    Types(Vec<Type>),
    /// What `print` takes.
    Text,
    /// A function.
    Function,
    /// A type that has these traits. By reference, if `Some`: and whether to change it.
    Open(Vec<Str>, Option<bool>),
}

/// What an argument is, before a version is chosen.
enum Tried {
    Type(Type),
    Function,
    /// An f-string, which only what prints takes.
    Text,
    /// It has an error, or its type depends on what it is given to.
    Unknown,
}

/// How a function is called, which says what is among its arguments.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Way {
    /// `Position::new(…)`: all of them.
    Path,
    /// `p.shift(…)`: not what it is called on.
    Method,
    /// `p + q`: as a method, but the right side is borrowed without a `&`.
    Operator,
}

/// A parameter: its name, whether it can be left out, and what it takes.
type Parameter = (Str, bool, Takes);

impl<'a> Checker<'a> {
    pub(super) fn viewer(&self) -> Viewer<'_> {
        Viewer {
            file: self.file,
            function: &self.body,
        }
    }

    /// The functions `name` of the type called `base`, the topmost first. `t` is the type
    /// with its arguments, if they are known.
    pub(super) fn versions(&self, base: &str, t: Option<&Type>, name: &str) -> Vec<Target<'a>> {
        self.versions_that(base, t, name, |_| true)
    }

    /// The versions of the operator `name` that `t` has on its left, or on its right
    /// (S45), the topmost first.
    pub(super) fn operators(&self, t: &Type, name: &str, is_right: bool) -> Vec<Target<'a>> {
        if *t == Type::Number {
            return Vec::new(); // they have the game's
        }
        let is_it = |f: &Function| f.is_operator && f.is_on_right() == is_right;
        self.versions_that(&self.base_name(t), Some(t), name, is_it)
    }

    fn versions_that(
        &self,
        base: &str,
        t: Option<&Type>,
        name: &str,
        is_right: impl Fn(&Function) -> bool,
    ) -> Vec<Target<'a>> {
        let mut seen = self.layers.seen(base, name, self.viewer());
        seen.retain(|v| is_right(v.function));
        let known = t.map(|t| self.arguments_of(t));
        let mut targets: Vec<Target> = seen
            .into_iter()
            .filter_map(|v| self.target(&v, t, known.as_deref()))
            .collect();
        let written_out = match t {
            Some(t) => self.trait_function(t, name),
            None => self.written_out(base, name).map(|f| (f, Arguments::new())),
        };
        let written_out = written_out.filter(|((_, f), _)| is_right(f));
        targets.extend(written_out.map(|(f, found)| {
            let made = t.map(|t| member_path(&t.to_string(), name));
            let made = made.and_then(|path| self.result.functions.get(&path));
            match made.filter(|_| f.1.generics.own().is_empty()) {
                Some(sig) => Target::Program(sig.clone()),
                None => Target::Generic(f, found),
            }
        }));
        targets
    }

    fn target(
        &self,
        version: &Version<'a>,
        t: Option<&Type>,
        args: Option<&[TypeArgument]>,
    ) -> Option<Target<'a>> {
        let f = version.function;
        if f.generics.params.is_empty() {
            let sig = self.result.functions.get(&f.name);
            // One declared twice has an error.
            let sig = sig.filter(|sig| sig.node == Some(version.item.id));
            return sig.cloned().map(Target::Program);
        }
        if let Some(t) = t
            && f.generics.own().is_empty()
            && let Some(sig) =
                (self.result.functions).get(&member_path(&t.to_string(), f.path_end()))
        {
            return Some(Target::Program(sig.clone()));
        }
        let names = f.generics.params[..f.generics.outer].iter();
        let found = names
            .map(|g| g.name.clone())
            .zip(args.into_iter().flatten().cloned())
            .collect();
        Some(Target::Generic((version.item, f), found))
    }

    /// The functions `name` that a value of the type `t` can be called with, also the
    /// game's.
    pub(super) fn methods(&self, t: &Type, name: &str) -> Vec<Target<'a>> {
        let mut found = self.versions(&self.base_name(t), Some(t), name);
        found.extend(method(t, name).map(Target::Game));
        found
    }

    /// Reports what is wrong with the functions `f` that an `impl` block for the type `name`
    /// adds: one that the type has already needs `overload`, which needs one.
    pub(super) fn check_layer(&mut self, name: &Str, item: &Item, f: &Function) {
        let own = f.own_name();
        let path = member_path(name, own);
        let t = Type::builtin(name);
        let of_game = t.as_ref().is_some_and(|t| method(t, own).is_some());
        let below = self.layers.below(name, f, self.file);
        let is_there = of_game
            || function(&path).is_some()
            // An overload without a base has the error itself (S15).
            || below.iter().any(|v| f.overload || !v.function.overload)
            // Without `overload`, what gives it the trait has the error (S43).
            || f.overload && self.written_out(name, own).is_some();
        let message = if f.overload && !is_there {
            let everyone = Viewer {
                file: self.file,
                function: "",
            };
            let is_above = self.layers.seen(name, own, everyone).len() > 1;
            if is_above {
                format!("'{path}' is declared after this 'overload', which goes on top of it")
            } else {
                let hint = match self.unseen_in(name, own) {
                    Some(module) => format!("; '{module}' has one: import it"),
                    None => format!(": write '{}' for a new one", f.keyword()),
                };
                let kind = if f.is_operator { OPERATOR } else { "function" };
                let shown = f.written_name();
                format!("'{name}' has no {kind} '{shown}' that this could overload{hint}")
            }
        } else if !f.overload && is_there {
            if self.is_of_trait_below(name, item, f) {
                return;
            }
            already_has(name, if of_game { "method" } else { "function" }, f)
        } else {
            return;
        };
        self.error("S52", message, item.span);
    }

    /// Whether `f`, which the library gives the type `owner`, has the name of a function
    /// that a trait gives it, which is reported there: the library is read last, and a
    /// trait's function can't be an overload (S43).
    pub(super) fn is_of_trait_below(&mut self, owner: &str, item: &Item, f: &Function) -> bool {
        let own = f.own_name();
        let of_trait = self.layers.of_trait(owner, own);
        let of_trait = of_trait.filter(|_| self.program.is_library(item.span.file));
        if let Some(span) = of_trait {
            let message = format!(
                "'{owner}' has a function '{own}' already: give the one of the trait another name"
            );
            self.error("S43", message, span);
        }
        of_trait.is_some()
    }

    /// A module of the program that has a function `name` for the type `owner`, which this
    /// file doesn't import.
    fn unseen_in(&self, owner: &str, name: &str) -> Option<Str> {
        let unseen = self.layers.unseen(owner, name, self.file);
        let file = unseen.first()?.item.span.file as usize;
        let module = &self.program.files[file].module;
        (!module.is_empty()).then(|| module.clone())
    }

    /// Whether the type `owner` has versions of its function `name` that this file doesn't
    /// see, or may have.
    pub(super) fn may_have_more(&self, owner: &str, name: &str) -> bool {
        self.has_lost_import() || self.unseen_in(owner, name).is_some()
    }

    /// Reports that a type lacks a function, unless a module that couldn't be read may
    /// have it (S15).
    pub(super) fn lacks_function(&mut self, rule: Rule, message: String, span: Span) {
        if !self.has_lost_import() {
            self.error(rule, message, span);
        }
    }

    /// What to add to an error about a function of a type that a module could give.
    pub(super) fn import_hint(&self, owner: &str, name: &str) -> String {
        let seen = self.unseen_in(owner, name).map(|module| module.to_string());
        // The program may not import it at all. Its own types have other names.
        let is_builtin = Type::builtin(owner).is_some() && self.trying == 0;
        let module = seen.or_else(|| {
            let found = library_module_with(owner, name).filter(|_| is_builtin)?;
            let is_there = self.program.library.iter().any(|(_, own)| **own == *found);
            (!is_there).then_some(found)
        });
        match module {
            Some(module) => format!("; the module '{module}' has one: write 'import {module};'"),
            None => String::new(),
        }
    }

    /// The version that a call means: the topmost that takes its arguments. `None` with an
    /// error if none does.
    pub(super) fn chosen(
        &mut self,
        site: Site,
        (owner, name): (&str, &str),
        mut targets: Vec<Target<'a>>,
        way: Way,
        args: &'a [Expr],
    ) -> Option<Target<'a>> {
        if targets.len() < 2 && !self.may_have_more(owner, name) {
            return targets.pop();
        }
        let is_method = way != Way::Path;
        let known = if self.trying > 0 {
            self.chosen.get(&site.id).copied()
        } else {
            self.chosen.remove(&site.id)
        };
        match known {
            Some(Some(n)) => return Some(targets.swap_remove(n)),
            Some(None) if self.trying > 0 => {
                self.has_tried_error = true;
                return None;
            }
            _ => {}
        }
        let params: Vec<Vec<Parameter>> = targets
            .iter()
            .map(|t| self.parameters_of(t, is_method, site.span))
            .collect();
        let placed: Vec<Option<Vec<usize>>> =
            params.iter().map(|params| placed(params, args)).collect();
        let mut fitting: Vec<usize> = (0..targets.len())
            .filter(|&n| placed[n].is_some())
            .collect();
        let mut types = Vec::new();
        if fitting.len() > 1 {
            types = args.iter().map(|arg| self.tried(arg.given())).collect();
            fitting.retain(|&n| {
                let at = placed[n].as_ref().expect("one that fits");
                let mut each = at.iter().zip(&types);
                each.all(|(&at, tried)| self.fits(&params[n][at].2, tried, way, site.span))
            });
        }
        let is_unknown = types.iter().any(|t| matches!(t, Tried::Unknown));
        if is_unknown && fitting.len() > 1 {
            fitting.retain(|&n| {
                let at = placed[n].as_ref().expect("one that fits");
                let mut each = at.iter().zip(args).zip(&types);
                each.all(|((&at, arg), tried)| {
                    !matches!(tried, Tried::Unknown)
                        || self.takes_as(&params[n][at].2, arg.given(), way, site.span)
                })
            });
            if fitting.is_empty() {
                // The argument has an error of its own, which is the only one (S15).
                if self.trying > 0 {
                    self.chosen.insert(site.id, None);
                }
                self.check_all(args);
                return None;
            }
        }
        if self.trying > 0 {
            self.chosen.insert(site.id, fitting.first().copied());
        }
        let Some(&n) = fitting.first() else {
            let what = if types.is_empty() {
                format!("{} argument(s)", args.len())
            } else {
                let shown = types.iter().map(|t| match t {
                    Tried::Type(t) => a(t),
                    Tried::Function => "a function".to_owned(),
                    Tried::Text => "a text".to_owned(),
                    Tried::Unknown => "a value".to_owned(),
                });
                shown.collect::<Vec<_>>().join(", ")
            };
            let lacks_borrow = (0..targets.len()).any(|n| {
                let mut each = placed[n].iter().flatten().zip(&types);
                placed[n].is_some()
                    && !types.is_empty()
                    && each.all(|(&at, tried)| {
                        let takes = &params[n][at].2;
                        self.fits(takes, tried, Way::Operator, site.span)
                    })
            });
            let borrow = if lacks_borrow {
                "; one takes a borrow: write '&' before the argument"
            } else {
                ""
            };
            let versions: Vec<String> = (targets.iter().rev())
                .map(|t| format!("'{name}({})'", shown_parameters(t, is_method)))
                .collect();
            let message = format!(
                "no version of '{}' takes {what}: it has {}{borrow}{}",
                member_path(owner, name),
                versions.join(", "),
                self.import_hint(owner, name)
            );
            if !self.has_lost_import() {
                self.error("S52", message, site.span);
            }
            self.check_all(args);
            return None;
        };
        Some(targets.swap_remove(n))
    }

    fn parameters_of(
        &mut self,
        target: &Target<'a>,
        is_method: bool,
        span: Span,
    ) -> Vec<Parameter> {
        let skipped = usize::from(is_method);
        match target {
            Target::Program(sig) => {
                let required = sig.required();
                let params = sig.params.iter().enumerate().skip(skipped);
                params
                    .map(|(n, (name, t))| {
                        let takes = match t {
                            Type::Closure(_) => Takes::Function,
                            t => Takes::Types(vec![t.clone()]),
                        };
                        (name.clone(), n >= required, takes)
                    })
                    .collect()
            }
            Target::Generic((_, f), found) => {
                let generics = self.parameters(f);
                let params = f.params.iter().skip(skipped);
                params
                    .map(|p| {
                        let takes = match self.settled(&f.name, &p.ty, &generics, found, span) {
                            _ if matches!(p.ty.kind, TypeKind::Function { .. }) => Takes::Function,
                            Some(t) => Takes::Types(vec![t]),
                            None => open(&p.ty, &generics),
                        };
                        (p.name.clone(), p.default.is_some(), takes)
                    })
                    .collect()
            }
            Target::Game(op) => {
                let required = op.params.len() - op.optional;
                let is_free = matches!(op.method(), "sensor" | "set_prop" | "sync");
                let params = op.params.iter().enumerate();
                params
                    .map(|(n, (name, types))| {
                        let takes = if is_free {
                            Takes::Open(Vec::new(), None)
                        } else if types.is_empty() {
                            Takes::Text
                        } else {
                            Takes::Types(types.clone())
                        };
                        ((*name).into(), n >= required, takes)
                    })
                    .collect()
            }
        }
    }

    /// What an argument is, without a word of what is wrong with it: it is checked again
    /// for the version that is chosen.
    /// Whether `arg`, whose type depends on what it is given to if it has one, is what a
    /// parameter `takes`.
    fn takes_as(&mut self, takes: &Takes, arg: &'a Expr, way: Way, span: Span) -> bool {
        let Takes::Types(types) = takes else {
            return false;
        };
        types.iter().any(|expected| {
            let expected = match way {
                Way::Operator => expected.referent(),
                _ => expected,
            };
            let (t, has_error) = self.tried_type(arg, Some(expected.clone()));
            !has_error && self.fits(takes, &Tried::Type(t), way, span)
        })
    }

    /// The type of `arg` where `expected` is asked for, and whether it has an error.
    fn tried_type(&mut self, arg: &'a Expr, expected: Option<Type>) -> (Type, bool) {
        let (hint, lent) = (self.hint.take(), self.lent.take());
        let calls = self.unit_calls.len();
        let found =
            self.tried_with(|checker| checker.argument_type(arg, expected, &mut Vec::new()));
        self.unit_calls.truncate(calls);
        self.hint = hint;
        self.lent = lent;
        found
    }

    fn tried(&mut self, arg: &'a Expr) -> Tried {
        if self.is_function(arg) {
            return Tried::Function;
        }
        if matches!(arg.kind, ExprKind::Format(_)) {
            return Tried::Text;
        }
        let (t, has_error) = self.tried_type(arg, None);
        if !has_error && !t.is_lenient() {
            return Tried::Type(t);
        }
        match &arg.kind {
            // `sensor(@health)`
            ExprKind::Constant(name) if property(name).is_some() => Tried::Type(Type::Property),
            _ => Tried::Unknown,
        }
    }

    fn fits(&mut self, takes: &Takes, tried: &Tried, way: Way, span: Span) -> bool {
        let t = match tried {
            Tried::Unknown => return true,
            Tried::Function => return matches!(takes, Takes::Function),
            Tried::Text => return matches!(takes, Takes::Text),
            Tried::Type(t) => t,
        };
        let is_lent = way == Way::Operator;
        match takes {
            Takes::Function => false,
            // `print_char(…)`, which gives nothing, prints in its place.
            Takes::Text => *t == Type::Unit || self.can_print(t, span),
            Takes::Types(types) => types.iter().any(|expected| {
                is_given(expected, t) || is_lent && expected.referent() == t.referent()
            }),
            Takes::Open(traits, lent) => {
                let is_right = match (lent, t) {
                    _ if is_lent => true,
                    (Some(true), Type::Ref { mutable, .. }) => *mutable,
                    (Some(false), Type::Ref { .. }) => true,
                    (Some(_), _) | (None, Type::Ref { .. }) => false,
                    (None, _) => true,
                };
                is_right && traits.iter().all(|of| self.has_trait(t.referent(), of))
            }
        }
    }

    /// The type of what is on the right of the operator `node`, if one may belong to it.
    /// It may be an error, which leaves open what the operator calls.
    pub(super) fn right_type(&mut self, node: NodeId, name: &str, right: &'a Expr) -> Option<Type> {
        if !self.layers.has_right(name) {
            return None;
        }
        let known = if self.trying > 0 {
            self.on_right.get(&node).cloned()
        } else {
            self.on_right.remove(&node)
        };
        let t = known.unwrap_or_else(|| self.tried_type(right, None).0.referent().clone());
        if self.trying > 0 {
            self.on_right.insert(node, t.clone());
        }
        Some(t)
    }

    /// The operator that `left name right` calls if it is one of `t`, the type on the right
    /// (S45): one that takes the left side, whose own operators don't take the right one.
    pub(super) fn right_operator(
        &mut self,
        (left, name, t): (&Type, &str, &Type),
        span: Span,
    ) -> Option<Target<'a>> {
        let mut others = self.operators(t, name, true).into_iter();
        let given = Tried::Type(left.clone());
        let target = others.find(|o| self.has_operand(o, 0, &given, span))?;
        let own = self.operators(left, name, false);
        let given = Tried::Type(t.clone());
        let is_own = own.iter().any(|o| self.has_operand(o, 1, &given, span));
        (!is_own).then_some(target)
    }

    /// Whether the operator `target` takes `given` as its operand `at`.
    fn has_operand(&mut self, target: &Target<'a>, at: usize, given: &Tried, span: Span) -> bool {
        let params = self.parameters_of(target, false, span);
        let takes = params.get(at).map(|(_, _, takes)| takes);
        takes.is_some_and(|takes| self.fits(takes, given, Way::Operator, span))
    }
}

fn write_overload(f: &Function) -> String {
    format!(": write 'overload {}' to add a version of it", f.keyword())
}

/// The error about a function that a type has already.
pub(super) fn already_has(owner: &str, kind: &str, f: &Function) -> String {
    let kind = if f.is_operator {
        "an operator".to_owned()
    } else {
        format!("a {kind}")
    };
    let (shown, write) = (f.written_name(), write_overload(f));
    format!("'{owner}' has {kind} '{shown}' already{write}")
}

/// Whether a parameter of the type `expected` can be given a `t`.
fn is_given(expected: &Type, t: &Type) -> bool {
    match (expected, t) {
        _ if expected.is_lenient() => true,
        (
            Type::Ref { inner, mutable },
            Type::Ref {
                inner: own,
                mutable: is_mutable,
            },
        ) => inner == own && (*is_mutable || !mutable),
        (_, Type::Null) => expected.is_nullable(),
        _ => expected == t,
    }
}

/// What a parameter takes whose type depends on the call.
fn open(t: &TypeExpr, generics: &[Generic]) -> Takes {
    let (t, lent) = match &t.kind {
        TypeKind::Ref { inner, mutable } => (&**inner, Some(*mutable)),
        _ => (t, None),
    };
    let traits = match &t.kind {
        TypeKind::Named { name, args } if args.is_empty() => {
            let own = generics.iter().find(|g| g.name == *name);
            own.map_or_else(Vec::new, |g| {
                g.bounds.iter().map(|(n, _)| n.clone()).collect()
            })
        }
        _ => Vec::new(),
    };
    Takes::Open(traits, lent)
}

/// The parameter that each argument is for. `None` if they aren't for these.
fn placed(params: &[Parameter], args: &[Expr]) -> Option<Vec<usize>> {
    let mut at = Vec::new();
    for (n, arg) in args.iter().enumerate() {
        let place = match arg.parameter() {
            Some(name) => params.iter().position(|(p, ..)| *p == *name)?,
            None => n,
        };
        if place >= params.len() || at.contains(&place) {
            return None;
        }
        at.push(place);
    }
    let mut left = params.iter().enumerate().filter(|(n, _)| !at.contains(n));
    left.all(|(_, (_, optional, _))| *optional).then_some(at)
}

/// The parameters of a function as an error lists them.
fn shown_parameters(target: &Target, is_method: bool) -> String {
    let skipped = usize::from(is_method);
    let params: Vec<String> = match target {
        Target::Program(sig) => {
            let params = sig.params.iter().skip(skipped);
            params.map(|(name, t)| format!("{name}: {t}")).collect()
        }
        Target::Generic((_, f), _) => {
            let params = f.params.iter().skip(skipped);
            params
                .map(|p| format!("{}: {}", p.name, type_text(&p.ty)))
                .collect()
        }
        Target::Game(op) => {
            let params = op.params.iter();
            params
                .map(|(name, types)| match &types[..] {
                    [] => (*name).to_owned(),
                    types => {
                        let types: Vec<String> = types.iter().map(Type::to_string).collect();
                        format!("{name}: {}", types.join(" or "))
                    }
                })
                .collect()
        }
    };
    params.join(", ")
}
