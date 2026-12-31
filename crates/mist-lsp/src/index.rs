//! Every name in a source, and what it stands for (LSP.md L4).

use mist::semantics::analysis::BUILTIN_FUNCTIONS;
use mist::semantics::catalog::{
    self, BUILTIN_ENUMS, BUILTIN_STRUCTS, is_builtin_enum, is_builtin_struct,
};
use mist::semantics::{Analysis, Binding, BindingId, BindingKind, Resolved, Type};
use mist::source::Span;
use mist::syntax::ast::{
    Bind, Draw, Expr, ExprKind, Generic, Item, ItemKind, Label, NodeId, PatternKind, Program,
    StmtKind, StructField, TypeArg, TypeKind,
};
use mist::syntax::parser::{LIBRARY_FOLDER, MODULES_FOLDER};
use mist::syntax::printer;
use mist::syntax::tokens::{Str, TokenKind};
use mist::syntax::walk::{Node, walk};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::descriptions;
use crate::document::{Document, Module, own};
use crate::names::{self, SENSED_TYPE};

/// What a name stands for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Key {
    /// A variable, by the node that declares it.
    Value(NodeId),
    /// An imported file (GRAMMAR.md D28).
    Module(Str),
    Function(Str),
    Struct(Str),
    Enum(Str),
    /// Another name for a type (GRAMMAR.md D42).
    Alias(Str),
    /// What a type must be able to do (GRAMMAR.md D44).
    Trait(Str),
    /// Of a struct.
    Field(Str, Str),
    /// Of an enum.
    Variant(Str, Str),
    /// Of a built-in type.
    Method(Type, Str),
    /// A function of one of the game's types, by its operation (MINDUSTRY.md W11).
    Operation(&'static str),
    /// Of a remote processor.
    Remote(Str, Str),
    /// A loop's, by the loop.
    Label(NodeId),
}

/// A name in the source, between two offsets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Occurrence {
    pub start: usize,
    pub end: usize,
    pub declaration: bool,
    pub(crate) key: Key,
}

/// What a variable is, for semantic tokens.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Value {
    pub parameter: bool,
    pub readonly: bool,
}

/// What to show for a name, between two offsets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hover {
    pub start: usize,
    pub end: usize,
    /// The Mist that describes it.
    pub code: String,
    /// What it is for, in Markdown.
    pub doc: String,
}

#[derive(Default)]
pub(crate) struct Index {
    /// In the order of the source.
    pub occurrences: Vec<Occurrence>,
    pub values: FxHashMap<NodeId, Value>,
    /// Where what other files declare is, by the file's number.
    pub foreign: FxHashMap<Key, (usize, usize, usize)>,
    details: FxHashMap<Key, String>,
    docs: FxHashMap<Key, String>,
}

impl Index {
    pub fn new(document: &Document, program: &Program, analysis: &Analysis) -> Index {
        let mut builder = Builder {
            document,
            program,
            analysis,
            index: Index::default(),
            methods: FxHashSet::default(),
            lengths: FxHashSet::default(),
            generics: Vec::new(),
        };
        for node in walk(Node::Program(program)) {
            builder.node(node);
        }
        for item in program.items().filter(|item| item.span.file > 0) {
            builder.item(item);
        }
        for (span, name) in &program.aliased {
            builder.qualifier(*span, name);
            let at = builder.document.last_name(*span, own(name));
            builder.add(at, Key::Alias(name.clone()));
        }
        let mut index = builder.index;
        index.occurrences.sort_by_key(|o| (o.start, o.end));
        index
    }

    /// The name at `offset`, or ending there.
    pub fn at(&self, offset: usize) -> Option<&Occurrence> {
        let mut best = None;
        for o in &self.occurrences {
            if o.start <= offset && offset < o.end {
                return Some(o);
            }
            if o.end == offset {
                best = Some(o);
            }
        }
        best
    }

    pub fn detail(&self, key: &Key) -> &str {
        self.details.get(key).map_or("", |s| s)
    }
}

struct Builder<'a> {
    document: &'a Document,
    program: &'a Program,
    analysis: &'a Analysis,
    index: Index,
    /// The field accesses that are callees of method calls.
    methods: FxHashSet<NodeId>,
    /// Where a constant's name is the length in an array's type.
    lengths: FxHashSet<Span>,
    /// The type parameters of the declaration around, and where that is.
    generics: Vec<(&'a Generic, Span)>,
}

impl<'a> Builder<'a> {
    fn add(&mut self, span: Option<Span>, key: Key) {
        self.occurrences(span, key, false);
    }

    fn occurrences(&mut self, span: Option<Span>, key: Key, declaration: bool) {
        if let Some(span) = span.filter(|span| span.file > 0) {
            let place = (span.file as usize, span.start, span.end);
            self.index.foreign.insert(key, place);
            return;
        }
        self.index.occurrences.extend(span.map(|span| Occurrence {
            start: span.start,
            end: span.end,
            declaration,
            key,
        }));
    }

    /// A built-in name, which has no declaration to describe it.
    fn builtin(&mut self, span: Option<Span>, key: Key, detail: String, doc: &str) {
        self.describe(span, &key, detail, doc.to_owned());
        self.add(span, key);
    }

    fn describe(&mut self, span: Option<Span>, key: &Key, detail: String, doc: String) {
        if span.is_some() {
            self.index.details.insert(key.clone(), detail);
            if !doc.is_empty() {
                self.index.docs.insert(key.clone(), doc);
            }
        }
    }

    /// A name where it is declared, in the declaration at `whole`.
    fn declare(&mut self, name: &str, whole: Span, key: Key, detail: String) {
        let span = self.document.name(whole, name);
        let doc = self.document.comment(whole);
        self.describe(span, &key, detail, doc);
        self.occurrences(span, key, true);
    }

    /// The type of a receiver, looking through a reference.
    fn receiver(&self, expr: &Expr) -> Option<&'a Type> {
        self.analysis.types.get(&expr.id).map(Type::referent)
    }

    fn node(&mut self, node: Node<'a>) {
        match node {
            Node::Stmt(stmt) => {
                self.local(stmt.id, stmt.span, true);
                if let StmtKind::Break {
                    label: Some(label), ..
                }
                | StmtKind::Continue(Some(label)) = &stmt.kind
                    && let Some(node) = self.analysis.labels.get(&stmt.id)
                {
                    self.add(Some(label.span), Key::Label(*node));
                }
            }
            Node::Param(p) => {
                self.local(p.id, p.span, true);
                if let TypeKind::Function { .. } = &p.ty.kind {
                    // Which function it is depends on the call.
                    let detail = format!("(parameter) {}: {}", p.name, printer::type_text(&p.ty));
                    if let Some(&id) = self.analysis.declared.get(&p.id) {
                        let key = Key::Value(self.analysis.binding(id).node);
                        self.index.details.insert(key, detail);
                    }
                }
            }
            Node::Generic(g) => {
                let value = Value {
                    parameter: true,
                    readonly: true,
                };
                self.index.values.insert(g.id, value);
                let detail = if g.is_const {
                    format!("(type parameter) const {}", g.name)
                } else {
                    format!("(type parameter) {}", g.name)
                };
                self.describe(Some(g.span), &Key::Value(g.id), detail, String::new());
                self.occurrences(Some(g.span), Key::Value(g.id), true);
                for (name, span) in &g.bounds {
                    self.trait_name(*span, name);
                }
            }
            Node::Item(item) => self.item(item),
            Node::Expr(expr) => self.expr(expr),
            Node::Pattern(p) => {
                self.local(p.id, p.span, false);
                match &p.kind {
                    PatternKind::Variant {
                        enumeration,
                        variant,
                        values,
                    } => {
                        // Its values may have variants of the same name.
                        let first = values.iter().flatten().next();
                        let end = first.map_or(p.span.end, |v| v.span.start);
                        let span = Span { end, ..p.span };
                        match self.analysis.named_binding(p.id) {
                            Some(id) => self.member_constant(span, enumeration, variant, id),
                            None => self.variant(span, enumeration, variant),
                        }
                    }
                    PatternKind::Struct { name, fields, .. } if !is_builtin_struct(name) => {
                        self.type_name(p.span, name);
                        for f in fields {
                            let span = self.document.name(f.span, &f.name);
                            self.add(span, Key::Field(name.clone(), f.name.clone()));
                        }
                    }
                    _ => {}
                }
            }
            Node::Type(t) => {
                if let TypeKind::Named { name, args } = &t.kind {
                    if let ("Array", [_, TypeArg::Type(length)]) = (&**name, &args[..]) {
                        self.lengths.insert(length.span);
                    }
                    for arg in args {
                        if let TypeArg::Length(length) = arg {
                            self.lengths.extend(length.names().iter().map(|t| t.span));
                        }
                    }
                    if self.lengths.contains(&t.span) {
                        self.length(t.span, name);
                    } else {
                        self.type_name(t.span, name);
                    }
                }
            }
            _ => {}
        }
    }

    /// A variable that `node` declares. A comment above a loop, a `ubind` or a `draw`
    /// is about the block.
    fn local(&mut self, node: NodeId, span: Span, commented: bool) {
        let Some(&id) = self.analysis.declared.get(&node) else {
            return;
        };
        let b = self.analysis.binding(id);
        let detail = match b.kind {
            BindingKind::Let => {
                let mutable = if b.mutable { "mut " } else { "" };
                format!(
                    "let {mutable}{}: {}",
                    b.name,
                    self.analysis.shown_type(&b.ty)
                )
            }
            BindingKind::Param => format!("(parameter) {}: {}", b.name, b.ty),
            BindingKind::For => format!("(loop variable) {}: {}", b.name, b.ty),
            BindingKind::Bound if b.ty == Type::Canvas => {
                format!("(drawn on) {}: {}", b.name, b.ty)
            }
            _ => format!("(bound unit) {}: {}", b.name, b.ty),
        };
        let key = self.value(b);
        if commented {
            self.declare(&b.name, span, key, detail);
        } else {
            let span = self.document.name(span, &b.name);
            self.describe(span, &key, detail, String::new());
            self.occurrences(span, key, true);
        }
    }

    /// Where a loop gets its label (GRAMMAR.md D22).
    fn label(&mut self, node: NodeId, label: Option<&Label>) {
        if let Some(l) = label {
            self.declare(
                &l.name,
                l.span,
                Key::Label(node),
                format!("(label) {}", l.name),
            );
        }
    }

    fn value(&mut self, b: &Binding) -> Key {
        // What a `&mut` refers to can be assigned.
        let through = matches!(b.ty, Type::Ref { mutable: true, .. });
        self.index.values.entry(b.node).or_insert(Value {
            parameter: b.kind == BindingKind::Param,
            readonly: !through && !b.mutable && b.kind != BindingKind::Expose,
        });
        Key::Value(b.node)
    }

    /// The parameters that a call names (GRAMMAR.md D40).
    fn named_arguments(&mut self, callee: &Expr, args: &[Expr]) {
        if args.iter().all(|a| a.parameter().is_none()) {
            return;
        }
        let Some(Resolved::Function(name)) = self.analysis.names.get(&callee.id) else {
            return;
        };
        let node = self.analysis.functions.get(name).and_then(|sig| sig.node);
        let mut functions = self.program.functions();
        let Some((_, f)) = functions.find(|(item, _)| Some(item.id) == node) else {
            return;
        };
        for arg in args {
            let Some(name) = arg.parameter() else {
                continue;
            };
            let param = f.params.iter().find(|p| p.name == *name);
            if let Some(&id) = param.and_then(|p| self.analysis.declared.get(&p.id)) {
                let key = self.value(self.analysis.binding(id));
                let here = self.document.name(arg.span, name);
                self.add(here, key);
            }
        }
    }

    fn item(&mut self, item: &'a Item) {
        let generics = match &item.kind {
            ItemKind::Function(f) => f.generics.written(),
            ItemKind::Struct(s) => &s.generics,
            ItemKind::Enum(e) => e.data.as_ref().map_or(&[][..], |d| &d.generics),
            ItemKind::Impl(block) => &block.generics,
            ItemKind::Alias(a) => &a.generics,
            _ => &[],
        };
        self.generics = generics.iter().map(|g| (g, item.span)).collect();
        let analysis = self.analysis;
        let document = self.document;
        let declares = |node: Option<NodeId>| node == Some(item.id);
        let mut global = |name: &Str, readonly: bool, detail: String| {
            // Entered here, as one that clashes with another has no binding.
            let value = Value {
                parameter: false,
                readonly,
            };
            self.index.values.insert(item.id, value);
            self.declare(name, item.span, Key::Value(item.id), detail);
        };
        match &item.kind {
            ItemKind::Link(l) => global(&l.name, true, format!("link {} = {};", l.name, l.block)),
            ItemKind::Const(c) => {
                let binding = analysis.bindings.iter().find(|b| b.node == item.id);
                let ty = binding.map_or(&Type::Error, |b| &b.ty);
                let written = document.file(item.span);
                let value = written.text(c.value.span.start, c.value.span.end);
                global(&c.name, true, format!("const {}: {ty} = {value}", c.name));
            }
            ItemKind::Expose(e) => {
                let ty = analysis.exposed.get(&e.name).unwrap_or(&Type::Building);
                global(&e.name, false, format!("expose {}: {ty};", e.name));
            }
            ItemKind::Remote(r) => {
                global(&r.name, true, format!("remote {} = {}", r.name, r.block));
                let types = analysis.remotes.get(&r.name);
                for f in &r.fields {
                    let ty = types.and_then(|t| t.get(&f.name)).unwrap_or(&Type::Error);
                    self.declare(
                        &f.name,
                        f.span,
                        Key::Remote(r.name.clone(), f.name.clone()),
                        format!("(remote variable) {}.{}: {ty}", r.name, f.name),
                    );
                }
            }
            ItemKind::Function(f) => {
                let sig = analysis.functions.get(&f.name);
                let is_generic = !f.generics.params.is_empty();
                if (is_generic || sig.is_some_and(|sig| declares(sig.node)))
                    && let Some(declaration) = names::declaration(self.document, analysis, f)
                {
                    let detail = declaration.label;
                    let key = Key::Function(f.name.clone());
                    let span = self.document.function_name(item.span);
                    let doc = self.document.comment(item.span);
                    self.describe(span, &key, detail, doc);
                    self.occurrences(span, key, true);
                }
            }
            ItemKind::Processors(_) => {}
            ItemKind::Alias(a) => {
                let written = document.file(item.span);
                let detail = written.text(item.span.start, item.span.end);
                let detail = detail.trim_start_matches("export ").to_owned();
                self.declare(&a.name, item.span, Key::Alias(a.name.clone()), detail);
            }
            ItemKind::Trait(t) => {
                let functions = names::trait_functions(t);
                let detail = format!("trait {} {{ {} }}", t.name, functions.join(", "));
                self.declare(&t.name, item.span, Key::Trait(t.name.clone()), detail);
            }
            ItemKind::Impl(block) => {
                if let Some((name, span)) = &block.of {
                    self.trait_name(*span, name);
                }
                self.type_name(block.name_span, &block.name);
            }
            ItemKind::Import(i) => {
                let end = i.path.rsplit('/').next().expect("a name");
                self.module(document.last_name(i.span, end), &i.module);
                if i.name_span.start > i.span.end {
                    self.module(Some(i.name_span), &i.module);
                }
            }
            ItemKind::Struct(s) if !s.generics.is_empty() => {
                let name = format!("{}{}", s.name, printer::generics(&s.generics));
                let ty = |f: &StructField| printer::type_text(&f.ty);
                let fields: Vec<String> = (s.fields.iter())
                    .map(|f| format!("{}: {}", f.name, ty(f)))
                    .collect();
                let detail = format!("struct {name} {{ {} }}", fields.join(", "));
                self.declare(&s.name, item.span, Key::Struct(s.name.clone()), detail);
                for f in &s.fields {
                    self.declare(
                        &f.name,
                        f.span,
                        Key::Field(s.name.clone(), f.name.clone()),
                        format!("(field) {name}.{}: {}", f.name, ty(f)),
                    );
                }
            }
            ItemKind::Struct(s) => {
                let Some(info) = analysis.structs.get(&s.name).filter(|i| declares(i.node)) else {
                    return;
                };
                let fields = info.fields.iter().map(|(n, t)| (n, t.clone()));
                let detail = format!("struct {} {{ {} }}", s.name, names::fields(fields));
                self.declare(&s.name, item.span, Key::Struct(s.name.clone()), detail);
                for f in &s.fields {
                    self.declare(
                        &f.name,
                        f.span,
                        Key::Field(s.name.clone(), f.name.clone()),
                        format!("(field) {}.{}: {}", s.name, f.name, info.fields[&f.name]),
                    );
                }
            }
            ItemKind::Enum(e) => {
                let Some(info) = analysis.enums.get(&e.name).filter(|i| declares(i.node)) else {
                    return;
                };
                let values = |v: &Str| {
                    let fields = e.data.iter().flat_map(|d| &d.fields);
                    let own = fields.filter(|f| f.name.starts_with(&format!("{v}.")));
                    let types: Vec<String> = own.map(|f| printer::type_text(&f.ty)).collect();
                    if types.is_empty() {
                        String::new()
                    } else {
                        format!("({})", types.join(", "))
                    }
                };
                let list = e.data.as_ref().map(|d| printer::generics(&d.generics));
                let list = list.unwrap_or_default();
                let mut next = 0;
                let variants = info.variants.iter().map(|(name, n)| {
                    let is_next = *n == std::mem::replace(&mut next, n + 1);
                    if is_next {
                        format!("{name}{}", values(name))
                    } else {
                        format!("{name} = {n}")
                    }
                });
                let variants: Vec<String> = variants.collect();
                let detail = format!("enum {}{list} {{ {} }}", e.name, variants.join(", "));
                self.declare(&e.name, item.span, Key::Enum(e.name.clone()), detail);
                for token in self.document.variants(e) {
                    self.declare(
                        &token.text,
                        token.span,
                        Key::Variant(e.name.clone(), token.text.clone()),
                        format!("{}::{}{}", e.name, token.text, values(&token.text)),
                    );
                }
            }
        }
    }

    /// An imported module, where a name of it is.
    fn module(&mut self, here: Option<Span>, name: &str) {
        let key = Key::Module(name.into());
        if let Some(own) = name.strip_prefix(LIBRARY_FOLDER) {
            let doc = descriptions::of(descriptions::MODULES, own);
            self.builtin(here, key, own.to_owned(), doc);
            return;
        }
        let mut files = self.program.files.iter();
        let Some(file) = files.position(|f| *f.module == *name).filter(|n| *n > 0) else {
            return;
        };
        if name.starts_with(MODULES_FOLDER) {
            let doc = descriptions::of(descriptions::MODULES, name);
            self.builtin(here, key, format!("import {name};"), doc);
            return;
        }
        self.index.foreign.insert(key.clone(), (file, 0, 0));
        self.describe(here, &key, format!("import {name};"), String::new());
        self.add(here, key);
    }

    /// The module before a name of another file, `shapes::area`.
    fn qualifier(&mut self, span: Span, path: &str) {
        if span.file == 0
            && let Some((module, _)) = path.split_once("::")
        {
            let imports = &self.program.files[0].imports;
            let mut names = self.document.names(span);
            let here = names.find(|t| imports.get(&t.text).is_some_and(|m| **m == *module));
            self.module(here.map(|t| t.span), module);
        }
    }

    /// The constant that is an array's length (SEMANTICS.md S21).
    fn length(&mut self, span: Span, name: &Str) {
        if self.generic(span, name) {
            return;
        }
        let mut bindings = self.analysis.bindings.iter();
        let constant = bindings.find(|b| b.kind == BindingKind::Const && b.name == *name);
        if let Some(b) = constant {
            let key = self.value(b);
            self.add(Some(span), key);
        } else {
            // An element for each of its values (SEMANTICS.md S49).
            self.type_name(span, name);
        }
    }

    /// A type parameter where it is used, if `name` is one there (S29).
    fn generic(&mut self, span: Span, name: &Str) -> bool {
        let found = self.generics.iter().find(|(g, declaration)| {
            g.name == *name && declaration.start <= span.start && span.end <= declaration.end
        });
        let Some((g, _)) = found else {
            return false;
        };
        let key = Key::Value(g.id);
        self.add(self.document.name(span, name), key);
        true
    }

    fn type_name(&mut self, span: Span, name: &Str) {
        if self.generic(span, name) {
            return;
        }
        self.qualifier(span, name);
        let is_generic = |item: &Item| matches!(&item.kind, ItemKind::Struct(s) if s.name == *name && !s.generics.is_empty());
        let key = if is_builtin_struct(name) || is_builtin_enum(name) {
            return;
        } else if self.analysis.enums.contains_key(name) {
            Key::Enum(name.clone())
        } else if self.analysis.structs.contains_key(name) || self.program.items().any(is_generic) {
            Key::Struct(name.clone())
        } else {
            return;
        };
        self.add(self.document.name(span, name), key);
    }

    fn trait_name(&mut self, span: Span, name: &Str) {
        self.qualifier(span, name);
        let at = self.document.last_name(span, own(name));
        self.add(at, Key::Trait(name.clone()));
    }

    /// `Tank::MAX`, a constant of a type (GRAMMAR.md D36).
    fn member_constant(&mut self, span: Span, owner: &Str, name: &Str, id: BindingId) {
        self.type_name(span, owner);
        let key = self.value(self.analysis.binding(id));
        self.add(self.document.last_name(span, name), key);
    }

    fn variant(&mut self, span: Span, enumeration: &Str, variant: &Str) {
        let here = self.document.last_name(span, variant);
        let key = Key::Variant(enumeration.clone(), variant.clone());
        let builtin = BUILTIN_ENUMS.iter().find(|(n, _)| *n == &**enumeration);
        if let Some((_, variants)) = builtin {
            if variants.contains(&&**variant) {
                let doc =
                    descriptions::of(descriptions::MEMBERS, &format!("{enumeration}.{variant}"));
                self.builtin(here, key, format!("{enumeration}::{variant}"), doc);
            }
        } else if self.analysis.enums.contains_key(enumeration) {
            self.qualifier(span, enumeration);
            let name = self.document.name(span, enumeration);
            self.add(name, Key::Enum(enumeration.clone()));
            self.add(here, key);
        }
    }

    fn expr(&mut self, expr: &'a Expr) {
        match &expr.kind {
            ExprKind::Name(name) if self.analysis.given.contains_key(&expr.id) => {
                let key = self.value(self.analysis.binding(self.analysis.given[&expr.id]));
                self.add(self.document.last_name(expr.span, own(name)), key);
            }
            ExprKind::Name(name) => match self.analysis.names.get(&expr.id) {
                Some(Resolved::Binding(id)) => {
                    self.qualifier(expr.span, name);
                    let key = self.value(self.analysis.binding(*id));
                    self.add(self.document.last_name(expr.span, own(name)), key);
                }
                Some(Resolved::Function(name)) if self.analysis.functions.contains_key(name) => {
                    let name = self.analysis.declared_function(name).clone();
                    self.qualifier(expr.span, &name);
                    let here = self.document.last_name(expr.span, own(&name));
                    self.add(here, Key::Function(name));
                }
                // An enum as the length of an array (SEMANTICS.md S49).
                None if self.analysis.enums.contains_key(name) => {
                    self.type_name(expr.span, name);
                }
                _ => {}
            },
            ExprKind::For(node) => {
                self.local(expr.id, expr.span, false);
                if let Some(index) = &node.index {
                    self.local(index.id, index.span, false);
                }
                self.label(expr.id, node.label.as_ref());
            }
            ExprKind::While { label, .. }
            | ExprKind::Repeat { label, .. }
            | ExprKind::Loop { label, .. } => {
                self.label(expr.id, label.as_ref());
            }
            ExprKind::Bind(Bind { target, .. })
            | ExprKind::Draw(Draw {
                display: target, ..
            }) => {
                let after = Span {
                    start: target.span.end,
                    ..expr.span
                };
                self.local(expr.id, after, false);
            }
            ExprKind::Struct { name, fields, .. } if !is_builtin_struct(name) => {
                self.qualifier(expr.span, name);
                let span = self.document.name(expr.span, name);
                self.add(span, Key::Struct(name.clone()));
                for f in fields {
                    let span = self.document.name(f.span, &f.name);
                    self.add(span, Key::Field(name.clone(), f.name.clone()));
                }
            }
            ExprKind::Variant {
                enumeration,
                variant,
            } => match self.analysis.names.get(&expr.id) {
                // `Position::new(…)` (SEMANTICS.md S26).
                Some(Resolved::Function(path)) => {
                    self.type_name(expr.span, enumeration);
                    let here = self.document.last_name(expr.span, variant);
                    let path = self.analysis.declared_function(path).clone();
                    self.add(here, Key::Function(path));
                }
                Some(Resolved::Binding(id)) => {
                    self.member_constant(expr.span, enumeration, variant, *id);
                }
                None => self.variant(expr.span, enumeration, variant),
            },
            // `largest::<number>`, `Stack::<number, 8>::new` (GRAMMAR.md D27).
            ExprKind::Path(path) => {
                if let Some((owner, _)) = &path.owner {
                    self.type_name(expr.span, owner);
                    if self
                        .analysis
                        .enums
                        .get(owner)
                        .is_some_and(|e| e.variants.contains_key(&path.name))
                    {
                        let here = self.document.last_name(expr.span, &path.name);
                        self.add(here, Key::Variant(owner.clone(), path.name.clone()));
                    }
                } else {
                    self.qualifier(expr.span, &path.name);
                }
                if let Some(Resolved::Function(name)) = self.analysis.names.get(&expr.id) {
                    let name = self.analysis.declared_function(name).clone();
                    let here = self.document.last_name(expr.span, own(&path.name));
                    self.add(here, Key::Function(name));
                }
            }
            ExprKind::Call { callee, args } => {
                self.named_arguments(callee, args);
                // `Marker::new(…)` (MINDUSTRY.md W11).
                if let ExprKind::Variant { .. } = &callee.kind
                    && let Some(op) = self.analysis.operations.get(&expr.id)
                {
                    self.builtin(
                        self.document.last_name(callee.span, op.method()),
                        Key::Operation(op.name),
                        names::operation(op).label,
                        &names::operation_doc(op),
                    );
                }
                if let ExprKind::Field { target, name } = &callee.kind {
                    self.methods.insert(callee.id);
                    if let Some(Resolved::Function(path)) = self.analysis.names.get(&callee.id) {
                        let here = self.document.last_name(callee.span, name);
                        let path = self.analysis.declared_function(path).clone();
                        self.add(here, Key::Function(path));
                        return;
                    }
                    let op = self.receiver(target).and_then(|t| catalog::method(t, name));
                    if let Some(op) = op {
                        let receiver = op.receiver.clone().expect("a method has a receiver");
                        self.builtin(
                            self.document.last_name(callee.span, name),
                            Key::Method(receiver, name.clone()),
                            names::operation(op).label,
                            &names::operation_doc(op),
                        );
                    }
                }
            }
            ExprKind::Field { target, name } if !self.methods.contains(&expr.id) => {
                self.field(expr.span, target, name);
            }
            _ => {}
        }
    }

    fn field(&mut self, span: Span, target: &Expr, name: &Str) {
        let span = self.document.last_name(span, name);
        if let Some(id) = self.analysis.named_binding(target.id) {
            let processor = self.analysis.binding(id);
            if processor.kind == BindingKind::Remote {
                self.add(span, Key::Remote(processor.name.clone(), name.clone()));
                return;
            }
        }
        let receiver = self.receiver(target);
        if &**name == "len" && receiver.is_some_and(|t| t.array_len().is_some()) {
            let key = Key::Field("Array".into(), name.clone());
            let doc = descriptions::of(descriptions::MEMBERS, "Array.len");
            self.builtin(span, key, "(field) Array.len: number".to_owned(), doc);
            return;
        }
        let Some(Type::Struct(s)) = receiver else {
            return;
        };
        let s = self.analysis.declared_struct(s);
        let key = Key::Field(s.clone(), name.clone());
        let builtin = BUILTIN_STRUCTS.iter().find(|(n, _)| *n == &**s);
        let Some((_, fields)) = builtin else {
            self.add(span, key);
            return;
        };
        if let Some((_, t)) = fields.iter().find(|(n, _)| *n == &**name) {
            let doc = descriptions::of(descriptions::MEMBERS, &format!("{s}.{name}"));
            self.builtin(span, key, format!("(field) {s}.{name}: {t}"), doc);
        }
    }
}

// Queries.

impl Document {
    /// Where the name at `offset` is declared.
    pub fn definition(&self, offset: usize) -> Option<(usize, usize)> {
        let index = &self.legible().index;
        let here = index.at(offset)?;
        index
            .occurrences
            .iter()
            .find(|o| o.key == here.key && o.declaration)
            .map(|o| (o.start, o.end))
    }

    /// The file that the name at `offset` is declared in, if it isn't this one, and
    /// where.
    pub fn foreign_definition(&self, offset: usize) -> Option<(&Module, (usize, usize))> {
        let document = self.legible();
        let here = document.index.at(offset)?;
        let (file, start, end) = *document.index.foreign.get(&here.key)?;
        if document.program()?.is_library(u32::try_from(file).ok()?) {
            return None; // it is no file of the disk
        }
        Some((document.modules.get(file - 1)?, (start, end)))
    }

    /// Everywhere the name at `offset` is written.
    pub fn references(&self, offset: usize, declarations: bool) -> Vec<(usize, usize)> {
        let index = &self.legible().index;
        let Some(here) = index.at(offset) else {
            return Vec::new();
        };
        index
            .occurrences
            .iter()
            .filter(|o| o.key == here.key && (declarations || !o.declaration))
            .map(|o| (o.start, o.end))
            .collect()
    }

    /// What to show for the name or the literal at `offset` (L7).
    pub fn hover(&self, offset: usize) -> Option<Hover> {
        self.legible().shown(offset)
    }

    fn shown(&self, offset: usize) -> Option<Hover> {
        if let Some(here) = self.index.at(offset)
            && let Some(detail) = self.index.details.get(&here.key)
        {
            let lists = matches!(
                here.key,
                Key::Function(_)
                    | Key::Method(..)
                    | Key::Operation(_)
                    | Key::Struct(_)
                    | Key::Enum(_)
            );
            return Some(Hover {
                start: here.start,
                end: here.end,
                code: if lists {
                    names::spread(&self.shortened(detail))
                } else {
                    self.shortened(detail)
                },
                doc: self.index.docs.get(&here.key).cloned().unwrap_or_default(),
            });
        }
        let checked = self.checked.as_ref()?;
        let at =
            (self.tokens.iter()).position(|t| t.span.start <= offset && offset < t.span.end)?;
        let token = &self.tokens[at];
        let (code, doc) = match token.kind {
            TokenKind::Ident => {
                let (code, doc) = {
                    let next = self.tokens.get(at + 1);
                    let is_called = next.is_some_and(|t| t.kind == TokenKind::LParen);
                    names::builtin(&token.text, is_called).or_else(|| keyword(&token.text))?
                };
                (names::spread(&code), doc)
            }
            TokenKind::AtIdent
            | TokenKind::Number
            | TokenKind::String
            | TokenKind::True
            | TokenKind::False
            | TokenKind::Null => {
                let t = walk(Node::Program(&checked.program)).find_map(|node| match node {
                    Node::Expr(e) if e.span == token.span => {
                        Some(checked.analysis.types.get(&e.id))
                    }
                    _ => None,
                })??;
                match (t, token.text.strip_prefix('@')) {
                    (Type::Error, _) => return None,
                    (Type::Property, Some(name)) => {
                        let t = catalog::property(name)
                            .map_or(SENSED_TYPE.to_owned(), ToString::to_string);
                        let doc = descriptions::of(descriptions::PROPERTIES, name);
                        (format!("{}: {t}", token.text), doc.to_owned())
                    }
                    (t, name) => (
                        self.shortened(&format!("{}: {t}", token.text)),
                        match name {
                            Some(n) => descriptions::of(descriptions::VARIABLES, n).to_owned(),
                            None => keyword(&token.text).map(|(_, doc)| doc).unwrap_or_default(),
                        },
                    ),
                }
            }
            _ => keyword(&token.text)?,
        };
        Some(Hover {
            start: token.span.start,
            end: token.span.end,
            code,
            doc,
        })
    }
}

/// The form of a keyword and what it does.
fn keyword(word: &str) -> Option<(String, String)> {
    let (form, doc) = descriptions::keyword(word)?;
    Some((form.to_owned(), doc.to_owned()))
}

/// Whether a called name is one of the compiler's own functions.
pub(crate) fn is_builtin_function(analysis: &Analysis, callee: NodeId) -> bool {
    matches!(analysis.names.get(&callee), Some(Resolved::Function(name))
        if !analysis.functions.contains_key(name) && BUILTIN_FUNCTIONS.contains_key(&**name))
}
