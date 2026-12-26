//! Attributes and declarations (SEMANTICS.md §1.1, §2.2; GRAMMAR.md D17).

use std::sync::Arc;

use indexmap::IndexMap;
use rustc_hash::{FxHashMap, FxHashSet};

use super::{Checker, Scope, a};
use crate::numbers::{EXACT_INT, Number};
use crate::processors::Allocation;
use crate::semantics::analysis::{
    BUILTIN_FUNCTIONS, Binding, BindingId, BindingKind, Default, EnumInfo, FunctionSig, StructInfo,
    TypeArgument,
};
use crate::semantics::catalog::{
    BUILTIN_ENUMS, BUILTIN_STRUCTS, function, is_builtin_enum, is_builtin_struct,
    is_indexed_content, renamed,
};
use crate::semantics::constants::Constant;
use crate::semantics::types::Type;
use crate::source::Span;
use crate::syntax::ast::{
    Attribute, Function, Import, Item, ItemKind, NodeId, SELF, Struct, StructField, TypeArg,
    TypeExpr, TypeKind, Variant,
};
use crate::syntax::parser::VEC;
use crate::syntax::tokens::Str;

/// The most processors of one kind `#[parallel(…)]` takes.
const MAX_PROCESSORS: i128 = 32;

const ARRAY_ARGUMENTS: &str = "'Array' takes an element type and a length: Array<T, N>";

impl<'a> Checker<'a> {
    // Attributes (GRAMMAR.md D17).

    pub(super) fn attributes(&mut self) {
        let mut seen: IndexMap<&str, Span> = IndexMap::new();
        for attribute in &self.program.attributes {
            let name = &*attribute.name;
            if !matches!(name, "parallel" | "world") {
                let message = format!("unknown attribute '{name}'; use 'parallel' or 'world'");
                self.error("D17", message, attribute.span);
            } else if seen.insert(name, attribute.span).is_some() {
                let message = format!("attribute '{name}' is given twice");
                self.error("D17", message, attribute.span);
            } else if name == "parallel" {
                self.result.allocation = self.allocation(attribute);
            } else {
                self.result.world = true;
                if let Some(arg) = attribute.args.first() {
                    self.error("D17", "'world' takes no arguments", arg.span);
                }
            }
        }
        if let (Some(span), true) = (seen.get("parallel"), self.result.world) {
            let message =
                "a world processor has no helpers: 'parallel' and 'world' exclude each other";
            self.error("W10", message, *span);
            self.result.allocation = None;
        }
    }

    /// `#[parallel(micro = m, logic = l, hyper = h)]` (CALLS.md C8).
    fn allocation(&mut self, attribute: &Attribute) -> Option<Allocation> {
        let mut counts: IndexMap<&str, u32> = IndexMap::new();
        let mut ok = true;
        for arg in &attribute.args {
            let name = &*arg.name;
            let problem = if !matches!(name, "micro" | "logic" | "hyper") {
                format!("'parallel' takes 'micro', 'logic' and 'hyper', not '{name}'")
            } else if counts.contains_key(name) {
                format!("'{name}' is given twice")
            } else if let Number::Int(n @ 0..=MAX_PROCESSORS) = arg.value {
                counts.insert(name, n as u32);
                continue;
            } else {
                format!("'{name}' must be a whole number of processors, at most {MAX_PROCESSORS}")
            };
            self.error("C8", problem, arg.span);
            ok = false;
        }
        if !ok {
            return None;
        }
        let count = |name| counts.get(name).copied().unwrap_or(0);
        let allocation = Allocation {
            micro: count("micro"),
            logic: count("logic"),
            hyper: count("hyper"),
        };
        if allocation.total() == 0 {
            self.error(
                "C8",
                "'parallel' needs at least one processor",
                attribute.span,
            );
            return None;
        }
        Some(allocation)
    }

    // Files (S30).

    /// The names that are visible in all of the file being checked.
    pub(super) fn globals(&self) -> &Scope {
        &self.globals[self.file]
    }

    /// Goes on in the file of `item`.
    pub(super) fn enter_file(&mut self, item: &Item) {
        self.file = item.span.file as usize;
    }

    /// Whether `name` is a module that this file doesn't import, which is reported.
    pub(super) fn is_not_imported(&mut self, name: &str, span: Span) -> bool {
        let mut modules = self.program.files.iter().map(|file| &file.module);
        let found = modules.find(|module| module.rsplit('/').next() == Some(name));
        let Some(module) = found.filter(|_| !name.is_empty()) else {
            return false;
        };
        let message = format!("module '{name}' isn't imported here: write 'import {module};'");
        self.error("D28", message, span);
        true
    }

    // A module doesn't see what the program's own file declares (S30). Only that has a
    // name without a module's before it, but for the library's `Vec`.

    /// Whether `name`, as it is written here, is a type that this file doesn't see.
    pub(super) fn is_hidden_type(&self, name: &str) -> bool {
        let is_foreign = self.file > 0 && !name.contains("::") && name != VEC;
        is_foreign && (self.generic.structs.contains_key(name) || self.is_declared(name))
    }

    /// Whether `name`, as it is written here, is a function that this file doesn't see.
    pub(super) fn is_hidden_function(&self, name: &str) -> bool {
        let is_foreign = self.file > 0 && !name.contains("::");
        is_foreign
            && (self.generic.functions.contains_key(name)
                || self.result.functions.contains_key(name))
    }

    /// Report what is wrong with imports, and uses of what isn't exported.
    pub(super) fn modules(&mut self) {
        let problems = self.program.problems.iter().cloned();
        self.result.errors.extend(problems);
        let mut imported: FxHashMap<(u32, &str), &str> = FxHashMap::default();
        let mut declared: FxHashMap<Str, &Item> = FxHashMap::default();
        for item in self.program.items() {
            let file = &self.program.files[item.span.file as usize];
            let name = match &item.kind {
                ItemKind::Import(i) => {
                    let Import { path, name, .. } = i;
                    let before = imported.insert((item.span.file, name), &i.module);
                    let (message, span) = if &**name == VEC {
                        ("'Vec' is a type of the library".to_owned(), i.name_span)
                    } else if file.types.contains(name) {
                        let message =
                            format!("module '{name}' has the name of a type of this file");
                        (message, i.name_span)
                    } else if before == Some(&*i.module) {
                        (format!("module '{name}' is already imported"), i.span)
                    } else if before.is_some() {
                        let message = format!(
                            "'{name}' is already the name of another module: write \
                             'import {path} as …;'"
                        );
                        (message, i.span)
                    } else {
                        continue;
                    };
                    self.error("D28", message, span);
                    continue;
                }
                ItemKind::Function(f) => f.name.clone(),
                ItemKind::Struct(s) => s.name.clone(),
                ItemKind::Enum(e) => e.name.clone(),
                ItemKind::Const(c) => file.full(&c.name),
                _ => continue,
            };
            if item.exported {
                declared.insert(name, item);
            } else {
                declared.entry(name).or_insert(item);
            }
        }
        for (name, span) in &self.program.foreign {
            if declared.get(name).is_some_and(|item| !item.exported) {
                let (module, own) = name.split_once("::").expect("a name of a module");
                let message = format!(
                    "'{own}' is private to module '{module}': write 'export' before its \
                     declaration there"
                );
                self.error("S30", message, *span);
            }
        }
    }

    // Declarations (§1.1, §2.2).

    pub(super) fn collect_declarations(&mut self) {
        for (name, variants) in &*BUILTIN_ENUMS {
            self.result.enums.insert(
                (*name).into(),
                EnumInfo {
                    variants: variants.iter().map(|&v| v.into()).zip(0..).collect(),
                    node: None,
                },
            );
        }
        for (name, fields) in BUILTIN_STRUCTS {
            self.result.structs.insert(
                name.into(),
                StructInfo {
                    fields: fields
                        .iter()
                        .map(|(f, t)| ((*f).into(), t.clone()))
                        .collect(),
                    node: None,
                    origin: None,
                },
            );
        }
        self.collect_links();
        // Constants need the enums, and the fields of structs the constants.
        let structs = self.collect_types();
        self.collect_constants();
        self.collect_fields(structs);
        self.check_struct_cycles();
        self.is_collected = true;
        self.file = 0;
        self.collect_shared();
        self.check_impls();
        for item in self.program.items() {
            self.enter_file(item);
            if let ItemKind::Function(f) = &item.kind {
                if f.generics.params.is_empty() {
                    self.signature(item, f);
                } else if self.is_free(item, &f.name) {
                    self.generic_function(item, f);
                }
            }
        }
    }

    /// Links and remote processors (MINDUSTRY.md W1, W7).
    fn collect_links(&mut self) {
        let mut blocks: FxHashSet<&str> = FxHashSet::default();
        for item in self.program.items() {
            let (name, block, kind) = match &item.kind {
                ItemKind::Link(l) => (&l.name, &l.block, BindingKind::Link),
                ItemKind::Remote(r) => (&r.name, &r.block, BindingKind::Remote),
                _ => continue,
            };
            if self.globals().contains_key(name) {
                self.error(
                    "W1",
                    format!("link '{name}' is already declared"),
                    item.span,
                );
            } else if blocks.contains(&**block) {
                self.error(
                    "W1",
                    format!("block '{block}' is already linked"),
                    item.span,
                );
            } else {
                blocks.insert(block);
                self.global(item, name, Type::Building, kind);
                self.result.links.insert(name.clone(), block.clone());
            }
        }
    }

    /// A name that every function sees.
    pub(super) fn global(
        &mut self,
        item: &Item,
        name: &Str,
        ty: Type,
        kind: BindingKind,
    ) -> BindingId {
        let id = self.bind(Binding {
            name: name.clone(),
            ty,
            kind,
            mutable: kind == BindingKind::Expose,
            declared_without_value: false,
            node: item.id,
            span: item.span,
        });
        self.globals[item.span.file as usize].insert(name.clone(), id);
        let full = self.program.files[item.span.file as usize].full(name);
        if kind == BindingKind::Const && full != *name {
            for globals in &mut self.globals {
                globals.insert(full.clone(), id);
            }
        }
        id
    }

    /// Enters the names of types, and gives the structs.
    fn collect_types(&mut self) -> Vec<(&'a Item, &'a Struct)> {
        // Every name first: a type may name one declared after it.
        let mut structs = Vec::new();
        let mut declared: FxHashSet<&str> = FxHashSet::default();
        for item in self.program.items() {
            let name = match &item.kind {
                ItemKind::Struct(s) => &s.name,
                ItemKind::Enum(e) => &e.name,
                _ => continue,
            };
            let own: &str = name.rsplit("::").next().expect("a name");
            let is_library = self.program.library == Some(item.span.file);
            let problem = if own == VEC && !is_library {
                "is a type of the library"
            } else if is_builtin_enum(own) {
                "is a built-in enum"
            } else if is_builtin_struct(own) {
                "is a built-in struct"
            } else if Type::builtin(own).is_some() || own == "Array" {
                "is a built-in type"
            } else if !declared.insert(name) {
                self.error(
                    "S1",
                    format!("type '{name}' is already declared"),
                    item.span,
                );
                continue;
            } else {
                match &item.kind {
                    ItemKind::Struct(s) if !s.generics.is_empty() => {
                        self.check_generics(&s.generics);
                        self.generic.structs.insert(name.clone(), (item, s));
                    }
                    ItemKind::Struct(s) => {
                        structs.push((item, s));
                        self.result.structs.insert(
                            name.clone(),
                            StructInfo {
                                fields: IndexMap::new(),
                                node: Some(item.id),
                                origin: None,
                            },
                        );
                    }
                    ItemKind::Enum(e) => {
                        self.enumeration(item, name, &e.variants);
                    }
                    _ => unreachable!("a struct or an enum"),
                }
                continue;
            };
            self.error("S1", format!("'{own}' {problem}"), item.span);
        }
        structs
    }

    fn collect_fields(&mut self, structs: Vec<(&Item, &Struct)>) {
        for (item, s) in structs {
            self.enter_file(item);
            self.result.structs[&s.name].fields = self.declared_fields(s);
        }
    }

    pub(super) fn declared_fields(&mut self, s: &Struct) -> IndexMap<Str, Type> {
        let mut fields: IndexMap<Str, Type> = IndexMap::new();
        for f in &s.fields {
            let ty = self.resolve_type(&f.ty, false);
            if fields.contains_key(&f.name) {
                self.error(
                    "S1",
                    format!(
                        "field '{}' is declared twice in struct '{}'",
                        f.name, s.name
                    ),
                    f.span,
                );
            } else {
                fields.insert(f.name.clone(), ty);
            }
        }
        fields
    }

    /// Each variant has the number written, or else the one after the last (S25).
    fn enumeration(&mut self, item: &Item, name: &Str, declared: &[Variant]) {
        let mut variants: IndexMap<Str, i64> = IndexMap::new();
        let mut next = 0;
        for variant in declared {
            let own = &variant.name;
            if variants.contains_key(own) {
                self.error(
                    "S1",
                    format!("variant '{own}' is declared twice in enum '{name}'"),
                    variant.span,
                );
                continue;
            }
            let number = match variant.number {
                Some(n) if n.is_integer() && n.to_f64().abs() <= EXACT_INT => n.trunc() as i64,
                Some(n) => {
                    self.error(
                        "S25",
                        format!("a variant's number must be a whole number up to 2^53, found {n}"),
                        variant.span,
                    );
                    next
                }
                None => next,
            };
            if let Some((other, _)) = variants.iter().find(|(_, n)| **n == number) {
                self.error(
                    "S25",
                    format!("'{own}' has the number of '{other}', {number}"),
                    variant.span,
                );
            }
            variants.insert(own.clone(), number);
            next = number + 1;
        }
        self.result.enums.insert(
            name.clone(),
            EnumInfo {
                variants,
                node: Some(item.id),
            },
        );
    }

    /// `impl` blocks are for the types that the program declares (S26).
    fn check_impls(&mut self) {
        for item in self.program.items() {
            let ItemKind::Impl(block) = &item.kind else {
                continue;
            };
            let name = &block.name;
            let own: &str = name.rsplit("::").next().expect("a name");
            if own == VEC {
                if self.program.library != Some(item.span.file) {
                    let message = "'Vec' is a type of the library: 'impl' is for the program's own \
                                   types";
                    self.error("S26", message, block.name_span);
                }
                continue;
            }
            let is_generic = self.generic.structs.contains_key(name);
            if is_generic || self.is_declared(name) {
                self.check_impl_generics(name, &block.generics, block.name_span);
            }
            let message = if is_generic {
                continue;
            } else if self.is_declared(name) {
                let Some(info) = self.result.enums.get(name) else {
                    continue;
                };
                let functions = block.functions.iter().filter_map(|item| match &item.kind {
                    ItemKind::Function(f) => Some((item, f)),
                    _ => None,
                });
                let clashes = functions.filter(|(_, f)| info.variants.contains_key(f.own_name()));
                for (item, f) in clashes.collect::<Vec<_>>() {
                    let message = format!("'{}' is already a variant", f.name);
                    self.error("S26", message, item.span);
                }
                continue;
            } else if Type::builtin(own).is_some()
                || own == "Array"
                || is_builtin_struct(own)
                || is_builtin_enum(own)
            {
                format!("'{own}' is a built-in type: 'impl' is for the program's own types")
            } else {
                format!("unknown type '{own}'")
            };
            self.error_about(name, "S26", message, block.name_span);
        }
    }

    /// Whether the program declares a struct or an enum `name`.
    fn is_declared(&self, name: &str) -> bool {
        let structs = self.result.structs.get(name).map(|s| s.node);
        let node = structs.or_else(|| self.result.enums.get(name).map(|e| e.node));
        node.flatten().is_some()
    }

    pub(super) fn signature(&mut self, item: &Item, f: &'a Function) {
        let mut params: Vec<(Str, Type)> = Vec::new();
        let mut defaults = Vec::new();
        // The block says it if its type is unknown (S15).
        let is_lost = f.owner.as_ref().is_some_and(|o| !self.is_declared(o));
        for p in &f.params {
            let ty = if is_lost && &*p.name == SELF {
                Type::Error
            } else {
                self.resolve_type(&p.ty, true)
            };
            if params.iter().any(|(name, _)| *name == p.name) {
                self.error(
                    "S1",
                    format!("parameter '{}' is declared twice in '{}'", p.name, f.name),
                    p.span,
                );
            }
            if let Some(default) = &p.default {
                defaults.push(self.default_value(default, &ty));
            } else if !defaults.is_empty() {
                self.error(
                    "S27",
                    format!(
                        "parameter '{}' needs a default too: it comes after one that has one",
                        p.name
                    ),
                    p.span,
                );
                defaults.push(Default::Wrong);
            }
            params.push((p.name.clone(), ty));
        }
        let returns = match &f.return_type {
            Some(t) => self.resolve_type(t, false),
            None => Type::Unit,
        };
        let name = &f.name;
        if self.is_free(item, name) {
            self.result.functions.insert(
                name.clone(),
                FunctionSig {
                    name: name.clone(),
                    params,
                    defaults,
                    returns,
                    node: Some(item.id),
                    origin: None,
                },
            );
        }
    }

    /// Whether a function can have this name. If not, that is reported.
    fn is_free(&mut self, item: &Item, name: &Str) -> bool {
        // One of a module can't hide a built-in one there either.
        let own = match &item.kind {
            ItemKind::Function(f) if f.owner.is_none() => name.rsplit("::").next(),
            _ => None,
        };
        let own = own.unwrap_or(name);
        let is_builtin = BUILTIN_FUNCTIONS.contains_key(own)
            || function(own).is_some_and(|op| !op.world || self.result.world);
        let message = if is_builtin {
            format!("'{own}' is a built-in function")
        } else if self.result.functions.contains_key(name)
            || self.generic.functions.contains_key(name)
        {
            format!("function '{name}' is already declared")
        } else {
            return true;
        };
        self.error("S1", message, item.span);
        false
    }

    // Shared variables.

    /// Exposed variables and the variables of remote processors
    /// (MINDUSTRY.md W6, W7). Each holds one MLOG variable, so its type is a
    /// scalar that keeps its meaning when another processor writes it.
    fn collect_shared(&mut self) {
        for item in self.program.items() {
            match &item.kind {
                ItemKind::Remote(r) => self.remote(item.id, &r.name, &r.fields),
                ItemKind::Expose(e) => {
                    let ty = self.shared_type(&e.ty);
                    let name = &e.name;
                    let problem = if self.globals().contains_key(name) {
                        format!("'{name}' is already declared")
                    } else if name.starts_with('_') {
                        format!(
                            "exposed variable '{name}' starts with '_', as the compiler's own \
                             variables do"
                        )
                    } else if is_indexed_content(name) {
                        format!(
                            "exposed variable '{name}' is named like '@{name}', a name keyed \
                             arrays use for their elements"
                        )
                    } else if name.ends_with(char::is_numeric) {
                        format!(
                            "exposed variable '{name}' ends with a digit, as linked blocks' \
                             names do"
                        )
                    } else {
                        self.global(item, name, ty.clone(), BindingKind::Expose);
                        self.result.exposed.insert(name.clone(), ty);
                        continue;
                    };
                    self.error("W6", problem, item.span);
                }
                _ => {}
            }
        }
    }

    fn remote(&mut self, node: NodeId, name: &Str, declared: &[StructField]) {
        let mut fields: IndexMap<Str, Type> = IndexMap::new();
        for f in declared {
            let ty = self.shared_type(&f.ty);
            if fields.contains_key(&f.name) {
                self.error(
                    "W7",
                    format!(
                        "variable '{}' is declared twice for remote processor '{name}'",
                        f.name
                    ),
                    f.span,
                );
            } else {
                fields.insert(f.name.clone(), ty);
            }
        }
        // Another link may have taken its name or its block.
        let linked = self.globals().get(name);
        if linked.is_some_and(|&id| self.result.binding(id).node == node) {
            self.result.remotes.insert(name.clone(), fields);
        }
    }

    fn shared_type(&mut self, expr: &TypeExpr) -> Type {
        let t = self.resolve_type(expr, false);
        if t.is_lenient() || t.is_shared() {
            return t;
        }
        let why = if matches!(t, Type::Enum(_)) {
            "a 'match' on a variant number another processor wrote could jump anywhere"
        } else {
            "it must be one MLOG variable"
        };
        self.error(
            "W6",
            format!("{} can't be shared between processors: {why}", a(&t)),
            expr.span,
        );
        Type::Error
    }

    // Types.

    pub(super) fn resolve_type(&mut self, t: &TypeExpr, allow_ref: bool) -> Type {
        let problem = match &t.kind {
            TypeKind::Unit => return Type::Unit,
            TypeKind::Inferred => return Type::Error,
            TypeKind::Function { name, .. } => {
                return match self.env.args.get(name) {
                    Some(TypeArgument::Type(t)) => t.clone(),
                    _ => Type::Error,
                };
            }
            TypeKind::Tuple(parts) => {
                let parts = parts.iter().map(|t| self.resolve_type(t, false)).collect();
                return self.tuple_type(parts);
            }
            TypeKind::Ref { .. } if !allow_ref => {
                "reference types are only allowed as parameter types".to_owned()
            }
            TypeKind::Ref { inner, .. } if matches!(inner.kind, TypeKind::Ref { .. }) => {
                "references to references are not allowed".to_owned()
            }
            TypeKind::Ref { inner, mutable } => {
                return Type::Ref {
                    inner: Arc::new(self.resolve_type(inner, false)),
                    mutable: *mutable,
                };
            }
            TypeKind::Named { name, args } if &**name == "Array" => match &args[..] {
                [TypeArg::Type(element), size] => {
                    let element = self.resolve_type(element, false);
                    let size = match size {
                        TypeArg::Size(n) => {
                            self.length(Ok(Constant::Number(Number::Int(*n))), t.span)
                        }
                        TypeArg::Type(named) => match &named.kind {
                            TypeKind::Named { name, args } if args.is_empty() => {
                                self.length_named(name, named.span)
                            }
                            _ => {
                                self.error("SEMANTICS.md §2.2", ARRAY_ARGUMENTS, t.span);
                                None
                            }
                        },
                    };
                    return match size {
                        Some(size) => Type::Array(Arc::new(element), size),
                        None => Type::Error,
                    };
                }
                _ => ARRAY_ARGUMENTS.to_owned(),
            },
            TypeKind::Named { name, args }
                if args.is_empty() && self.env.args.contains_key(name) =>
            {
                match &self.env.args[name] {
                    TypeArgument::Type(t) => return t.clone(),
                    TypeArgument::Number(n) => {
                        format!("'{name}' stands for a number, {n}, not a type")
                    }
                }
            }
            TypeKind::Named { name, args }
                if self.generic.structs.contains_key(name) && !self.is_hidden_type(name) =>
            {
                return self.named_instance(name, args, t.span);
            }
            TypeKind::Named { name, args } if !args.is_empty() => {
                format!("'{name}' does not take type arguments")
            }
            TypeKind::Named { name, .. } => {
                if let Some(t) = Type::builtin(name) {
                    return t;
                }
                let is_hidden = self.is_hidden_type(name);
                if self.result.structs.contains_key(name) && !is_hidden {
                    return Type::Struct(name.clone());
                }
                if self.result.enums.contains_key(name) && !is_hidden {
                    return Type::Enum(name.clone());
                }
                format!("unknown type '{name}'{}", renamed(name, None))
            }
        };
        let name = match &t.kind {
            TypeKind::Named { name, .. } => name,
            _ => "",
        };
        self.error_about(name, "SEMANTICS.md §2.2", problem, t.span);
        Type::Error
    }

    /// A struct can't contain itself by value: it would be infinitely large.
    fn check_struct_cycles(&mut self) {
        let structs = &self.result.structs;
        let contents: Vec<Vec<usize>> = structs
            .values()
            .map(|info| {
                info.fields
                    .values()
                    .filter_map(|t| structs.get_index_of(contained(t)?))
                    .collect()
            })
            .collect();

        // Peel off the structs that contain no struct still left, and those
        // that no struct still left contains: they are on no cycle, so
        // neither searching from them nor through them can report anything.
        // Without this, a long chain of structs, each a field of the one
        // before, costs a search from every struct (GRAMMAR.md D16).
        let mut users = vec![Vec::new(); contents.len()];
        for (n, inner) in contents.iter().enumerate() {
            for &i in inner {
                users[i].push(n);
            }
        }
        let mut outs: Vec<usize> = contents.iter().map(Vec::len).collect();
        let mut ins: Vec<usize> = users.iter().map(Vec::len).collect();
        let mut cyclic = vec![true; contents.len()];
        let mut ready: Vec<usize> = (0..contents.len())
            .filter(|&n| outs[n] == 0 || ins[n] == 0)
            .collect();
        while let Some(n) = ready.pop() {
            if !std::mem::replace(&mut cyclic[n], false) {
                continue;
            }
            for (counts, others) in [(&mut outs, &users[n]), (&mut ins, &contents[n])] {
                for &other in others {
                    counts[other] = counts[other].saturating_sub(1);
                    if counts[other] == 0 {
                        ready.push(other);
                    }
                }
            }
        }

        let name = |n: usize| structs.get_index(n).expect("a struct").0;
        let mut found: Vec<(NodeId, String)> = Vec::new();
        let mut reported = vec![false; contents.len()];
        for start in 0..contents.len() {
            // A struct already in a reported cycle can't report again.
            if !cyclic[start] || reported[start] {
                continue;
            }
            let mut stack = vec![(start, vec![start])];
            let mut visited = vec![false; contents.len()];
            while let Some((n, path)) = stack.pop() {
                for &inner in &contents[n] {
                    if inner == start {
                        if !reported[start] {
                            let cycle: Vec<&str> =
                                path.iter().chain([&start]).map(|&n| &**name(n)).collect();
                            found.push((
                                structs[start].node.expect("a built-in is on no cycle"),
                                format!(
                                    "struct '{}' contains itself ({})",
                                    name(start),
                                    cycle.join(" -> ")
                                ),
                            ));
                            for &n in &path {
                                reported[n] = true;
                            }
                        }
                    } else if !visited[inner] && cyclic[inner] {
                        visited[inner] = true;
                        let mut path = path.clone();
                        path.push(inner);
                        stack.push((inner, path));
                    }
                }
            }
        }
        for (node, message) in found {
            let span = self.item_span(node);
            self.error("SEMANTICS.md §2.2", message, span);
        }
    }

    /// Where the function declared by `node` is, or the closure.
    pub(super) fn body_span(&self, node: NodeId) -> Span {
        let closure = self.result.closures.get(&node);
        closure.map_or_else(|| self.item_span(node), |c| c.span)
    }

    pub(super) fn item_span(&self, node: NodeId) -> Span {
        let instances = self.program.instances.iter();
        (self.program.items().chain(instances))
            .find(|item| item.id == node)
            .expect("a declaration of the program")
            .span
    }
}

/// The struct a value of this type holds, itself or in its elements.
pub(super) fn contained(t: &Type) -> Option<&Str> {
    match t {
        Type::Struct(name) => Some(name),
        Type::Array(element, _) => contained(element),
        _ => None,
    }
}
