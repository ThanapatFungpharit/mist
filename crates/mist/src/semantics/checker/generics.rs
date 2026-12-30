//! Generic functions and structs (SEMANTICS.md S29).
//!
//! A generic function is checked once for each list of type arguments that it is
//! called with: as an instance, a function of its own, whose tree is parsed from
//! the same tokens again, so that it has nodes of its own. The names of the
//! parameters stand for the arguments through an [`Env`], not by substitution.

use std::rc::Rc;

use indexmap::IndexMap;

use super::calls::Site;
use super::overloads::{Target, Way};
use super::{Checker, Scope, quote_all};
use crate::numbers::{Number, short_text};
use crate::semantics::analysis::{
    Binding, BindingKind, FunctionSig, Origin, StructInfo, TypeArgument,
};
use crate::semantics::constants::{Constant, Known, Unknown};
use crate::semantics::types::Type;
use crate::source::Span;
use crate::syntax::ast::{
    Expr, FieldInit, Function, Generic, Item, ItemKind, Path, SELF, Struct, TypeArg, TypeExpr,
    TypeKind, member_path, value_field,
};
use crate::syntax::parser::{VEC, instance};
use crate::syntax::tokens::Str;
use crate::syntax::walk::{Node, walk};

/// The most instances a program has. One that calls itself with ever larger types
/// would never end.
const MAX_INSTANCES: usize = 1000;
/// The only built-in type with type parameters (S44).
pub(super) const ARRAY: &str = "Array";
/// The longest name of an instance, for the same reason.
const MAX_NAME: usize = 1000;

/// The arguments that a call has given so far, by parameter.
pub(super) type Arguments = IndexMap<Str, TypeArgument>;

/// What the names of type parameters stand for in the body being checked.
#[derive(Default)]
pub(super) struct Env {
    /// The file of the generic declaration.
    pub file: usize,
    pub args: Arguments,
    /// Those that are numbers, as constants.
    pub scope: Scope,
    /// The instance, for its errors.
    pub instance: Option<Str>,
    /// Where the program first asked for it. What is wrong with an instance of the
    /// library is told there (SEMANTICS.md S31).
    pub asked: Span,
}

/// The generic declarations of the program.
#[derive(Default)]
pub(super) struct Generics<'a> {
    pub functions: IndexMap<Str, (&'a Item, &'a Function)>,
    pub structs: IndexMap<Str, (&'a Item, &'a Struct)>,
}

/// `Stack<number, 8>`.
fn instance_name(name: &str, args: &[TypeArgument]) -> Str {
    if args.is_empty() {
        return name.into();
    }
    let args: Vec<String> = args.iter().map(ToString::to_string).collect();
    format!("{name}<{}>", args.join(", ")).into()
}

/// An instance's name for a message, which one with large types would drown.
pub fn shortened(name: &str) -> String {
    const LONGEST: usize = 80;
    match name.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}…", &name[..end]),
        None => name.to_owned(),
    }
}

/// The variants of the enum that `s` stands for, if it stands for one (S33).
pub(super) fn variants_of(s: &Struct) -> Option<IndexMap<Str, usize>> {
    (!s.variants.is_empty()).then(|| s.variants.iter().cloned().collect())
}

fn kind_of(s: &Struct) -> &'static str {
    if s.variants.is_empty() {
        "struct"
    } else {
        "enum"
    }
}

impl<'a> Checker<'a> {
    // Declarations.

    /// Report names that can't stand for a type or a number.
    pub(super) fn check_generics(&mut self, list: &[Generic]) {
        for (n, g) in list.iter().enumerate() {
            let message = if list[..n].iter().any(|other| other.name == g.name) {
                format!("type parameter '{}' is declared twice", g.name)
            } else if Type::builtin(&g.name).is_some() || matches!(&*g.name, "Array" | VEC) {
                format!("'{}' is a built-in type", g.name)
            } else {
                continue;
            };
            self.error("S1", message, g.span);
        }
    }

    pub(super) fn generic_function(&mut self, item: &'a Item, f: &'a Function) {
        self.check_generics(f.generics.written());
        self.generic.functions.insert(f.name.clone(), (item, f));
    }

    /// The parameters that a function leaves open: whether each is a number is up
    /// to its type's declaration for those of its `impl` block.
    pub(super) fn parameters(&self, f: &Function) -> Vec<Generic> {
        let mut list = f.generics.params.clone();
        if let Some(owner) = &f.owner
            && **owner == *ARRAY
            && f.generics.outer == 2
        {
            list[1].is_const = true;
        } else if let Some(owner) = &f.owner
            && let Some((_, s)) = self.generic.structs.get(owner)
        {
            for (g, declared) in list[..f.generics.outer].iter_mut().zip(&s.generics) {
                g.is_const = declared.is_const;
            }
        }
        list
    }

    // Environments.

    /// The binding of a name that isn't the body's own: a constant, a link, or the
    /// number that a type parameter stands for.
    pub(super) fn outer_scope(&self) -> Scope {
        let mut scope = self.globals().clone();
        scope.extend(self.env.scope.iter().map(|(name, id)| (name.clone(), *id)));
        scope
    }

    fn new_env(
        &mut self,
        args: Arguments,
        params: &[Generic],
        instance: Str,
        declaration: Span,
        asked: Span,
    ) -> Rc<Env> {
        let mut scope = Scope::default();
        for g in params {
            let Some(TypeArgument::Number(n)) = args.get(&g.name) else {
                continue;
            };
            let value = Constant::Number(Number::Int(*n));
            let id = self.bind(Binding {
                name: g.name.clone(),
                ty: Type::Number,
                kind: BindingKind::Const,
                mutable: false,
                declared_without_value: false,
                node: g.id,
                span: g.span,
            });
            self.result.constants.insert(id, value);
            scope.insert(g.name.clone(), id);
        }
        Rc::new(Env {
            file: declaration.file as usize,
            args,
            scope,
            instance: Some(instance),
            asked: self.told_at(asked),
        })
    }

    /// `check`, with the names of `env`, outside the body being checked.
    pub(super) fn within<T>(&mut self, env: Rc<Env>, check: impl FnOnce(&mut Self) -> T) -> T {
        let file = std::mem::replace(&mut self.file, env.file);
        let env = std::mem::replace(&mut self.env, env);
        let scopes = std::mem::take(&mut self.scopes);
        let hint = self.hint.take();
        let found = check(self);
        self.file = file;
        self.env = env;
        self.scopes = scopes;
        self.hint = hint;
        found
    }

    /// Check the instances that calls have asked for, and those that these ask for.
    pub(super) fn check_instances(&mut self) {
        while let Some((item, env)) = self.queue.pop_front() {
            if let ItemKind::Function(f) = &item.kind {
                self.within(env, |checker| checker.function(item, f));
            }
        }
        self.field_defaults();
    }

    // Type arguments.

    /// The arguments written for `params`, or `None` with an error.
    fn type_arguments(
        &mut self,
        name: &str,
        params: &[Generic],
        args: &[TypeArg],
        span: Span,
    ) -> Option<Vec<TypeArgument>> {
        if args.len() != params.len() {
            let names: Vec<&str> = params.iter().map(|g| &*g.name).collect();
            let message = if params.is_empty() {
                format!("'{name}' does not take type arguments")
            } else {
                format!(
                    "'{name}<{}>' takes {} type argument(s), but {} were given",
                    names.join(", "),
                    params.len(),
                    args.len()
                )
            };
            self.error("S29", message, span);
            return None;
        }
        let mut found = Vec::new();
        for (g, arg) in params.iter().zip(args) {
            found.push(self.type_argument(g, arg, span));
        }
        found.into_iter().collect()
    }

    fn type_argument(&mut self, g: &Generic, arg: &TypeArg, span: Span) -> Option<TypeArgument> {
        let (message, span) = match arg {
            TypeArg::Size(n) if g.is_const => return Some(TypeArgument::Number(*n)),
            TypeArg::Length(length) if g.is_const => {
                let n = self.calculated(length, span)?;
                if n.is_integer() {
                    return Some(TypeArgument::Number(n.trunc()));
                }
                let n = short_text(n.to_f64());
                (
                    format!("'{}' stands for a whole number, not {n}", g.name),
                    span,
                )
            }
            TypeArg::Length(_) => (format!("'{}' is a type, not a number", g.name), span),
            TypeArg::Size(n) => (
                format!("'{}' is a type, not a number: found {n}", g.name),
                span,
            ),
            TypeArg::Type(t) if g.is_const => {
                let value = match &t.kind {
                    TypeKind::Named { name, args } if args.is_empty() => self.outer_constant(name),
                    _ => None,
                };
                match value {
                    Some(Ok(Constant::Number(n))) if n.is_integer() => {
                        return Some(TypeArgument::Number(n.trunc()));
                    }
                    Some(Err(Unknown::Wrong)) => return None,
                    None if let TypeKind::Named { name, .. } = &t.kind
                        && let Some(count) = self.values_of(name, t.span) =>
                    {
                        return count.map(|n| TypeArgument::Number(n.into()));
                    }
                    _ => {
                        let message =
                            format!("'{}' stands for a whole number or a constant", g.name);
                        (message, t.span)
                    }
                }
            }
            TypeArg::Type(t) => {
                let t = self.resolve_type(t, false);
                return (!t.is_lenient()).then_some(TypeArgument::Type(t));
            }
        };
        self.error("S29", message, span);
        None
    }

    /// The value of a constant or a number parameter, if `name` is one.
    pub(super) fn outer_constant(&self, name: &str) -> Option<Known> {
        let id = self
            .env
            .scope
            .get(name)
            .or_else(|| self.globals().get(name))?;
        let is_constant = self.result.binding(*id).kind == BindingKind::Const;
        // One without a value has an error.
        is_constant.then(|| self.value_of(*id))
    }

    // Structs.

    /// `Stack<number, 8>`, written as a type.
    pub(super) fn named_instance(&mut self, name: &Str, args: &[TypeArg], span: Span) -> Type {
        let (_, s) = self.generic.structs[name];
        match self.type_arguments(name, &s.generics, args, span) {
            Some(args) => self.struct_instance(name, args, span),
            None => Type::Error,
        }
    }

    pub(super) fn struct_instance(
        &mut self,
        name: &Str,
        args: Vec<TypeArgument>,
        span: Span,
    ) -> Type {
        let own = instance_name(name, &args);
        if self.result.structs.contains_key(&own) {
            return Type::Struct(own);
        }
        let (item, s) = self.generic.structs[name];
        if !self.meets_bounds(name, &s.generics, &args, span) || self.is_too_large(name, &own, span)
        {
            return Type::Error;
        }
        let names = s.generics.iter().map(|g| g.name.clone());
        let env = self.new_env(
            names.zip(args.iter().cloned()).collect(),
            &s.generics,
            own.clone(),
            item.span,
            span,
        );
        // First without fields: they may name it.
        let info = StructInfo {
            fields: IndexMap::new(),
            node: Some(item.id),
            origin: Some(Origin {
                name: name.clone(),
                args,
            }),
            variants: variants_of(s),
            defaults: IndexMap::new(),
        };
        self.result.structs.insert(own.clone(), info);
        let fields = self.within(env.clone(), |checker| {
            checker.made_once(|checker| checker.declared_fields(s))
        });
        self.leave_defaults(&own, s, env);
        self.result.structs[&own].fields = fields;
        if self.is_collected && self.contains_itself(&own) {
            let message = format!("{} '{own}' contains itself", kind_of(s));
            self.made_once(|checker| checker.error("SEMANTICS.md §2.2", message, span));
        }
        Type::Struct(own)
    }

    /// Report an instance that is one too many. Whether it is.
    fn is_too_large(&mut self, name: &str, instance: &str, span: Span) -> bool {
        self.instances += 1;
        let is_large = self.instances > MAX_INSTANCES || instance.len() > MAX_NAME;
        if is_large && !std::mem::replace(&mut self.is_endless, true) {
            let message = format!("'{name}' is used with ever larger types, or too many of them");
            self.made_once(|checker| checker.error("S29", message, span));
        }
        is_large
    }

    fn contains_itself(&self, name: &Str) -> bool {
        let mut stack = vec![name];
        let mut seen = vec![name];
        while let Some(at) = stack.pop() {
            for t in self.result.structs[at].fields.values() {
                let Some(inner) = super::declarations::contained(t) else {
                    continue;
                };
                if inner == name {
                    return true;
                }
                if !seen.contains(&inner) {
                    seen.push(inner);
                    stack.push(inner);
                }
            }
        }
        false
    }

    /// `Stack { items, len: 0 }`, of a generic struct: its type arguments come from
    /// the type that is expected, or else from its fields. Gives the name of the
    /// instance and the types of the values, which are then checked.
    pub(super) fn literal_instance(
        &mut self,
        expr: &Expr,
        name: &Str,
        (fields, base): (&'a [FieldInit], Option<&Type>),
        hint: Option<&Type>,
    ) -> Result<Str, Type> {
        // It is of the type of what has the rest.
        let hint = base.or(hint);
        if let Some(Type::Struct(own)) = hint
            && self.result.structs[own]
                .origin
                .as_ref()
                .is_some_and(|o| o.name == *name)
        {
            return Ok(own.clone());
        }
        let (_, s) = self.generic.structs[name];
        let mut found = Arguments::new();
        let mut types = Vec::new();
        for f in fields {
            let declared = s.fields.iter().find(|d| d.name == f.name).map(|d| &d.ty);
            let expected =
                declared.and_then(|t| self.settled(name, t, &s.generics, &found, expr.span));
            self.hint = expected;
            let t = self.value(&f.value);
            if let Some(declared) = declared {
                self.unify(declared, &t, &s.generics, &mut found);
            }
            types.push(t);
        }
        let Some(args) = self.settle(name, &s.generics, &found, &types, expr.span) else {
            return Err(Type::Error);
        };
        match self.struct_instance(name, args, expr.span) {
            Type::Struct(own) => {
                self.check_fields(expr, &own, (fields, None), Some(&types));
                Err(Type::Struct(own))
            }
            t => Err(t),
        }
    }

    // Enums whose variants hold values (S33).

    /// Whether `name` is an enum whose variants hold values, or an instance of one.
    pub(super) fn is_values_enum(&self, name: &str) -> bool {
        let is_generic = |(_, s): &(_, &Struct)| !s.variants.is_empty();
        (self.result.structs.get(name)).is_some_and(|s| s.variants.is_some())
            || self.generic.structs.get(name).is_some_and(is_generic)
    }

    /// How many values the variant holds, if it is one of an enum whose variants hold
    /// some and that can be named here.
    pub(super) fn held_by(&self, name: &str, variant: &str) -> Option<usize> {
        if self.is_hidden_type(name) {
            return None;
        }
        if let Some((_, s)) = self.generic.structs.get(name) {
            let mut variants = s.variants.iter();
            return variants.find(|(v, _)| **v == *variant).map(|(_, n)| *n);
        }
        let variants = self.result.structs.get(name)?.variants.as_ref()?;
        variants.get(variant).copied()
    }

    /// `Option::<number>::Some(1)`, if the path is of a variant with values.
    pub(super) fn variant_path(
        &mut self,
        expr: &'a Expr,
        path: &'a Path,
        given: Option<&'a [Expr]>,
        hint: Option<Type>,
    ) -> Option<Type> {
        let (owner, args) = path.owner.as_ref()?;
        let holds = self.held_by(owner, &path.name)?;
        if !path.args.is_empty() {
            let message = format!(
                "'{}' does not take type arguments",
                member_path(owner, &path.name)
            );
            self.error("S29", message, expr.span);
            self.check_all(given.unwrap_or_default());
            return Some(Type::Error);
        }
        let made = (owner, Some(&args[..]), &path.name, holds);
        Some(self.values(expr, made, given, hint))
    }

    /// `Shape::Circle(2)`: the variant of an enum with the values it holds, `None`
    /// without parentheses. The type arguments come from those written, the type that is
    /// expected, or the values.
    pub(super) fn values(
        &mut self,
        expr: &'a Expr,
        (owner, args, variant, holds): (&Str, Option<&[TypeArg]>, &Str, usize),
        given: Option<&'a [Expr]>,
        hint: Option<Type>,
    ) -> Type {
        let path = member_path(owner, variant);
        let values = given.unwrap_or_default();
        let is_generic = self.generic.structs.contains_key(owner);
        let problem = if given.is_some() && holds == 0 {
            Some(format!("'{path}' holds no values: leave out the '()'"))
        } else if given.is_none() && holds > 0 {
            Some(format!(
                "'{path}' holds {holds} value(s): write '{path}(…)'"
            ))
        } else if values.len() != holds {
            let given = values.len();
            Some(format!(
                "'{path}' holds {holds} value(s), but {given} were given"
            ))
        } else {
            None
        };
        if let Some(problem) = problem {
            self.error("S33", problem, expr.span);
            self.check_all(values);
            return if is_generic {
                Type::Error
            } else {
                Type::Struct(owner.clone())
            };
        }
        self.result.made.insert(expr.id, variant.clone());
        let mut known = None;
        let own = if !is_generic {
            if args.is_some() {
                let message = format!("'{owner}' does not take type arguments");
                self.error("S29", message, expr.span);
            }
            owner.clone()
        } else if let Some(args) = args {
            match self.named_instance(owner, args, expr.span) {
                Type::Struct(own) => own,
                t => {
                    self.check_all(values);
                    return t;
                }
            }
        } else if let Some(Type::Struct(own)) = &hint
            && self.result.declared_struct(own) == owner
        {
            own.clone()
        } else if hint == Some(Type::Error) && values.is_empty() {
            return Type::Error; // the type written is wrong
        } else {
            let (_, s) = self.generic.structs[owner];
            let mut found = Arguments::new();
            let mut types = Vec::new();
            for (n, value) in values.iter().enumerate() {
                let field = value_field(variant, n);
                let declared = s.fields.iter().find(|f| f.name == field);
                let declared = &declared.expect("a field for each value").ty;
                self.hint = self.settled(owner, declared, &s.generics, &found, expr.span);
                let t = self.value(value);
                self.unify(declared, &t, &s.generics, &mut found);
                types.push(t);
            }
            let Some(args) = self.settle(owner, &s.generics, &found, &types, expr.span) else {
                return Type::Error;
            };
            known = Some(types);
            match self.struct_instance(owner, args, expr.span) {
                Type::Struct(own) => own,
                t => return t,
            }
        };
        let expected = self.result.structs[&own].values_of(variant);
        for (n, (value, expected)) in values.iter().zip(&expected).enumerate() {
            let t = match &known {
                Some(types) => types[n].clone(),
                None => self.value_for(value, expected),
            };
            self.expect("S33", &t, expected, value.span);
        }
        Type::Struct(own)
    }

    // Inference.

    /// The type that `t`, in the declaration of `name`, stands for, if every parameter in it is known already.
    pub(super) fn settled(
        &mut self,
        name: &Str,
        t: &TypeExpr,
        params: &[Generic],
        found: &Arguments,
        span: Span,
    ) -> Option<Type> {
        let is_open = walk(Node::Type(t)).any(|node| {
            matches!(node, Node::Type(TypeExpr { kind: TypeKind::Named { name, .. }, .. })
                if !found.contains_key(name) && params.iter().any(|g| g.name == *name))
        });
        if is_open {
            return None;
        }
        let env = self.new_env(found.clone(), params, name.clone(), t.span, span);
        Some(self.within(env, |checker| checker.resolve_type(t, true)))
    }

    /// Takes from the type `t`, of something declared as `declared`, what the
    /// parameters in it stand for. The first place that says it counts: whether the
    /// others agree is checked afterwards.
    pub(super) fn unify(
        &self,
        declared: &TypeExpr,
        t: &Type,
        params: &[Generic],
        found: &mut Arguments,
    ) {
        if t.is_lenient() || *t == Type::Null {
            return;
        }
        match (&declared.kind, t) {
            (
                TypeKind::Function {
                    name,
                    params: takes,
                    result,
                },
                Type::Closure(given),
            ) => {
                let known = TypeArgument::Type(t.clone());
                found.entry(name.clone()).or_insert(known);
                let sig = self.result.signature(given).expect("a function");
                for (declared, (_, t)) in takes.iter().zip(&sig.params) {
                    self.unify(declared, t, params, found);
                }
                if let Some(declared) = result {
                    self.unify(declared, &sig.returns, params, found);
                }
            }
            (TypeKind::Ref { inner, .. }, t) => self.unify(inner, t.referent(), params, found),
            (_, Type::Ref { inner, .. }) => self.unify(declared, inner, params, found),
            (TypeKind::Named { name, args }, t) if args.is_empty() => {
                if params.iter().any(|g| g.name == *name && !g.is_const) {
                    found
                        .entry(name.clone())
                        .or_insert_with(|| TypeArgument::Type(t.clone()));
                }
            }
            (TypeKind::Named { name, args }, Type::Array(element, size)) if &**name == "Array" => {
                let args = args.iter();
                let given = [
                    TypeArgument::Type((**element).clone()),
                    TypeArgument::Number((*size).into()),
                ];
                for (declared, given) in args.zip(&given) {
                    self.unify_argument(declared, given, params, found);
                }
            }
            (TypeKind::Named { name, args }, Type::Struct(own)) => {
                let origin = self.result.structs[own].origin.as_ref();
                let given = origin.filter(|o| o.name == *name).map(|o| &o.args[..]);
                for (declared, given) in args.iter().zip(given.unwrap_or_default()) {
                    self.unify_argument(declared, given, params, found);
                }
            }
            (TypeKind::Tuple(parts), t) => {
                for (declared, t) in parts.iter().zip(self.parts_of(t).unwrap_or_default()) {
                    self.unify(declared, &t, params, found);
                }
            }
            _ => {}
        }
    }

    fn unify_argument(
        &self,
        declared: &TypeArg,
        given: &TypeArgument,
        params: &[Generic],
        found: &mut Arguments,
    ) {
        match (declared, given) {
            (TypeArg::Type(declared), TypeArgument::Type(t)) => {
                self.unify(declared, t, params, found);
            }
            (TypeArg::Type(declared), TypeArgument::Number(_)) => {
                if let TypeKind::Named { name, .. } = &declared.kind
                    && params.iter().any(|g| g.name == *name && g.is_const)
                {
                    found.entry(name.clone()).or_insert_with(|| given.clone());
                }
            }
            // `N + 1` doesn't say what `N` is.
            (TypeArg::Size(_) | TypeArg::Length(_), _) => {}
        }
    }

    /// What each parameter stands for, or `None` with an error, unless one of the
    /// `types` that they come from has one (S15).
    fn settle(
        &mut self,
        name: &str,
        params: &[Generic],
        found: &Arguments,
        types: &[Type],
        span: Span,
    ) -> Option<Vec<TypeArgument>> {
        let missing = params.iter().map(|g| &g.name);
        let missing: Vec<&Str> = missing.filter(|name| !found.contains_key(*name)).collect();
        if missing.is_empty() {
            return Some(params.iter().map(|g| found[&g.name].clone()).collect());
        }
        if !types.iter().any(Type::is_lenient) {
            let hint = if self.generic.structs.contains_key(name) {
                format!("give the type, as in 'let x: {name}<…> = …'")
            } else {
                format!("write it, as in '{name}::<…>', or give the type of the result")
            };
            let message = format!(
                "nothing here says what {} of '{name}' stands for: {hint}",
                quote_all(&missing)
            );
            self.error("S29", message, span);
        }
        None
    }

    // Functions.

    /// The arguments written in `f::<…>(…)` and `Stack::<…>::new(…)`.
    pub(super) fn path_call(
        &mut self,
        expr: &'a Expr,
        callee: &'a Expr,
        path: &'a Path,
        args: &'a [Expr],
    ) -> Type {
        let hint = self.hint.clone();
        if let Some(t) = self.variant_path(expr, path, Some(args), hint) {
            return t;
        }
        let Path {
            owner,
            name,
            args: own_args,
        } = path;
        if let Some((owner, _)) = owner
            && self.is_not_imported(owner, callee.span)
        {
            self.check_all(args);
            return Type::Error;
        }
        let full = match owner {
            Some((owner, _)) => member_path(owner, name),
            None => name.clone(),
        };
        let is_hidden = match owner {
            Some((owner, _)) => self.is_hidden_type(owner),
            None => self.is_hidden_function(name),
        };
        if let Some((owner, of_owner)) = owner
            && !is_hidden
        {
            let versions = self.versions(owner, None, name);
            let is_known = !versions.is_empty();
            let mut generic = versions;
            generic.retain(|v| matches!(v, Target::Generic(..)));
            if !generic.is_empty() {
                let lists = [&of_owner[..], &own_args[..]];
                return self.path_target(expr, callee, (owner, name), generic, lists, args);
            }
            let message = if is_known {
                format!("'{full}' does not take type arguments")
            } else {
                format!("unknown function '{full}'{}", self.import_hint(owner, name))
            };
            self.error_about(&full, "S29", message, callee.span);
            self.check_all(args);
            return Type::Error;
        }
        let generic = self.generic.functions.get(&full).filter(|_| !is_hidden);
        let Some(&(item, f)) = generic else {
            let message = if self.result.signature(&full).is_some() && !is_hidden {
                format!("'{full}' does not take type arguments")
            } else {
                format!("unknown function '{full}'")
            };
            self.error_about(&full, "S29", message, callee.span);
            self.check_all(args);
            return Type::Error;
        };
        let Some(found) = self.written_arguments(f, [&[], own_args], callee.span) else {
            self.check_all(args);
            return Type::Error;
        };
        self.generic_call(Site::of(expr, callee), (item, f), found, None, args)
    }

    /// `Stack::<number, 8>::new(…)`: one of the functions `targets` of a type, with the
    /// arguments written for the type and for the function.
    fn path_target(
        &mut self,
        expr: &'a Expr,
        callee: &'a Expr,
        path: (&str, &str),
        mut targets: Vec<Target<'a>>,
        written: [&[TypeArg]; 2],
        args: &'a [Expr],
    ) -> Type {
        // Versions may differ in what they leave open.
        let is_alone = targets.len() == 1;
        targets.retain_mut(|target| {
            let Target::Generic((_, f), found) = target else {
                unreachable!("a generic function");
            };
            let given = |c: &mut Self| c.written_arguments(f, written, callee.span);
            let given = if is_alone {
                given(self)
            } else {
                self.tried_with(given).0
            };
            let is_right = given.is_some();
            found.extend(given.unwrap_or_default());
            is_right
        });
        if targets.is_empty() && !is_alone {
            let message = format!(
                "no version of '{}' takes these type arguments",
                member_path(path.0, path.1)
            );
            self.error("S52", message, callee.span);
        }
        if targets.is_empty() {
            self.check_all(args);
            return Type::Error;
        }
        let site = Site::of(expr, callee);
        match self.chosen(site, path, targets, Way::Path, args) {
            Some(Target::Generic(f, found)) => self.generic_call(site, f, found, None, args),
            _ => Type::Error,
        }
    }

    /// What the type arguments written for the type of `f` and for `f` settle, or `None`
    /// with an error.
    fn written_arguments(
        &mut self,
        f: &Function,
        [of_owner, own_args]: [&[TypeArg]; 2],
        span: Span,
    ) -> Option<Arguments> {
        let params = self.parameters(f);
        let (outer, own) = params[..f.generics.written().len()].split_at(f.generics.outer);
        let mut found = Arguments::new();
        for (params, given) in [(outer, of_owner), (own, own_args)] {
            if given.is_empty() {
                continue;
            }
            let given = self.type_arguments(&f.name, params, given, span)?;
            found.extend(params.iter().map(|g| g.name.clone()).zip(given));
        }
        Some(found)
    }

    /// Whether a type has a function `name` here, called as a method or not.
    pub(super) fn has_function(&self, owner: &Type, name: &str) -> bool {
        !self
            .versions(&self.base_name(owner), Some(owner), name)
            .is_empty()
    }

    /// What the type parameters of the declaration of `t` stand for in it.
    pub(super) fn arguments_of(&self, t: &Type) -> Vec<TypeArgument> {
        match t {
            Type::Array(element, size) => vec![
                TypeArgument::Type((**element).clone()),
                TypeArgument::Number((*size).into()),
            ],
            Type::Struct(own) => {
                let origin = self.result.structs[own].origin.as_ref();
                origin.map_or_else(Vec::new, |o| o.args.clone())
            }
            _ => Vec::new(),
        }
    }

    /// A call of a generic function: the arguments `found` so far, and those that
    /// the values it is called with and the type it is called for settle.
    pub(super) fn generic_call(
        &mut self,
        site: Site,
        (item, f): (&'a Item, &'a Function),
        mut found: Arguments,
        receiver: Option<&'a Expr>,
        args: &'a [Expr],
    ) -> Type {
        let hint = self.hint.take();
        let generics = self.parameters(f);
        let params = &f.params[usize::from(receiver.is_some())..];
        let names: Vec<(&Str, bool)> = (params.iter())
            .map(|p| (&p.name, p.default.is_some()))
            .collect();
        let (at, is_whole) = self.placed(site, &f.name, &names, args);
        let mut borrows = Vec::new();
        let mut types = Vec::new();
        // The functions given last: what they take follows from the rest, and what they
        // give may too.
        let is_function = |i: usize| {
            (params.get(at[i])).is_some_and(|p| matches!(p.ty.kind, TypeKind::Function { .. }))
        };
        types.resize(args.len(), Type::Error);
        // An operator has one argument.
        let mut is_lent = false;
        for (i, arg) in args.iter().enumerate().filter(|(i, _)| !is_function(*i)) {
            let arg = arg.given();
            let declared = params.get(at[i]).map(|p| &p.ty);
            let expected =
                declared.and_then(|t| self.settled(&f.name, t, &generics, &found, site.span));
            is_lent |= self.lent == Some(arg.id);
            types[i] = self.argument_type(arg, expected, &mut borrows);
            if let Some(declared) = declared {
                self.unify(declared, &types[i], &generics, &mut found);
            }
        }
        if let (Some(returns), Some(hint)) = (&f.return_type, &hint) {
            self.unify(returns, hint, &generics, &mut found);
        }
        for (i, arg) in args.iter().enumerate().filter(|(i, _)| is_function(*i)) {
            let declared = (&f.name, &params[at[i]].ty);
            types[i] =
                self.function_argument(arg.given(), declared, &generics, &found, &mut borrows);
            self.unify(&params[at[i]].ty, &types[i], &generics, &mut found);
        }
        if !is_whole {
            types.push(Type::Error); // already reported
        }
        let Some(settled) = self.settle(&f.name, &generics, &found, &types, site.span) else {
            return Type::Error;
        };
        let Some(sig) = self.function_instance(item, f, &generics, settled, site.span) else {
            return Type::Error;
        };
        let expected = &sig.params[usize::from(receiver.is_some())..];
        for ((arg, t), &n) in args.iter().zip(&types).zip(&at) {
            if let Some((_, expected)) = expected.get(n) {
                if is_lent {
                    self.check_operand(arg.given(), t, expected);
                } else {
                    self.check_argument(arg.given(), t, expected);
                }
            }
        }
        if let Some(receiver) = receiver {
            self.receiver(receiver, &f.name, &sig.params[0].1, &mut borrows);
        }
        self.finish_call(site, &sig, (receiver, args), &borrows)
    }

    /// The function that `f` is for these arguments, new or not.
    fn function_instance(
        &mut self,
        item: &'a Item,
        f: &'a Function,
        generics: &[Generic],
        args: Vec<TypeArgument>,
        span: Span,
    ) -> Option<FunctionSig> {
        let (outer, own) = args.split_at(f.generics.outer);
        let own_name = instance_name(f.path_end(), own);
        let owner = f.owner.as_ref().map(|owner| match outer {
            [TypeArgument::Type(t)] if f.is_of_trait() => t.to_string().into(),
            _ => instance_name(owner, outer),
        });
        let name = match &owner {
            Some(owner) => member_path(owner, &own_name),
            None => own_name,
        };
        if let Some(sig) = self.result.functions.get(&name) {
            return Some(sig.clone());
        }
        if !self.is_for(f, &args, span)
            || !self.meets_bounds(&f.name, generics, &args, span)
            || self.is_too_large(&f.name, &name, span)
        {
            return None;
        }
        let is_generic = !outer.is_empty() && !f.is_of_trait();
        if let Some(of) = f.owner.as_ref().filter(|of| is_generic && ***of != *ARRAY) {
            let declared = self.generic.structs.get(of);
            if declared.is_none_or(|(_, s)| s.generics.len() != outer.len()) {
                return None; // the `impl` block has the error
            }
            // Its parameters may be the first to name the type.
            let t = self.struct_instance(of, outer.to_vec(), span);
            if t.is_lenient() || self.is_broken(&t) {
                return None;
            }
        }
        let names = generics.iter().map(|g| g.name.clone());
        let args = names.zip(args).collect();
        let env = self.new_env(args, generics, name.clone(), item.span, span);
        let (made, nodes) = instance(self.program, item, (name.clone(), owner), self.nodes);
        self.nodes = nodes;
        let made = self.program.instances.push(made);
        let ItemKind::Function(own) = &made.kind else {
            unreachable!("an instance of a function");
        };
        self.within(env.clone(), |checker| {
            checker.made_once(|checker| {
                checker.signature(made, own);
                checker.defaults(made, own);
            });
        });
        self.queue.push_back((made, env));
        let sig = &mut self.result.functions[&name];
        sig.origin = Some(f.name.clone());
        Some(sig.clone())
    }

    /// The method `name` of the type `t`, which has one, called without arguments: an
    /// instance of it if it is generic. `None` with an error if nothing says which.
    pub(super) fn method_of(&mut self, t: &Type, name: &str, span: Span) -> Option<FunctionSig> {
        let mut versions = self.versions(&self.base_name(t), Some(t), name);
        let alone = versions.iter().position(|v| v.parameters() == 1);
        match versions.swap_remove(alone.unwrap_or(0)) {
            Target::Program(sig) => Some(sig),
            Target::Generic((item, f), found) => {
                let generics = self.parameters(f);
                let args = self.settle(&f.name, &generics, &found, &[], span)?;
                self.function_instance(item, f, &generics, args, span)
            }
            Target::Game(_) => unreachable!("a function of the program"),
        }
    }

    /// Whether `t` is a struct of the library that can't be made of its arguments,
    /// which is reported.
    fn is_broken(&self, t: &Type) -> bool {
        let Type::Struct(name) = t else {
            return false;
        };
        self.collection(t).is_some()
            && (self.result.structs[name].fields.values()).any(Type::is_lenient)
    }

    /// Where to report what is wrong at `span`: in the program, not in the library.
    pub(super) fn told_at(&self, span: Span) -> Span {
        if self.program.is_library(span.file) {
            return self.env.asked;
        }
        span
    }

    /// `impl Stack<T, N>` names each parameter of its type (S29).
    pub(super) fn check_impl_generics(&mut self, name: &Str, list: &[Generic], span: Span) {
        let declared: Vec<&str> = match self.generic.structs.get(name) {
            Some((_, s)) => s.generics.iter().map(|g| &*g.name).collect(),
            None if **name == *ARRAY => vec!["T", "N"],
            None => Vec::new(),
        };
        if declared.len() != list.len() {
            let message = if declared.is_empty() {
                format!("'{name}' has no type parameters")
            } else {
                format!(
                    "'{name}' has type parameters: write 'impl {name}<{}>'",
                    declared.join(", ")
                )
            };
            self.error("S29", message, span);
        }
        self.check_generics(list);
    }

    /// Whether a generic function is called on a value.
    pub(super) fn takes_self(f: &Function) -> bool {
        f.params.first().is_some_and(|p| &*p.name == SELF)
    }

    /// Gives the nodes of each generic function what is known of those of its first
    /// instance, for tools: they are the same tree, so their ids run in parallel.
    pub(super) fn show_first_instances(&mut self) {
        let mut shown = IndexMap::new();
        let mut made = self.program.instances.iter().peekable();
        while let Some(item) = made.next() {
            let end = made.peek().map_or(self.nodes, |next| next.id.0);
            let ItemKind::Function(f) = &item.kind else {
                unreachable!("an instance of a function");
            };
            let origin = self.result.declared_function(&f.name);
            let origin = self.generic.functions[origin].0.id;
            shown.entry(origin).or_insert(item.id.0..end);
        }
        for (origin, nodes) in shown {
            self.result.copy_nodes(origin, nodes);
        }
    }
}
