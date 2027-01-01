//! Traits: what a type must be able to do (SEMANTICS.md S43).
//!
//! A bound is checked where a generic is used: its body is checked for each instance
//! anyway (S29). A function that a trait writes out is a generic one over `Self`, which
//! each type that doesn't have its own gets an instance of.

use indexmap::{IndexMap, IndexSet};

use super::generics::Arguments;
use super::{Checker, a, quote_all};
use crate::semantics::analysis::TypeArgument;
use crate::semantics::types::Type;
use crate::source::Span;
use crate::syntax::aliases::replaced;
use crate::syntax::ast::{
    Function, Generic, Impl, Item, ItemKind, SELF, SELF_TYPE, Trait, TypeArg, TypeExpr, TypeKind,
};
use crate::syntax::parser::ARRAY;
use crate::syntax::printer::type_text;
use crate::syntax::tokens::Str;

#[derive(Default)]
pub(super) struct Traits<'a> {
    declared: IndexMap<Str, &'a Trait>,
    /// Each type, without its type arguments, with a trait that it has.
    made: IndexSet<(Str, Str)>,
}

/// The functions that a trait or an `impl` block has.
fn functions(members: &[Item]) -> impl Iterator<Item = (&Item, &Function)> {
    members.iter().filter_map(|item| match &item.kind {
        ItemKind::Function(f) => Some((item, f)),
        _ => None,
    })
}

/// Whether numbers have the operator `asked` of a trait from the game (S45).
fn is_of_numbers(asked: &Function) -> bool {
    let is_number = |t: &TypeExpr| {
        let kind = match &t.kind {
            TypeKind::Ref { inner, .. } => &inner.kind,
            kind => kind,
        };
        matches!(kind, TypeKind::Named { name, .. } if [SELF_TYPE, "number"].contains(&&**name))
    };
    let returns = asked.return_type.as_ref();
    asked.is_operator
        && asked.params.iter().all(|p| is_number(&p.ty))
        && returns.is_some_and(is_number)
}

/// `func area(&self) -> number`, with what is `given` for its type parameters.
fn signature<'g>(f: &Function, given: &impl Fn(&str) -> Option<&'g TypeArg>) -> String {
    let text = |t: &TypeExpr| type_text(&replaced(t, given, t.span));
    let params = f.params.iter().map(|p| match (&*p.name, &p.ty.kind) {
        (SELF, TypeKind::Ref { mutable: true, .. }) => "&mut self".to_owned(),
        (SELF, TypeKind::Ref { .. }) => "&self".to_owned(),
        (SELF, _) => SELF.to_owned(),
        _ => text(&p.ty),
    });
    let params: Vec<String> = params.collect();
    let result = f.return_type.as_ref().map(|t| format!(" -> {}", text(t)));
    let params = params.join(", ");
    format!(
        "{} {}({params}){}",
        f.keyword(),
        f.written_name(),
        result.unwrap_or_default()
    )
}

impl<'a> Checker<'a> {
    /// Reports the functions that a trait writes out for a type that has one of the name.
    fn check_written_out(&mut self) {
        let blocks = self.program.items().filter_map(|item| match &item.kind {
            ItemKind::Impl(block) => Some((item, block)),
            _ => None,
        });
        let blocks: Vec<(&Item, &Impl)> = blocks.collect();
        let mut taken: IndexSet<(&str, &str)> = blocks
            .iter()
            .flat_map(|(_, b)| functions(&b.members).map(move |(_, f)| (b, f)))
            // An overload goes on top of it (S52).
            .filter(|(_, f)| !f.overload)
            .map(|(b, f)| (&*b.name, f.own_name()))
            .collect();
        let mut seen = IndexSet::new();
        for (item, block) in blocks {
            self.enter_file(item);
            let of = block
                .of
                .as_ref()
                .and_then(|(name, _)| self.traits.declared.get(name));
            let Some(of) = of.copied() else {
                continue;
            };
            if !seen.insert((&block.name, &of.name)) {
                continue; // reported already
            }
            for (_, f) in functions(&of.members).filter(|(_, f)| !f.is_required) {
                let name = f.own_name();
                let is_in_block = functions(&block.members).any(|(_, own)| own.own_name() == name);
                if !is_in_block && !taken.insert((&block.name, name)) {
                    let message = format!(
                        "'{}' already has a function '{name}', and the trait '{}' gives it another",
                        block.name, of.name
                    );
                    self.error("S43", message, block.name_span);
                }
            }
        }
    }

    /// Enters the traits, and which types have them. Says what is wrong with their
    /// `impl` blocks, but for unknown types, which any block may have.
    pub(super) fn collect_traits(&mut self) {
        for item in self.program.items() {
            self.enter_file(item);
            if let ItemKind::Trait(t) = &item.kind {
                self.traits.declared.entry(t.name.clone()).or_insert(t);
                let mut names = IndexSet::new();
                for (item, f) in functions(&t.members) {
                    if !names.insert(f.own_name()) {
                        let message = format!("function '{}' is already declared", f.name);
                        self.error("S1", message, item.span);
                    }
                }
            }
        }
        for item in self.program.items() {
            self.enter_file(item);
            if let ItemKind::Impl(block) = &item.kind
                && let Some((name, span)) = &block.of
                && let Some(of) = self.trait_named(name, *span)
            {
                let is_new = self.traits.made.insert((block.name.clone(), name.clone()));
                let is_known = self.has_impls(&block.name);
                if is_new && is_known {
                    self.check_trait(of, block);
                } else if !is_new {
                    let message = format!("'{}' has 'impl {name}' already", block.name);
                    self.error("S43", message, block.name_span);
                }
            }
        }
        self.check_written_out();
    }

    /// The trait called `name` here, or `None` with an error.
    fn trait_named(&mut self, name: &Str, span: Span) -> Option<&'a Trait> {
        let found = self.traits.declared.get(name).copied();
        // As with types, a module doesn't see those of the program's own file (S30).
        let is_hidden = self.file > 0 && !name.contains("::");
        if let Some(found) = found.filter(|_| !is_hidden) {
            return Some(found);
        }
        let is_type = Type::builtin(name).is_some()
            || self.generic.structs.contains_key(name)
            || self.is_declared(name);
        let message = if is_type && !self.is_hidden_type(name) {
            format!("'{name}' is a type, not a trait")
        } else {
            format!("unknown trait '{name}'")
        };
        self.error_about(name, "S43", message, span);
        None
    }

    pub(super) fn is_trait(&self, name: &str) -> bool {
        self.traits.declared.contains_key(name) && (self.file == 0 || name.contains("::"))
    }

    /// Whether `block` has what `of` asks for.
    fn check_trait(&mut self, of: &'a Trait, block: &'a Impl) {
        let named = |name: &Str, args| {
            let kind = TypeKind::Named {
                name: name.clone(),
                args,
            };
            TypeArg::Type(TypeExpr {
                span: block.name_span,
                kind,
            })
        };
        let args = block.generics.iter().map(|g| named(&g.name, Vec::new()));
        let own_type = named(&block.name, args.collect());
        let mut missing = Vec::new();
        for (_, asked) in functions(&of.members) {
            let found = functions(&block.members).find(|(_, f)| f.own_name() == asked.own_name());
            // Numbers have the game's operators (S45).
            let is_native = *block.name == *"number" && is_of_numbers(asked);
            let Some((item, f)) = found else {
                if asked.is_required && !is_native {
                    let name = asked.written_name();
                    missing.push(match asked.is_operator {
                        true => format!("operator {name}"),
                        false => name.to_owned(),
                    });
                }
                continue;
            };
            if *block.name == *"number" && f.is_operator {
                let name = f.written_name();
                let message = if is_native {
                    format!("numbers have the game's operators: leave out 'operator {name}'")
                } else {
                    format!(
                        "numbers have no other operators than the game's, so no '{name}' of the trait '{}'",
                        of.name
                    )
                };
                self.error("S45", message, item.span);
                continue;
            }
            // Type parameters may have other names.
            let own: Vec<TypeArg> = (f.generics.own().iter())
                .map(|g| named(&g.name, Vec::new()))
                .collect();
            let given = |name: &str| {
                if name == SELF_TYPE {
                    return Some(&own_type);
                }
                let n = asked.generics.own().iter().position(|g| *g.name == *name)?;
                own.get(n)
            };
            let expected = signature(asked, &given);
            if signature(f, &|_| None) != expected || own.len() != asked.generics.own().len() {
                let message = format!(
                    "'{}' isn't as the trait '{}' has it: '{expected}'",
                    f.name, of.name
                );
                self.error("S43", message, item.span);
            }
        }
        if !missing.is_empty() {
            let message = format!(
                "'{}' has no {}, which the trait '{}' asks for",
                block.name,
                quote_all(&missing),
                of.name
            );
            self.error("S43", message, block.name_span);
        }
        for item in &block.members {
            let message = match &item.kind {
                ItemKind::Function(f) => {
                    let mut asked = functions(&of.members);
                    if asked.any(|(_, asked)| asked.own_name() == f.own_name()) {
                        continue;
                    }
                    format!(
                        "the trait '{}' has no function '{}'",
                        of.name,
                        f.written_name()
                    )
                }
                _ => "an 'impl' block of a trait has only functions".to_owned(),
            };
            let message = format!("{message}: put it in an 'impl {}' block", block.name);
            self.error("S43", message, item.span);
        }
    }

    /// Reports the bounds in `list` that are no traits.
    pub(super) fn check_bounds(&mut self, list: &[Generic]) {
        for (name, span) in list.iter().flat_map(|g| &g.bounds) {
            self.trait_named(name, *span);
        }
    }

    /// Whether what a generic is used with has the traits that it asks for. Reports the
    /// first that is missing.
    pub(super) fn meets_bounds(
        &mut self,
        of: &str,
        list: &[Generic],
        args: &[TypeArgument],
        span: Span,
    ) -> bool {
        for (g, arg) in list.iter().zip(args) {
            let TypeArgument::Type(t) = arg else {
                continue;
            };
            if let Some((name, _)) = (g.bounds.iter()).find(|(name, _)| !self.has_trait(t, name)) {
                let message = format!(
                    "'{of}' needs a type with the trait '{name}' for '{}', and {} has no \
                     'impl {name}'",
                    g.name,
                    a(t)
                );
                self.error("S43", message, span);
                return false;
            }
        }
        true
    }

    /// Whether `t` has the trait `name`. One that isn't known has an error.
    pub(super) fn has_trait(&self, t: &Type, name: &Str) -> bool {
        !self.traits.declared.contains_key(name)
            || (self.traits.made).contains(&(self.base_name(t), name.clone()))
    }

    /// The name of a type as an `impl` block has it, without its type arguments.
    pub(super) fn base_name(&self, t: &Type) -> Str {
        match t {
            Type::Array(..) => ARRAY.into(),
            Type::Struct(name) => {
                let origin = self.result.structs[name].origin.as_ref();
                origin.map_or(name, |o| &o.name).clone()
            }
            t => t.to_string().into(),
        }
    }

    /// The function `name` that a trait writes out for the type called `base`, without
    /// type arguments.
    pub(super) fn written_out(&self, base: &str, name: &str) -> Option<(&'a Item, &'a Function)> {
        let mut of = self.traits.made.iter().filter(|(own, _)| **own == *base);
        of.find_map(|(_, of)| {
            let members = &self.traits.declared[of].members;
            functions(members).find(|(_, f)| f.own_name() == name && !f.is_required)
        })
    }

    /// The function `name` that a trait of the type `t` writes out for it.
    pub(super) fn trait_function(
        &self,
        t: &Type,
        name: &str,
    ) -> Option<((&'a Item, &'a Function), Arguments)> {
        let found = self.written_out(&self.base_name(t), name)?;
        let own = (SELF_TYPE.into(), TypeArgument::Type(t.clone()));
        Some((found, Arguments::from_iter([own])))
    }

    /// Whether the function `f` of a trait is for `args`, whose first is the type that
    /// it is called for. Reports it if not.
    pub(super) fn is_for(&mut self, f: &Function, args: &[TypeArgument], span: Span) -> bool {
        let (Some(TypeArgument::Type(t)), true) = (args.first(), f.is_of_trait()) else {
            return true;
        };
        let of = f.owner.clone().expect("the trait");
        if self.traits.made.contains(&(self.base_name(t), of.clone())) {
            return true;
        }
        let message = format!("'{}' is for types with 'impl {of}', not {}", f.name, a(t));
        self.error("S43", message, span);
        false
    }
}
