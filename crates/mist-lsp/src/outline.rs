//! The outline of a source.

use mist::source::Span;
use mist::syntax::ast::{Item, ItemKind, StmtKind, StructField, TopLevel};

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
        (body.iter().filter_map(|n| document.outlined(n))).collect()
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
            ItemKind::Function(f) => (f.own_name(), OutlineKind::Function, Vec::new()),
            ItemKind::Impl(i) => {
                let functions = i.functions.iter().map(|f| self.outlined_item(f));
                (&*i.name, OutlineKind::Impl, functions.collect())
            }
            ItemKind::Struct(s) => (&*s.name, OutlineKind::Struct, members(&s.fields)),
            ItemKind::Remote(r) => (&*r.name, OutlineKind::Remote, members(&r.fields)),
            ItemKind::Link(l) => (&*l.name, OutlineKind::Link, Vec::new()),
            ItemKind::Import(i) => (&*i.module, OutlineKind::Link, Vec::new()),
            ItemKind::Processors(_) => ("processors", OutlineKind::Link, Vec::new()),
            ItemKind::Const(c) => (&*c.name, OutlineKind::Constant, Vec::new()),
            ItemKind::Expose(e) => (&*e.name, OutlineKind::Expose, Vec::new()),
            ItemKind::Enum(e) => {
                let variants = self.variants(item.span).map(|t| Outline {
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
