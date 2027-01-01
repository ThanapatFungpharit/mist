//! Completion (LSP.md L5).

use indexmap::IndexMap;
use mist::semantics::analysis::{BUILTIN_FUNCTIONS, StructInfo};
use mist::semantics::catalog::{
    BUILTIN_ENUMS, BUILTIN_STRUCTS, CONSTANTS, PROPERTIES, functions, is_builtin_enum,
    is_builtin_struct, methods,
};
use mist::semantics::layers::{Layers, Viewer};
use mist::semantics::types::BUILTIN_TYPES;
use mist::semantics::{BindingKind, Type};
use mist::syntax::ast::{
    Alias, Expr, ExprKind, Function, ItemKind, NodeId, Param, Pattern, PatternKind, Stmt, StmtKind,
    StructField, Trait, TypeKind, member_path,
};
use mist::syntax::parser::{
    DECLARING, LIBRARY_FOLDER, MAP, MODULES_FOLDER, OPERATOR, OPTION, OVERLOAD, RANGE, RESULT,
    SHORT, VEC,
};
use mist::syntax::printer;
use mist::syntax::recovery::{closers, recovered};
use mist::syntax::tokenize;
use mist::syntax::tokens::Str;
use mist::syntax::tokens::{KEYWORDS, Token, TokenKind};
use mist::syntax::walk::{Node, walk};
use rustc_hash::FxHashMap;

use crate::descriptions;
use crate::document::{Checked, Document, own};
use crate::names::{self, SENSED_TYPE};

/// Stands for the word being written, so that the source parses.
const PLACEHOLDER: &str = mist::syntax::parser::TYPING;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletionKind {
    Keyword,
    Function,
    Method,
    Variable,
    Field,
    Struct,
    Enum,
    Variant,
    Constant,
    Type,
    Module,
    /// One on the way to a module, in an `import`.
    Folder,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    pub label: String,
    pub kind: CompletionKind,
    pub detail: String,
    /// What it is for, in Markdown.
    pub doc: String,
    /// What to write instead of the label, for a client that takes snippets.
    pub snippet: &'static str,
}

impl Completion {
    pub(crate) fn new(
        label: impl Into<String>,
        kind: CompletionKind,
        detail: impl Into<String>,
        doc: impl Into<String>,
    ) -> Completion {
        Completion {
            label: label.into(),
            kind,
            detail: detail.into(),
            doc: doc.into(),
            snippet: "",
        }
    }
}

/// What stands before the `.` of the word being written.
pub(crate) enum Receiver<'a> {
    /// A struct of this name.
    Struct(&'a str),
    /// A remote processor of this name.
    Remote(&'a str),
    /// Something with methods, if any.
    Value(&'a Type),
}

impl Document {
    /// What can be written at `offset`.
    pub fn completions(&self, offset: usize) -> Vec<Completion> {
        let chars = self.lines.chars();
        let start = word_start(chars, offset);
        // An error: in a string or a comment left open.
        let Ok(tokens) = tokenize(&self.text(0, start)) else {
            return Vec::new();
        };
        if self.in_line_comment(start) {
            return Vec::new();
        }
        if let Some(found) = self.import_completions(&tokens, start) {
            return found;
        }
        let before = |n: usize| tokens.iter().rev().nth(n);
        let previous = before(1).map(|t| t.kind);
        if chars[start..offset].first() == Some(&'@') {
            let sensed = previous == Some(TokenKind::LParen)
                && before(2).is_some_and(|t| &*t.text == "sensor");
            return constants(sensed);
        }
        let word = chars[start..].iter().take_while(|&&c| is_word(c)).count();
        let rest = chars[start + word..].iter().take_while(|&&c| c != '\n');
        let is_last = rest.copied().all(|c| " \t\r)]};".contains(c));
        if let Some(word) = word_of_place(&tokens[..tokens.len() - 1]) {
            let doc = descriptions::keyword(word).map_or("", |(_, text)| text);
            let mut found = Completion::new(word, CompletionKind::Keyword, "", doc);
            if is_last {
                found.snippet = descriptions::of(descriptions::SNIPPETS, word);
            }
            return vec![found];
        }
        let patched = self.patched(start);
        let document = patched.as_ref().unwrap_or(self.legible());
        let mut found = match previous {
            Some(TokenKind::ColonColon) => {
                let name = before(2).map_or("", |t| &t.text);
                let outer = before(3).filter(|t| t.kind == TokenKind::ColonColon);
                match outer.and(before(4)) {
                    Some(module) => members_of(patched.as_ref(), &member_path(&module.text, name)),
                    None => members_of(patched.as_ref(), name),
                }
            }
            Some(TokenKind::Dot) => patched.as_ref().map_or(Vec::new(), Document::members),
            _ => {
                let mut found = document.in_scope(start);
                if is_last {
                    // Nothing follows on the line: a keyword may bring its
                    // construct.
                    for c in &mut found {
                        if c.kind == CompletionKind::Keyword {
                            c.snippet = descriptions::of(descriptions::SNIPPETS, &c.label);
                        }
                    }
                }
                found
            }
        };
        for c in &mut found {
            c.label = document.shortened(&c.label);
            c.detail = document.shortened(&c.detail);
        }
        found
    }

    /// The document with the word at `start` replaced by a placeholder and as
    /// much added as makes it parse. What else is wrong is taken out (L11), or
    /// what follows is dropped if need be.
    pub(crate) fn patched(&self, start: usize) -> Option<Document> {
        let chars = self.lines.chars();
        let word = chars[start..].iter().take_while(|&&c| is_word(c)).count();
        let head = self.text(0, start) + PLACEHOLDER;
        let rest = self.text(start + word, chars.len());
        let closers = closers(&head);
        let inner = closers.find('}').unwrap_or(closers.len());
        let mut whole = vec![format!("{head}{rest}"), format!("{head};{rest}")];
        if inner > 0 {
            // The brackets of an unfinished call.
            whole.push(format!("{head}{};{rest}", &closers[..inner]));
        }
        let suffixes = ["", ";", " {}"];
        let cut: Vec<String> = (suffixes.iter())
            .map(|s| format!("{head}{s}{closers}"))
            // Past the innermost open bracket, a statement may need its `;`.
            .chain(
                (1..=closers.len()).map(|i| format!("{head}{};{}", &closers[..i], &closers[i..])),
            )
            .collect();
        let parsed = |texts: &[String]| {
            let mut documents = texts.iter().map(|text| self.again(text));
            documents.find(|document| document.checked.is_some())
        };
        // Without what is wrong elsewhere, if the word is still there.
        let mended = |texts: &[String]| {
            let mut left = texts.iter().filter_map(|text| recovered(text));
            let text = left.find(|text| text.contains(PLACEHOLDER))?;
            Some(self.again(&text))
        };
        (parsed(&whole).or_else(|| mended(&whole)))
            .or_else(|| parsed(&cut))
            .or_else(|| mended(&cut))
    }

    /// What the placeholder is a member of, in a patched document.
    pub(crate) fn receiver(&self) -> Option<Receiver<'_>> {
        let Checked { program, analysis } = self.checked.as_ref()?;
        let target: &Expr = walk(Node::Program(program)).find_map(|node| match node {
            Node::Expr(e) => match &e.kind {
                ExprKind::Field { target, name } if &**name == PLACEHOLDER => Some(&**target),
                _ => None,
            },
            _ => None,
        })?;
        let t = analysis.types.get(&target.id)?.referent();
        if let Type::Struct(name) = t {
            return Some(Receiver::Struct(name));
        }
        if let ExprKind::Name(name) = &target.kind
            && analysis.remotes.contains_key(name)
        {
            return Some(Receiver::Remote(name));
        }
        Some(Receiver::Value(t))
    }

    fn members(&self) -> Vec<Completion> {
        let (Some(Checked { program, analysis }), Some(receiver)) =
            (&self.checked, self.receiver())
        else {
            return Vec::new();
        };
        let mut own = Vec::new();
        let (fields, docs) = match receiver {
            Receiver::Value(t) if t.array_len().is_some() => {
                let doc = descriptions::of(descriptions::MEMBERS, "Array.len");
                let field = CompletionKind::Field;
                let mut found = vec![Completion::new("len", field, "number", doc)];
                found.extend(self.own_functions("Array", true));
                return found;
            }
            Receiver::Value(t) => {
                if let Type::Enum(owner) = t {
                    return self.own_functions(owner, true);
                }
                let given = self.own_functions(&t.to_string(), true);
                let all = methods(t)
                    .map(|op| {
                        Completion::new(
                            op.method(),
                            CompletionKind::Method,
                            names::operation(op).label,
                            names::operation_doc(op),
                        )
                    })
                    .chain(given);
                return merged(all);
            }
            Receiver::Struct(name) => {
                let Some(info) = analysis.structs.get(name) else {
                    return Vec::new();
                };
                let docs: FxHashMap<&str, String> = if is_builtin_struct(name) {
                    let member =
                        |n| descriptions::of(descriptions::MEMBERS, &format!("{name}.{n}"));
                    let names = info.fields.keys();
                    names.map(|n| (&**n, member(n).to_owned())).collect()
                } else {
                    match names::item(program, info.node).map(|item| &item.kind) {
                        Some(ItemKind::Struct(s)) => self.field_docs(&s.fields),
                        _ => FxHashMap::default(),
                    }
                };
                own = self.own_functions(name, true);
                if info.variants.is_some() {
                    return own; // a `match` gives its values
                }
                let is_collection = info.origin.as_ref().is_some_and(|o| {
                    &*o.name == VEC || &*o.name == MAP && program.is_library_type(MAP)
                });
                if is_collection {
                    // Its elements aren't reached as a field (SEMANTICS.md S31, S50).
                    let len = Completion::new("len", CompletionKind::Field, "number", "");
                    own.insert(0, len);
                    return own;
                }
                (&info.fields, docs)
            }
            Receiver::Remote(name) => {
                let docs = program.items().find_map(|item| match &item.kind {
                    ItemKind::Remote(r) if &*r.name == name => Some(self.field_docs(&r.fields)),
                    _ => None,
                });
                (&analysis.remotes[name], docs.unwrap_or_default())
            }
        };
        fields
            .iter()
            .map(|(n, t)| {
                let doc = docs.get(&**n).cloned().unwrap_or_default();
                Completion::new(&**n, CompletionKind::Field, t.to_string(), doc)
            })
            .chain(own)
            .collect()
    }

    /// The functions of the `impl` blocks of a type: its methods, or those
    /// called with its name.
    fn own_functions(&self, owner: &str, methods: bool) -> Vec<Completion> {
        let Some(Checked { program, analysis }) = &self.checked else {
            return Vec::new();
        };
        let kind = if methods {
            CompletionKind::Method
        } else {
            CompletionKind::Function
        };
        let owner = &owner.into();
        let owner = analysis.declared_struct(owner);
        // The traits that it has, and the functions that these ask for or write out.
        let traits: Vec<&Str> = (program.items())
            .filter_map(|item| match &item.kind {
                ItemKind::Impl(block) if block.name == *owner => Some(&block.of.as_ref()?.0),
                _ => None,
            })
            .collect();
        let is_own = |f: &Function| f.owner.as_ref() == Some(owner);
        let has_own = |name: &str| {
            names::functions(program, analysis).any(|(_, f)| is_own(f) && f.own_name() == name)
        };
        let is_from_trait = |f: &Function| {
            let is_theirs = f.owner.as_ref().is_some_and(|of| traits.contains(&of));
            is_theirs && f.is_of_trait() && !has_own(f.own_name())
        };
        // One that a module adds needs its import (SEMANTICS.md S52).
        let layers = Layers::of(program);
        let is_seen = |f: &Function| {
            let viewer = Viewer {
                file: 0,
                function: "",
            };
            let seen = layers.seen(owner, f.own_name(), viewer);
            is_from_trait(f) || seen.iter().any(|v| std::ptr::eq(v.function, f))
        };
        let all = names::functions(program, analysis)
            .filter(|(_, f)| (is_own(f) || is_from_trait(f)) && names::is_method(f) == methods)
            .filter(|(_, f)| !f.is_operator && is_seen(f))
            .filter_map(|(item, f)| {
                let label = names::declaration(self, analysis, f)?.label;
                let doc = self.comment(item.span);
                Some(Completion::new(f.own_name(), kind, label, doc))
            });
        merged(all)
    }

    /// The constants of the `impl` blocks of a type (GRAMMAR.md D36).
    fn own_constants(&self, owner: &str) -> Vec<Completion> {
        let Some(Checked { program, analysis }) = &self.checked else {
            return Vec::new();
        };
        let found = program.items().filter_map(|item| {
            let ItemKind::Const(c) = &item.kind else {
                return None;
            };
            let is_own = c.owner.as_deref() == Some(owner);
            let binding = (analysis.bindings.iter()).find(|b| is_own && b.node == item.id)?;
            let doc = self.comment(item.span);
            let detail = binding.ty.to_string();
            let kind = CompletionKind::Variable;
            Some(Completion::new(c.own_name(), kind, detail, doc))
        });
        found.collect()
    }

    /// What the module `name` exports (GRAMMAR.md D28).
    fn exported(&self, name: &str) -> Vec<Completion> {
        let Some(Checked { program, analysis }) = &self.checked else {
            return Vec::new();
        };
        let items = program.items().filter(|item| {
            item.exported && *program.files[item.span.file as usize].module == *name
        });
        let found = items.filter_map(|item| {
            let (path, kind, detail) = match &item.kind {
                ItemKind::Function(f) => {
                    let label = names::declaration(self, analysis, f)?.label;
                    (&f.name, CompletionKind::Function, label)
                }
                ItemKind::Struct(s) => (&s.name, CompletionKind::Struct, String::new()),
                ItemKind::Alias(a) => (&a.name, CompletionKind::Type, String::new()),
                ItemKind::Trait(t) => (&t.name, CompletionKind::Type, String::new()),
                ItemKind::Enum(e) => (&e.name, CompletionKind::Enum, String::new()),
                ItemKind::Const(c) if c.owner.is_none() => {
                    (&c.name, CompletionKind::Variable, String::new())
                }
                _ => return None,
            };
            let doc = self.comment(item.span);
            Some(Completion::new(own(path), kind, detail, doc))
        });
        found.collect()
    }

    fn field_docs<'a>(&self, fields: &'a [StructField]) -> FxHashMap<&'a str, String> {
        fields
            .iter()
            .map(|f| (&*f.name, self.comment(f.span)))
            .collect()
    }

    /// Every name that can be written at `offset`, the likeliest kinds first
    /// and the keywords last.
    fn in_scope(&self, offset: usize) -> Vec<Completion> {
        let mut found = Found::default();
        found.builtins(self.checked.as_ref().is_some_and(|c| c.analysis.world));
        if let Some(checked) = &self.checked {
            self.declared_names(checked, &mut found);
            self.visible_variables(checked, offset, &mut found);
        }
        let mut found: Vec<Completion> = found.0.into_values().collect();
        found.sort_by_key(|c| match c.kind {
            CompletionKind::Variable => 0,
            CompletionKind::Function => 1,
            CompletionKind::Struct | CompletionKind::Enum => 2,
            CompletionKind::Type => 3,
            _ => 4,
        });
        found
    }

    fn declared_names(&self, Checked { program, analysis }: &Checked, found: &mut Found) {
        let doc = |node| names::item(program, node).map(|item| self.comment(item.span));
        for (name, module) in &program.files[0].imports {
            let is_library = module.starts_with(MODULES_FOLDER);
            let library = (module.strip_prefix(LIBRARY_FOLDER)).or(is_library.then_some(module));
            let doc = library.map(|own| descriptions::of(descriptions::MODULES, own));
            found.add(name, CompletionKind::Module, "", doc);
        }
        // Those of modules come after the module's name.
        let is_own = |name: &str| !self.shortened(name).contains("::");
        let is_declared = |name: &str, s: &StructInfo| {
            is_own(name) && s.node.is_some() && s.origin.is_none() && s.variants.is_none()
        };
        for (name, info) in analysis.structs.iter().filter(|(n, s)| is_declared(n, s)) {
            found.add(name, CompletionKind::Struct, "", doc(info.node));
        }
        for (name, info) in
            (analysis.enums.iter()).filter(|(name, i)| is_own(name) && i.node.is_some())
        {
            found.add(name, CompletionKind::Enum, "", doc(info.node));
        }
        for (item, f) in names::functions(program, analysis) {
            // One of a type is called on it.
            if f.owner.is_none()
                && is_own(&f.name)
                && let Some(declaration) = names::declaration(self, analysis, f)
            {
                let doc = Some(self.comment(item.span));
                found.add(&f.name, CompletionKind::Function, declaration.label, doc);
            }
        }
        for item in program.own_items() {
            let name = match &item.kind {
                ItemKind::Struct(s) if !s.generics.is_empty() => {
                    let doc = Some(self.comment(item.span));
                    found.add(&s.name, CompletionKind::Struct, "", doc);
                    continue;
                }
                ItemKind::Alias(Alias { name, .. }) | ItemKind::Trait(Trait { name, .. }) => {
                    let doc = Some(self.comment(item.span));
                    found.add(name, CompletionKind::Type, "", doc);
                    continue;
                }
                ItemKind::Const(c) if c.owner.is_none() => &c.name,
                ItemKind::Link(l) => &l.name,
                ItemKind::Expose(e) => &e.name,
                ItemKind::Remote(r) => &r.name,
                _ => continue,
            };
            let doc = Some(self.comment(item.span));
            found.add(name, CompletionKind::Variable, "", doc);
        }
    }

    fn visible_variables(
        &self,
        Checked { program, analysis }: &Checked,
        offset: usize,
        found: &mut Found,
    ) {
        for n in &program.files[0].nested {
            if n.block.contains(&offset)
                && let Some((item, f)) = names::find(program, analysis, &n.full)
                && let Some(declaration) = names::declaration(self, analysis, f)
            {
                let doc = Some(self.comment(item.span));
                found.add(&n.name, CompletionKind::Function, declaration.label, doc);
            }
        }
        // The type of a parameter that is a function is what is written.
        let written = |p: &Param| {
            let is_function = matches!(p.ty.kind, TypeKind::Function { .. });
            is_function.then(|| printer::type_text(&p.ty))
        };
        let mut bind = |node: NodeId, ty: Option<String>| {
            if let Some(&id) = analysis.declared.get(&node) {
                let b = analysis.binding(id);
                // Above a loop, a `ubind` or a `draw`, a comment is about the block.
                let block = matches!(b.kind, BindingKind::For | BindingKind::Bound);
                let doc = (!block).then(|| self.comment(b.span));
                let ty = ty.unwrap_or_else(|| b.ty.to_string());
                found.add(&b.name, CompletionKind::Variable, ty, doc);
            }
        };
        let covers = |node: Node<'_>| {
            let span = node.span();
            span.start <= offset && offset < span.end
        };
        // Down the nodes around the cursor, outermost first, so that the
        // nearest of two bindings of a name is kept.
        let mut in_function = false;
        let mut next = Some(Node::Program(program));
        while let Some(node) = next {
            match node {
                Node::Item(item) => {
                    if let ItemKind::Function(f) = &item.kind {
                        in_function = true;
                        f.params.iter().for_each(|p| bind(p.id, written(p)));
                    }
                }
                Node::Expr(e) => match &e.kind {
                    ExprKind::For(node) if covers(Node::Block(&node.body)) => {
                        bind(e.id, None);
                        node.index.iter().for_each(|i| bind(i.id, None));
                    }
                    ExprKind::Bind(b) if covers(Node::Block(&b.body)) => bind(e.id, None),
                    ExprKind::Draw(d) if covers(Node::Block(&d.body)) => bind(e.id, None),
                    ExprKind::Closure(c) if covers(Node::Expr(&c.body)) => {
                        c.params.iter().for_each(|p| bind(p.id, written(p)));
                    }
                    _ => {}
                },
                Node::Arm(arm) => {
                    let patterns = arm.patterns.iter().filter(|p| p.span.end <= offset);
                    patterns.flat_map(named).for_each(|n| bind(n, None));
                }
                Node::Block(b) => {
                    let before = b.statements.iter().filter(|s| s.span.end <= offset);
                    before.flat_map(declares).for_each(|n| bind(n, None));
                }
                _ => {}
            }
            let mut inside = Vec::new();
            node.children(&mut inside);
            // A function in another comes after it, and is not a part of it (D41).
            next = inside.into_iter().rfind(|&n| covers(n));
        }
        // Top-level bindings aren't visible in functions (SEMANTICS.md S2).
        if !in_function {
            let before = program.statements().filter(|s| s.span.end <= offset);
            before.flat_map(declares).for_each(|n| bind(n, None));
        }
    }

    /// Whether `offset` is in a `//` comment.
    fn in_line_comment(&self, offset: usize) -> bool {
        let before = &self.lines.chars()[..offset];
        let start = before.iter().rposition(|&c| c == '\n').map_or(0, |n| n + 1);
        let line = &before[start..];
        tokenize(&line.iter().collect::<String>()).is_ok_and(|tokens| {
            let end = tokens.iter().rev().nth(1).map_or(0, |t| t.span.end);
            line[end..].windows(2).any(|pair| pair == ['/', '/'])
        })
    }
}

/// The versions of a function as one completion, which says how many there are.
fn merged(all: impl Iterator<Item = Completion>) -> Vec<Completion> {
    let mut found: IndexMap<String, (Completion, usize)> = IndexMap::new();
    for one in all {
        let entry = found.entry(one.label.clone());
        entry.and_modify(|(_, more)| *more += 1).or_insert((one, 0));
    }
    let shown = found.into_values().map(|(mut one, more)| {
        if more > 0 {
            let plural = if more == 1 { "" } else { "s" };
            one.detail += &format!(" (+{more} overload{plural})");
        }
        one
    });
    shown.collect()
}

/// The word that means something only after these tokens, and is a name anywhere else
/// (GRAMMAR.md D46): the `release` of `ubind u as v` and the `step` of `for i in 0..10`.
fn word_of_place(tokens: &[Token]) -> Option<&'static str> {
    // What the statement has outside of brackets, from its end.
    let mut depth = 0;
    let mut outside = Vec::new();
    for token in tokens.iter().rev() {
        let is_block = matches!(token.kind, TokenKind::LBrace | TokenKind::RBrace);
        match token.kind {
            TokenKind::Semicolon if depth == 0 => break,
            _ if is_block && depth == 0 => break,
            TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => depth += 1,
            TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            }
            _ => {}
        }
        // A pair of brackets counts as its first one.
        if depth == 0 {
            outside.push(token);
        }
    }
    let has = |kind| outside.iter().any(|t| t.kind == kind);
    if let [name, by, ..] = outside[..]
        && name.kind == TokenKind::Ident
        && by.kind == TokenKind::As
        && has(TokenKind::Ubind)
    {
        return Some("release");
    }
    let start = outside.iter().position(|t| t.kind == TokenKind::In)?;
    let is_range = |t: &&Token| matches!(t.kind, TokenKind::DotDot | TokenKind::DotDotEq);
    let dots = outside[..start].iter().position(is_range)?;
    let is_new = !outside[..dots].iter().any(|t| *t.text == *"step");
    // After an operator, the end of the range is still to come.
    let is_whole = matches!(
        outside[0].kind,
        TokenKind::Ident
            | TokenKind::Number
            | TokenKind::AtIdent
            | TokenKind::LParen
            | TokenKind::LBracket
    );
    (has(TokenKind::For) && is_whole && is_new).then_some("step")
}

/// The nodes of the names in a pattern. Those of constants declare nothing.
fn named(pattern: &Pattern) -> Vec<NodeId> {
    let names = walk(Node::Pattern(pattern)).filter_map(|node| match node {
        Node::Pattern(p) if matches!(p.kind, PatternKind::Name { .. }) => Some(p.id),
        _ => None,
    });
    names.collect()
}

/// The nodes of the variables that a statement declares.
fn declares(stmt: &Stmt) -> Vec<NodeId> {
    match &stmt.kind {
        StmtKind::Let(_) => vec![stmt.id],
        StmtKind::Destructure(d) => named(&d.pattern),
        _ => Vec::new(),
    }
}

/// Completions by name: the last one added for a name counts, at the place of
/// the first.
#[derive(Default)]
struct Found(IndexMap<String, Completion>);

impl Found {
    fn add(
        &mut self,
        name: &str,
        kind: CompletionKind,
        detail: impl Into<String>,
        doc: Option<impl Into<String>>,
    ) {
        if name != PLACEHOLDER {
            let doc = doc.map(Into::into).unwrap_or_default();
            let completion = Completion::new(name, kind, detail, doc);
            self.0.insert(name.to_owned(), completion);
        }
    }

    fn builtins(&mut self, is_world: bool) {
        // `public` is only there to be refused (SEMANTICS.md S16).
        let words = KEYWORDS.iter().filter(|k| **k != TokenKind::Public);
        // Some are names as well (GRAMMAR.md D39, D46 to D49).
        for word in words
            .map(|k| k.text())
            .chain(["loop", "draw", OVERLOAD, OPERATOR])
            .chain(DECLARING)
        {
            let doc = descriptions::keyword(word).map(|(_, text)| text);
            self.add(word, CompletionKind::Keyword, "", doc);
        }
        for t in &BUILTIN_TYPES {
            let name = t.to_string();
            let doc = descriptions::of(descriptions::TYPES, &name);
            self.add(&name, CompletionKind::Type, name.clone(), Some(doc));
        }
        // Only a world processor's file can use some (MINDUSTRY.md W10).
        let functions = BUILTIN_FUNCTIONS
            .keys()
            .copied()
            .chain(
                functions()
                    .filter(|op| op.owner().is_none() && (is_world || !op.world))
                    .map(|op| op.name),
            )
            // `number` is a type too, which is where it is written most.
            .filter(|n| Type::builtin(n).is_none())
            .map(|n| (n, CompletionKind::Function));
        let structs = BUILTIN_STRUCTS
            .iter()
            .map(|(n, _)| (*n, CompletionKind::Struct));
        let enums = BUILTIN_ENUMS
            .iter()
            .map(|(n, _)| (*n, CompletionKind::Enum));
        for (name, kind) in [
            ("Array", CompletionKind::Type),
            (VEC, CompletionKind::Struct),
            (MAP, CompletionKind::Struct),
            (OPTION, CompletionKind::Enum),
            (RESULT, CompletionKind::Enum),
            (RANGE, CompletionKind::Struct),
        ]
        .into_iter()
        .chain(functions)
        .chain(structs)
        .chain(enums)
        {
            if let Some((code, doc)) = names::builtin(name, true) {
                self.add(name, kind, code, Some(doc));
            }
        }
        // The short names of variants (GRAMMAR.md D51).
        for (variant, owner) in SHORT {
            let value = match variant {
                "None" => "",
                "Err" => "(E)",
                _ => "(T)",
            };
            let doc = names::builtin(owner, true).map(|(_, doc)| doc);
            let detail = format!("{owner}::{variant}{value}");
            self.add(variant, CompletionKind::Variant, detail, doc);
        }
    }
}

/// What stands behind `Name::`: the variants of an enum, and the constants and
/// functions of a type, given the patched document.
fn members_of(patched: Option<&Document>, name: &str) -> Vec<Completion> {
    let variant = |v: &str, doc: String| {
        Completion::new(v, CompletionKind::Variant, format!("{name}::{v}"), doc)
    };
    if is_builtin_enum(name) {
        let (_, variants) = BUILTIN_ENUMS
            .iter()
            .find(|(n, _)| *n == name)
            .expect("a built-in enum");
        let doc = |v| descriptions::of(descriptions::MEMBERS, &format!("{name}.{v}")).to_owned();
        return variants.iter().map(|v| variant(v, doc(v))).collect();
    }
    let Some((document, Checked { program, analysis })) =
        patched.and_then(|p| Some((p, p.checked.as_ref()?)))
    else {
        return Vec::new();
    };
    if let Some(module) = program.files[0].imports.get(name) {
        return document.exported(module);
    }
    let is_built_in = Type::builtin(name).is_some() || name == "Array";
    let full = document.full(name);
    let name = if is_built_in { name } else { &*full };
    let of_game = functions().filter(|op| op.owner() == Some(name));
    let mut own: Vec<Completion> = of_game
        .map(|op| {
            let label = names::operation(op).label;
            let doc = names::operation_doc(op);
            Completion::new(op.method(), CompletionKind::Function, label, doc)
        })
        .collect();
    own.extend(document.own_constants(name));
    own.extend(document.own_functions(name, false));
    let Some(info) = analysis.enums.get(name) else {
        return own;
    };
    let docs: FxHashMap<&str, String> = names::item(program, info.node)
        .map(|item| {
            let ItemKind::Enum(e) = &item.kind else {
                return FxHashMap::default();
            };
            let tokens = document.variants(e);
            tokens
                .map(|t| (&*t.text, document.comment(t.span)))
                .collect()
        })
        .unwrap_or_default();
    info.variants
        .keys()
        .map(|v| variant(v, docs.get(&**v).cloned().unwrap_or_default()))
        .chain(own)
        .collect()
}

/// Everything written with `@`: in `sensor(…)` the properties first,
/// elsewhere the built-in variables.
fn constants(sensed: bool) -> Vec<Completion> {
    let constant = |name: &str, detail: String, doc: &str| {
        Completion::new(format!("@{name}"), CompletionKind::Constant, detail, doc)
    };
    let is_variable = |name: &str| descriptions::VARIABLES.iter().any(|(n, _)| *n == name);
    let variables: Vec<Completion> = descriptions::VARIABLES
        .iter()
        .map(|(n, doc)| constant(n, CONSTANTS[n].to_string(), doc))
        .collect();
    let content: Vec<Completion> = CONSTANTS
        .iter()
        .filter(|(n, _)| !is_variable(n))
        .map(|(n, t)| constant(n, t.to_string(), ""))
        .collect();
    let properties: Vec<Completion> = PROPERTIES
        .iter()
        .map(|(n, t)| (*n, t.to_string()))
        .chain([("type", SENSED_TYPE.to_owned())])
        .filter(|(n, _)| !CONSTANTS.contains_key(n))
        .map(|(n, t)| {
            let doc = descriptions::of(descriptions::PROPERTIES, n);
            constant(n, format!("property: {t}"), doc)
        })
        .collect();
    if sensed {
        [properties, content, variables].concat()
    } else {
        [variables, content, properties].concat()
    }
}

fn is_word(c: char) -> bool {
    c == '_' || c.is_ascii_alphanumeric()
}

/// Where the word, or `@constant`, ending at `offset` begins.
pub fn word_start(chars: &[char], offset: usize) -> usize {
    let before = &chars[..offset];
    let start = before
        .iter()
        .rposition(|&c| !is_word(c) && c != '-')
        .map_or(0, |n| n + 1);
    if start > 0 && before[start - 1] == '@' {
        return start - 1;
    }
    // A `-` outside a constant is an operator.
    before[start..]
        .iter()
        .rposition(|&c| c == '-')
        .map_or(start, |n| start + n + 1)
}
