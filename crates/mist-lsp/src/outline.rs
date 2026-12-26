//! The outline of a source.

use mist::source::Span;
use mist::syntax::ast::{Item, ItemKind, Program, StmtKind, StructField, TopLevel};

use crate::document::{Document, own};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutlineKind {
    Function,
    Struct,
    Enum,
    Field,
    Variant,
    Constant,
    Link,
    Expose,
    Remote,
    Variable,
    /// An `impl` block, with its functions.
    Impl,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outline {
    pub name: String,
    pub kind: OutlineKind,
    pub detail: String,
    /// The whole declaration.
    pub range: (usize, usize),
    /// Its name.
    pub name_range: (usize, usize),
    pub children: Vec<Outline>,
}

impl Document {
    pub fn outline(&self) -> Vec<Outline> {
        let document = self.legible();
        let body = document.program().map_or(&[][..], |p| &p.body);
        // One in a function is under that (GRAMMAR.md D41).
        let is_inner = |n: &&TopLevel| match n {
            TopLevel::Item(item) => document.around(item).is_some(),
            TopLevel::Stmt(_) => false,
        };
        let outer = body.iter().filter(|n| !is_inner(n));
        outer.filter_map(|n| document.outlined(n)).collect()
    }

    /// The full name of the function that `item` is declared in.
    fn around<'d>(&self, item: &'d Item) -> Option<&'d str> {
        let ItemKind::Function(f) = &item.kind else {
            return None;
        };
        let mut nested = self.program()?.files[0].nested.iter();
        nested.find(|n| n.full == f.name)?;
        f.name.rsplit_once("::").map(|(outer, _)| outer)
    }

    fn outlined(&self, node: &TopLevel) -> Option<Outline> {
        match node {
            TopLevel::Item(item)
                if matches!(item.kind, ItemKind::Import(_) | ItemKind::Processors(_)) =>
            {
                None
            }
            TopLevel::Item(item) => Some(self.outlined_item(item)),
            TopLevel::Stmt(stmt) => match &stmt.kind {
                StmtKind::Let(l) => {
                    Some(self.outlined_as(&l.name, OutlineKind::Variable, stmt.span, Vec::new()))
                }
                _ => None,
            },
        }
    }

    fn outlined_item(&self, item: &Item) -> Outline {
        let members = |fields: &[StructField]| {
            fields
                .iter()
                .map(|f| self.entry(&f.name, OutlineKind::Field, f.span))
                .collect()
        };
        let (name, kind, children) = match &item.kind {
            ItemKind::Function(f) => {
                let items = self.program().into_iter().flat_map(Program::own_items);
                let inner = items.filter(|item| self.around(item) == Some(&*f.name));
                let inner = inner.map(|item| self.outlined_item(item)).collect();
                (f.own_name(), OutlineKind::Function, inner)
            }
            ItemKind::Impl(i) => {
                let members = i.members.iter().map(|m| self.outlined_item(m));
                (&*i.name, OutlineKind::Impl, members.collect())
            }
            ItemKind::Trait(t) => {
                let members = t.members.iter().map(|m| self.outlined_item(m));
                (&*t.name, OutlineKind::Impl, members.collect())
            }
            ItemKind::Alias(a) => (&*a.name, OutlineKind::Struct, Vec::new()),
            ItemKind::Struct(s) => (&*s.name, OutlineKind::Struct, members(&s.fields)),
            ItemKind::Remote(r) => (&*r.name, OutlineKind::Remote, members(&r.fields)),
            ItemKind::Link(l) => (&*l.name, OutlineKind::Link, Vec::new()),
            ItemKind::Import(i) => (&*i.module, OutlineKind::Link, Vec::new()),
            ItemKind::Processors(_) => ("processors", OutlineKind::Link, Vec::new()),
            ItemKind::Const(c) => (c.own_name(), OutlineKind::Constant, Vec::new()),
            ItemKind::Expose(e) => (&*e.name, OutlineKind::Expose, Vec::new()),
            ItemKind::Enum(e) => {
                let variants = self.variants(e).map(|t| Outline {
                    detail: own(&e.name).to_owned(),
                    ..self.entry(&t.text, OutlineKind::Variant, t.span)
                });
                (&*e.name, OutlineKind::Enum, variants.collect())
            }
        };
        self.outlined_as(name, kind, item.span, children)
    }

    fn outlined_as(
        &self,
        name: &str,
        kind: OutlineKind,
        span: Span,
        children: Vec<Outline>,
    ) -> Outline {
        let mut entry = self.entry(name, kind, span);
        if kind != OutlineKind::Impl
            && let Some(found) = self.index.at(entry.name_range.0)
        {
            entry.detail = self.shortened(self.index.detail(&found.key));
        }
        entry.children = children;
        entry
    }

    fn entry(&self, name: &str, kind: OutlineKind, span: Span) -> Outline {
        let at = self.name(span, name).unwrap_or(span);
        Outline {
            name: own(name).to_owned(),
            kind,
            detail: String::new(),
            range: (span.start, span.end),
            name_range: (at.start, at.end),
            children: Vec::new(),
        }
    }
}
