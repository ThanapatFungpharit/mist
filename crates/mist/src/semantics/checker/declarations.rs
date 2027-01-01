//! Declarations (SEMANTICS.md §1.1, §2.2; GRAMMAR.md D30).

use std::rc::Rc;
use std::sync::Arc;

use indexmap::IndexMap;
use rustc_hash::{FxHashMap, FxHashSet};

use super::constants::too_large;
use super::generics::{Env, variants_of};
use super::overloads::already_has;
use super::{Checker, Scope, a};
use crate::numbers::{EXACT_INT, Number};
use crate::processors::{Allocation, Kind, MOST, number};
use crate::semantics::analysis::{
    BUILTIN_FUNCTIONS, Binding, BindingId, BindingKind, Default, EnumInfo, FunctionSig, StructInfo,
    TAG, TypeArgument,
};
use crate::semantics::catalog::{
    BUILTIN_ENUMS, BUILTIN_STRUCTS, function, is_builtin_enum, is_builtin_struct,
    is_indexed_content, method, renamed,
};
use crate::semantics::constants::{Constant, MAX_ELEMENTS};
use crate::semantics::types::Type;
use crate::source::Span;
use crate::syntax::ast::{
    Function, Import, Item, ItemKind, NOTHING, NodeId, Param, ProcessorEntry, ProcessorValue, SELF,
    Struct, StructField, TypeArg, TypeExpr, TypeKind, Variant,
};
use crate::syntax::parser::{ARRAY, LIBRARY_FOLDER, VEC};
use crate::syntax::tokens::Str;

/// What `processors` calls the one that runs the program.
const MAIN: &str = "main";
/// The kind of a world processor (MINDUSTRY.md W10).
const WORLD: &str = "world";

const ARRAY_ARGUMENTS: &str = "'Array' takes an element type and a length: Array<T, N>";

/// The name and the block of a link or a remote processor.
fn linked(item: &Item) -> Option<(&Str, &Str)> {
    match &item.kind {
        ItemKind::Link(l) => Some((&l.name, &l.block)),
        ItemKind::Remote(r) => Some((&r.name, &r.block)),
        _ => None,
    }
}

impl<'a> Checker<'a> {
    // The processors of the program (GRAMMAR.md D30).

    pub(super) fn processors(&mut self) {
        let mut found = self.program.items().filter_map(|item| match &item.kind {
            ItemKind::Processors(p) => Some((item, p)),
            _ => None,
        });
        let Some((item, declared)) = found.next() else {
            return;
        };
        for (other, _) in found {
            self.error("D30", "the processors are already declared", other.span);
        }
        let is_count = |e: &ProcessorEntry| matches!(e.value, ProcessorValue::Count(_));
        let counts = declared.entries.iter().filter(|e| is_count(e)).count();
        let mut seen: FxHashSet<&str> = FxHashSet::default();
        let repeated = (declared.entries.iter()).find(|e| !seen.insert(&e.name));
        self.result.allocation = if declared.entries.is_empty() {
            let message = "name the main processor, as in 'processors { main: logic }'";
            self.error("D30", message, item.span);
            None
        } else if let Some(entry) = repeated {
            let message = format!("'{}' is given twice", entry.name);
            self.error("D30", message, entry.span);
            None
        } else if counts == declared.entries.len() {
            self.counted(item, &declared.entries)
        } else if counts == 0 {
            self.named(item, &declared.entries)
        } else {
            let message = "give the kind of each block, as in 'main: hyper', or one count, as in \
                           'logic: 4', not both";
            self.error("D30", message, item.span);
            None
        };
    }

    /// `processors { logic: 4 }`: as many of one kind, the main one included.
    fn counted(&mut self, item: &Item, entries: &[ProcessorEntry]) -> Option<Allocation> {
        let mut counts = Vec::new();
        for entry in entries {
            let ProcessorValue::Count(n) = &entry.value else {
                unreachable!("a kind among counts");
            };
            let name = &entry.name;
            let (rule, problem) = match (Kind::named(name), n) {
                (Some(kind), Number::Int(n)) if (1..=i128::from(MOST)).contains(n) => {
                    counts.push((kind, *n as u32));
                    continue;
                }
                (Some(_), _) => {
                    let message =
                        format!("'{name}' must be a whole number of processors, from 1 to {MOST}");
                    ("D30", message)
                }
                (None, _) if &**name == WORLD => {
                    let message = "a world processor has no helpers: write \
                                   'processors { main: world }'";
                    self.result.world = true;
                    ("W10", message.to_owned())
                }
                (None, _) => {
                    let message = format!(
                        "'{name}' isn't a kind of processor; use 'micro', 'logic' or 'hyper'"
                    );
                    ("D30", message)
                }
            };
            self.error(rule, problem, entry.span);
        }
        if counts.len() < entries.len() {
            return None;
        }
        let blocks = self.program.items().filter_map(linked);
        let last = blocks.filter_map(|(_, block)| number(block)).max();
        let last = last.unwrap_or(0);
        if let [(kind, count)] = counts[..] {
            return Some(Allocation::of_kind(kind, count, last));
        }
        // In which order to link them only shows once they have names.
        let named = Allocation::of_counts(&counts, last).expect("a processor");
        let message = format!(
            "name each processor when their kinds differ:\n  {}",
            named.declaration()
        );
        self.error("D30", message, item.span);
        None
    }

    /// `processors { main: hyper, processor1: logic }`: the kind of each.
    fn named(&mut self, item: &Item, entries: &[ProcessorEntry]) -> Option<Allocation> {
        let is_world =
            |e: &ProcessorEntry| matches!(&e.value, ProcessorValue::Kind(k) if &**k == WORLD);
        let main = entries.iter().find(|e| &*e.name == MAIN);
        if main.is_some_and(is_world) {
            self.result.world = true;
            if entries.len() > 1 {
                self.error("W10", "a world processor has no helpers", item.span);
            }
            return None;
        }
        let mut main_kind = None;
        let mut helpers = Vec::new();
        let mut is_ok = true;
        for entry in entries {
            let name = &*entry.name;
            let ProcessorValue::Kind(kind) = &entry.value else {
                unreachable!("a count among kinds");
            };
            let block = number(name);
            let link = (self.program.items().filter_map(linked)).find(|(_, b)| ***b == *name);
            let problem = if name != MAIN && block.is_none() {
                format!(
                    "'{name}' isn't a processor; name 'main', or a linked block such as \
                     'processor1'"
                )
            } else if let Some((link, _)) = link {
                format!(
                    "block '{name}' is already linked as '{link}': a helper is a block of its own"
                )
            } else if is_world(entry) {
                let message = "a world processor can't be a helper";
                self.error("W10", message, entry.span);
                is_ok = false;
                continue;
            } else if let Some(kind) = Kind::named(kind) {
                match block {
                    Some(n) => helpers.push((n, kind)),
                    None => main_kind = Some(kind),
                }
                continue;
            } else {
                format!(
                    "'{kind}' isn't a kind of processor; use 'micro', 'logic', 'hyper' or 'world'"
                )
            };
            self.error("D30", problem, entry.span);
            is_ok = false;
        }
        if main.is_none() {
            let message = "'main' is missing: give the kind of the processor that runs the \
                           program, as in 'main: logic'";
            self.error("D30", message, item.span);
        }
        main_kind
            .filter(|_| is_ok)
            .map(|main| Allocation::new(main, helpers))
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
        // Every file imports the library's (S51).
        let files = self.program.files.iter().map(|file| &file.module);
        let mut modules = files.filter(|module| !module.starts_with(LIBRARY_FOLDER));
        let found = modules.find(|module| module.rsplit('/').next() == Some(name));
        let Some(module) = found.filter(|_| !name.is_empty()) else {
            return false;
        };
        let message = format!("module '{name}' isn't imported here: write 'import {module};'");
        self.error("D28", message, span);
        true
    }

    // A module doesn't see what the program's own file declares (S30). Only that has a
    // name without a module's before it, but for what the library declares.

    /// Whether `name`, as it is written here, is a type that this file doesn't see.
    pub(super) fn is_hidden_type(&self, name: &str) -> bool {
        let is_foreign =
            self.file > 0 && !name.contains("::") && !self.program.is_library_type(name);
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
                ItemKind::Alias(a) => a.name.clone(),
                ItemKind::Trait(t) => t.name.clone(),
                ItemKind::Const(c) if c.owner.is_none() => file.full(&c.name),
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
                    variants: None,
                    defaults: IndexMap::new(),
                },
            );
        }
        self.collect_links();
        // Constants need the enums, and the fields of structs the constants.
        let structs = self.collect_types();
        self.collect_traits();
        for item in self.program.items() {
            self.enter_file(item);
            self.check_bounds(match &item.kind {
                ItemKind::Function(f) => f.generics.own(),
                ItemKind::Struct(s) => &s.generics,
                ItemKind::Enum(e) => e.data.as_ref().map_or(&[], |d| &d.generics),
                _ => &[],
            });
        }
        self.collect_constants();
        for item in self.program.items() {
            // A generic one is checked where it is used.
            if let ItemKind::Alias(a) = &item.kind
                && a.generics.is_empty()
            {
                self.enter_file(item);
                self.resolve_type(&a.ty, false);
            }
        }
        self.collect_fields(structs);
        self.check_struct_cycles();
        self.is_collected = true;
        self.check_array_sizes();
        self.file = 0;
        self.collect_shared();
        self.check_impls();
        for item in self.program.items() {
            self.enter_file(item);
            if let ItemKind::Function(f) = &item.kind {
                if f.generics.params.is_empty() {
                    self.signature(item, f);
                } else if !f.is_required && self.is_free(item, &f.name) {
                    self.generic_function(item, f);
                }
            }
        }
        // A constant may call a function, and the default of a parameter use one.
        self.check_constants();
        self.field_defaults();
        for item in self.program.items() {
            self.enter_file(item);
            if let ItemKind::Function(f) = &item.kind
                && f.generics.params.is_empty()
            {
                self.defaults(item, f);
            }
        }
    }

    /// Links and remote processors (MINDUSTRY.md W1, W7).
    fn collect_links(&mut self) {
        let mut blocks: FxHashSet<&str> = FxHashSet::default();
        for item in self.program.items() {
            let Some((name, block)) = linked(item) else {
                continue;
            };
            let kind = match item.kind {
                ItemKind::Remote(_) => BindingKind::Remote,
                _ => BindingKind::Link,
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
        // One of a type has its whole name already (D36).
        let full = if name.contains("::") {
            name.clone()
        } else {
            self.program.files[item.span.file as usize].full(name)
        };
        if kind == BindingKind::Const && full.contains("::") {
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
                ItemKind::Alias(a) => &a.name,
                ItemKind::Trait(t) => &t.name,
                _ => continue,
            };
            let own: &str = name.rsplit("::").next().expect("a name");
            let is_library = self.program.is_library(item.span.file);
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
                let s = match &item.kind {
                    ItemKind::Trait(_) => None,
                    ItemKind::Alias(a) => {
                        self.check_generics(&a.generics);
                        None
                    }
                    ItemKind::Struct(s) => Some(s),
                    ItemKind::Enum(e) => {
                        self.enumeration(item, name, &e.variants);
                        e.data.as_ref()
                    }
                    _ => unreachable!("a type"),
                };
                if let Some(s) = s.filter(|s| !s.generics.is_empty()) {
                    self.check_generics(&s.generics);
                    self.generic.structs.insert(name.clone(), (item, s));
                } else if let Some(s) = s {
                    structs.push((item, s));
                    let info = StructInfo {
                        fields: IndexMap::new(),
                        node: Some(item.id),
                        origin: None,
                        variants: variants_of(s),
                        defaults: IndexMap::new(),
                    };
                    self.result.structs.insert(name.clone(), info);
                }
                continue;
            };
            self.error("S1", format!("'{own}' {problem}"), item.span);
        }
        structs
    }

    fn collect_fields(&mut self, structs: Vec<(&'a Item, &'a Struct)>) {
        for (item, s) in structs {
            self.enter_file(item);
            self.result.structs[&s.name].fields = self.declared_fields(s);
            self.leave_defaults(&s.name, s, self.env.clone());
        }
    }

    /// Notes the defaults of a struct's fields, which may use constants: they are checked
    /// once those are.
    pub(super) fn leave_defaults(&mut self, own: &Str, s: &'a Struct, env: Rc<Env>) {
        let names = s.fields.iter().filter(|f| f.default.is_some());
        let defaults: IndexMap<Str, Default> =
            names.map(|f| (f.name.clone(), Default::Wrong)).collect();
        if !defaults.is_empty() {
            self.result.structs[own].defaults = defaults;
            self.open_defaults.push_back((own.clone(), s, env));
        }
    }

    /// Checks the defaults of fields (S37).
    pub(super) fn field_defaults(&mut self) {
        while let Some((own, s, env)) = self.open_defaults.pop_front() {
            for f in &s.fields {
                let (Some(default), Some(ty)) = (
                    &f.default,
                    self.result.structs[&own].fields.get(&f.name).cloned(),
                ) else {
                    continue;
                };
                let found = self.within(env.clone(), |checker| {
                    checker.file = default.span.file as usize;
                    checker.default_value(default, &ty)
                });
                self.result.structs[&own]
                    .defaults
                    .insert(f.name.clone(), found);
            }
        }
    }

    pub(super) fn declared_fields(&mut self, s: &Struct) -> IndexMap<Str, Type> {
        let mut fields: IndexMap<Str, Type> = IndexMap::new();
        if !s.variants.is_empty() {
            fields.insert(TAG.into(), Type::Enum(s.name.clone()));
        }
        for f in &s.fields {
            let ty = self.resolve_type(&f.ty, false);
            // A variant declared twice is reported already.
            if !s.variants.is_empty() {
                fields.entry(f.name.clone()).or_insert(ty);
            } else if fields.contains_key(&f.name) {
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

    /// Each `impl` block is for a type that is known (S26, S44).
    fn check_impls(&mut self) {
        for item in self.program.items() {
            let ItemKind::Impl(block) = &item.kind else {
                continue;
            };
            let name = &block.name;
            self.enter_file(item);
            if self.has_impls(name) && !self.is_hidden_type(name) {
                self.check_impl_generics(name, &block.generics, block.name_span);
                for item in &block.members {
                    if let ItemKind::Function(f) = &item.kind {
                        self.check_member(name, block.of.is_some(), item, f);
                    }
                }
                continue;
            }
            let own: &str = name.rsplit("::").next().expect("a name");
            let message = if self.program.files[self.file].aliases.contains(name) {
                format!("'{own}' stands for another type: write 'impl' for that")
            } else {
                format!("unknown type '{own}'")
            };
            self.error_about(name, "S26", message, block.name_span);
        }
    }

    /// Whether the type `name` can have the function `f` that an `impl` block gives it, which
    /// may be of a trait.
    fn check_member(&mut self, name: &Str, is_of_trait: bool, item: &Item, f: &Function) {
        let own = f.own_name();
        let variants = self.result.enums.get(name).map(|info| &info.variants);
        if variants.is_some_and(|v| v.contains_key(own)) {
            let message = format!("'{}' is already a variant", f.name);
            return self.error("S26", message, item.span);
        }
        if f.is_operator
            && !(is_of_trait && **name == *"number")
            && !self.check_operator(name, item, f)
        {
            return;
        }
        if !is_of_trait {
            return self.check_layer(name, item, f);
        }
        let is_method = Type::builtin(name).is_some_and(|t| method(&t, own).is_some());
        if is_method || function(&f.name).is_some() {
            let kind = if is_method { "method" } else { "function" };
            let message = format!("'{name}' has a {kind} '{own}' already");
            self.error("S44", message, item.span);
        }
    }

    /// Whether an operator of the type `name` has that type for a value of its own (S45),
    /// which is reported if not.
    fn check_operator(&mut self, name: &Str, item: &Item, f: &Function) -> bool {
        let symbol = f.written_name();
        let is_it = |p: &Param| {
            let t = match &p.ty.kind {
                TypeKind::Ref { inner, .. } => &inner.kind,
                kind => kind,
            };
            matches!(t, TypeKind::Named { name: own, .. } if **own == **name)
        };
        let message = if **name == *"number" {
            format!(
                "numbers have the game's operators: write this one in the 'impl' block of the \
                 other type, 'operator {symbol}(number: number, value: &Self)'"
            )
        } else if !f.is_on_right() {
            return true;
        } else if is_it(&f.params[0]) {
            format!("the value on the left is 'self': write 'operator {symbol}(self, other: …)'")
        } else if !is_it(&f.params[1]) {
            format!(
                "one value of an operator has the type '{name}': 'self' on the left, or the \
                 second one, 'operator {symbol}(other: …, value: &Self)'"
            )
        } else {
            return true;
        };
        self.error("S45", message, item.span);
        false
    }

    /// Whether `impl` blocks can be for the type `name`: one of the program or a built-in
    /// one (S44).
    pub(super) fn has_impls(&self, name: &str) -> bool {
        self.generic.structs.contains_key(name)
            || self.is_declared(name)
            || Type::builtin(name).is_some()
            || *name == *ARRAY
            || is_builtin_struct(name)
            || is_builtin_enum(name)
    }

    /// Whether the program declares a struct or an enum `name`.
    pub(super) fn is_declared(&self, name: &str) -> bool {
        let structs = self.result.structs.get(name).map(|s| s.node);
        let node = structs.or_else(|| self.result.enums.get(name).map(|e| e.node));
        node.flatten().is_some()
    }

    pub(super) fn signature(&mut self, item: &Item, f: &'a Function) {
        let mut params: Vec<(Str, Type)> = Vec::new();
        // The block says it if its type is unknown (S15).
        let is_known = |o: &Str| self.has_impls(o) || o.starts_with("Array<");
        let is_lost = f.owner.as_ref().is_some_and(|o| !is_known(o));
        for p in &f.params {
            let ty = if is_lost && &*p.name == SELF {
                Type::Error
            } else {
                self.resolve_type(&p.ty, true)
            };
            if *p.name != *NOTHING && params.iter().any(|(name, _)| *name == p.name) {
                self.error(
                    "S1",
                    format!("parameter '{}' is declared twice in '{}'", p.name, f.name),
                    p.span,
                );
            }
            params.push((p.name.clone(), ty));
        }
        let returns = match &f.return_type {
            Some(t) if matches!(t.kind, TypeKind::Function { .. }) => {
                self.returned_type(item, f, t)
            }
            Some(t) => self.resolve_type(t, false),
            None => Type::Unit,
        };
        // Constants may call it before its defaults are checked: how many there are counts.
        let first = f.params.iter().position(|p| p.default.is_some());
        let defaults = f.params.len() - first.unwrap_or(f.params.len());
        let name = &f.name;
        // One in a function has a name of its own even if it may not be called that.
        let is_free = self.is_free(item, name);
        let is_inner =
            (self.program.files[item.span.file as usize].nested.iter()).any(|n| n.full == *name);
        if is_free || is_inner && !self.result.functions.contains_key(name) {
            self.result.functions.insert(
                name.clone(),
                FunctionSig {
                    name: name.clone(),
                    params,
                    defaults: vec![Default::Wrong; defaults],
                    returns,
                    node: Some(item.id),
                    origin: None,
                },
            );
        }
    }

    /// Checks the defaults of a function's parameters (S27).
    pub(super) fn defaults(&mut self, item: &Item, f: &'a Function) {
        let own = self.result.functions.get(&f.name);
        let types: Vec<Type> = match own.filter(|sig| sig.node == Some(item.id)) {
            Some(sig) => sig.params.iter().map(|(_, ty)| ty.clone()).collect(),
            None => vec![Type::Error; f.params.len()],
        };
        let mut defaults = Vec::new();
        for (p, ty) in f.params.iter().zip(&types) {
            if let Some(default) = &p.default {
                defaults.push(self.default_value(default, ty));
            } else if !defaults.is_empty() {
                let message = format!(
                    "parameter '{}' needs a default too: it comes after one that has one",
                    p.name
                );
                self.error("S27", message, p.span);
                defaults.push(Default::Wrong);
            }
        }
        if let Some(sig) = self.result.functions.get_mut(&f.name)
            && sig.node == Some(item.id)
        {
            sig.defaults = defaults;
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
            || function(own)
                .is_some_and(|op| op.owner().is_none() && (!op.world || self.result.world));
        let message = if is_builtin {
            format!("'{own}' is a built-in function")
        } else if self.result.functions.contains_key(name)
            || self.generic.functions.contains_key(name)
        {
            // A second one that adds to the first needs to say so.
            if let ItemKind::Function(f) = &item.kind
                && let Some(owner) = &f.owner
                && self.layers.can_overload(owner, f)
            {
                if self.is_of_trait_below(owner, item, f) {
                    return false;
                }
                self.error("S52", already_has(owner, "function", f), item.span);
                return false;
            }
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
                        TypeArg::Length(length) => {
                            let size = self.calculated(length, t.span);
                            size.and_then(|n| self.length(Ok(Constant::Number(n)), t.span))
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
                        Some(size) => self.array_of(element, size, t.span),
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
            TypeKind::Named { name, args }
                if !args.is_empty()
                    && (Type::builtin(name).is_some()
                        || self.env.args.contains_key(name)
                        || self.is_trait(name)
                        || self.result.structs.contains_key(name)
                        || self.result.enums.contains_key(name)) =>
            {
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
                if self.is_trait(name) {
                    format!(
                        "'{name}' is a trait, not a type: write 'func f<T: {name}>(x: T)' for any \
                         type that has it"
                    )
                } else {
                    let why = self.why_no_map(name);
                    format!("unknown type '{name}'{}{why}", renamed(name, None))
                }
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
                                    "{} '{}' contains itself ({})",
                                    if structs[start].variants.is_some() {
                                        "enum"
                                    } else {
                                        "struct"
                                    },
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

    // How large arrays are.

    /// The type of an array of `size` elements, written at `span`, or an error if it is too
    /// large.
    pub(super) fn array_of(&mut self, element: Type, size: u64, span: Span) -> Type {
        let array = Type::Array(Arc::new(element), size);
        if !self.is_collected && contained(&array).is_some() {
            // The structs in it may not have their fields yet.
            self.unsized_arrays
                .push((array.clone(), span, self.env.clone()));
            return array;
        }
        if self.is_too_long(&array) {
            self.error("SEMANTICS.md §2.2", too_large(), span);
            return Type::Error;
        }
        array
    }

    /// Reports the arrays that were left unchecked until structs had their fields.
    fn check_array_sizes(&mut self) {
        let mut reported = FxHashSet::default();
        for (array, span, env) in std::mem::take(&mut self.unsized_arrays) {
            // An alias is resolved wherever it is used.
            if self.is_too_long(&array) && reported.insert(span) {
                self.within(env, |checker| {
                    checker.error("SEMANTICS.md §2.2", too_large(), span);
                });
            }
        }
    }

    fn is_too_long(&mut self, array: &Type) -> bool {
        self.count_elements(array);
        let Type::Array(element, size) = array else {
            return false;
        };
        size.saturating_mul(self.elements_in(element).max(1)) > MAX_ELEMENTS
    }

    /// Finds how many elements the structs in `t` have, those further in first: a chain of
    /// them can be any length.
    fn count_elements(&mut self, t: &Type) {
        let mut stack: Vec<Str> = contained(t).into_iter().cloned().collect();
        let mut open = FxHashSet::default();
        while let Some(name) = stack.last().cloned() {
            if self.element_counts.contains_key(&name) {
                stack.pop();
                continue;
            }
            let fields = &self.result.structs[&name].fields;
            if open.insert(name.clone()) {
                let inner = fields.values().filter_map(contained);
                stack.extend(inner.filter(|name| !open.contains(*name)).cloned());
                continue;
            }
            let counts = fields.values().map(|t| self.elements_in(t));
            let count = counts.fold(0, u64::saturating_add);
            self.element_counts.insert(name, count);
            stack.pop();
        }
    }

    /// How many elements the arrays in a value of `t` have together. One that is too large
    /// counts for nothing: it is reported where it is written.
    fn elements_in(&self, t: &Type) -> u64 {
        match t {
            // One that isn't counted yet contains itself.
            Type::Struct(name) => self.element_counts.get(name).copied().unwrap_or(0),
            Type::Array(element, size) => {
                let count = size.saturating_mul(self.elements_in(element).max(1));
                if count > MAX_ELEMENTS { 0 } else { count }
            }
            _ => 0,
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
