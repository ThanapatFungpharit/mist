//! The outline of a source.

use mist::source::Span;
use mist::syntax::ast::{ItemKind, StmtKind, StructField, TopLevel};

use crate::document::Document;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutlineKind {
    Function,
    Struct,
    Enum,
    Field,
    Variant,
    Constant,
    Link,
    Export,
    Remote,
    Variable,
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
        let body = self.program().map_or(&[][..], |p| &p.body);
        body.iter().filter_map(|n| self.outlined(n)).collect()
    }

    fn outlined(&self, node: &TopLevel) -> Option<Outline> {
        let members = |fields: &[StructField]| {
            fields
                .iter()
                .map(|f| self.entry(&f.name, OutlineKind::Field, f.span))
                .collect()
        };
        let (name, kind, span, children) = match node {
            TopLevel::Item(item) => {
                let (name, kind, children) = match &item.kind {
                    ItemKind::Function(f) => (&f.name, OutlineKind::Function, Vec::new()),
                    ItemKind::Struct(s) => (&s.name, OutlineKind::Struct, members(&s.fields)),
                    ItemKind::Remote(r) => (&r.name, OutlineKind::Remote, members(&r.fields)),
                    ItemKind::Link(l) => (&l.name, OutlineKind::Link, Vec::new()),
                    ItemKind::Const(c) => (&c.name, OutlineKind::Constant, Vec::new()),
                    ItemKind::Export(e) => (&e.name, OutlineKind::Export, Vec::new()),
                    ItemKind::Enum(e) => {
                        let variants = self.variants(item.span).map(|t| Outline {
                            detail: e.name.to_string(),
                            ..self.entry(&t.text, OutlineKind::Variant, t.span)
                        });
                        (&e.name, OutlineKind::Enum, variants.collect())
                    }
                };
                (name, kind, item.span, children)
            }
            TopLevel::Stmt(stmt) => match &stmt.kind {
                StmtKind::Let(l) => (&l.name, OutlineKind::Variable, stmt.span, Vec::new()),
                _ => return None,
            },
        };
        let mut entry = self.entry(name, kind, span);
        if let Some(found) = self.index.at(entry.name_range.0) {
            entry.detail = self.index.detail(&found.key).to_owned();
        }
        entry.children = children;
        Some(entry)
    }

    fn entry(&self, name: &str, kind: OutlineKind, span: Span) -> Outline {
        let at = self.name(span, name).unwrap_or(span);
        Outline {
            name: name.to_owned(),
            kind,
            detail: String::new(),
            range: (span.start, span.end),
            name_range: (at.start, at.end),
            children: Vec::new(),
        }
    }
}
