//! Semantic tokens: what each name is, as the checker resolved it (LSP.md
//! L9).

use std::collections::BTreeMap;

use mist::semantics::catalog::{is_builtin_enum, is_builtin_struct};
use mist::semantics::{Analysis, Type};
use mist::source::Span;
use mist::syntax::ast::{ExprKind, ItemKind, PatternKind, SELF_TYPE, TypeKind};
use mist::syntax::walk::{Node, walk};

use crate::document::{Checked, Document};
use crate::index::{Key, is_builtin_function};
use crate::names;

/// In the order of the legend the client is given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SemanticKind {
    Variable,
    Parameter,
    Property,
    Function,
    Method,
    Struct,
    Enum,
    EnumMember,
    Type,
    Module,
}

impl SemanticKind {
    pub const ALL: [SemanticKind; 10] = [
        SemanticKind::Variable,
        SemanticKind::Parameter,
        SemanticKind::Property,
        SemanticKind::Function,
        SemanticKind::Method,
        SemanticKind::Struct,
        SemanticKind::Enum,
        SemanticKind::EnumMember,
        SemanticKind::Type,
        SemanticKind::Module,
    ];

    /// The protocol's name for it.
    pub fn name(self) -> &'static str {
        match self {
            SemanticKind::Variable => "variable",
            SemanticKind::Parameter => "parameter",
            SemanticKind::Property => "property",
            SemanticKind::Function => "function",
            SemanticKind::Method => "method",
            SemanticKind::Struct => "struct",
            SemanticKind::Enum => "enum",
            SemanticKind::EnumMember => "enumMember",
            SemanticKind::Type => "type",
            SemanticKind::Module => "namespace",
        }
    }
}

/// Bits of [`SemanticToken::modifiers`], in the order of [`modifiers::ALL`].
pub mod modifiers {
    pub const DECLARATION: u32 = 1;
    pub const READONLY: u32 = 2;
    pub const DEFAULT_LIBRARY: u32 = 4;

    /// The protocol's names for them.
    pub const ALL: [&str; 3] = ["declaration", "readonly", "defaultLibrary"];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SemanticToken {
    pub start: usize,
    pub end: usize,
    pub kind: SemanticKind,
    pub modifiers: u32,
}

impl Document {
    /// What each name is, in the order of the source.
    pub fn semantic_tokens(&self) -> Vec<SemanticToken> {
        self.legible().told_apart()
    }

    fn told_apart(&self) -> Vec<SemanticToken> {
        let Some(Checked { program, analysis }) = &self.checked else {
            return Vec::new();
        };
        let mut found = BTreeMap::new();
        for o in &self.index.occurrences {
            // The protocol has no kind for labels.
            let Some((kind, mut modifiers)) = self.meaning(&o.key) else {
                continue;
            };
            if o.declaration {
                modifiers |= modifiers::DECLARATION;
            }
            let token = SemanticToken {
                start: o.start,
                end: o.end,
                kind,
                modifiers,
            };
            found.insert(o.start, token);
        }
        // The built-in names, which the index leaves out.
        for node in walk(Node::Program(program)) {
            for (span, kind, modifiers) in self.builtins(analysis, node) {
                found.entry(span.start).or_insert(SemanticToken {
                    start: span.start,
                    end: span.end,
                    kind,
                    modifiers: modifiers | modifiers::DEFAULT_LIBRARY,
                });
            }
        }
        // `Self` is the type of its block, unless the program has one of that name.
        for t in self.tokens().iter().filter(|t| *t.text == *SELF_TYPE) {
            found.entry(t.span.start).or_insert(SemanticToken {
                start: t.span.start,
                end: t.span.end,
                kind: SemanticKind::Type,
                modifiers: 0,
            });
        }
        found.into_values().collect()
    }

    fn meaning(&self, key: &Key) -> Option<(SemanticKind, u32)> {
        let library = |builtin: bool| {
            if builtin {
                modifiers::DEFAULT_LIBRARY
            } else {
                0
            }
        };
        Some(match key {
            Key::Label(_) => return None,
            Key::Module(_) => (SemanticKind::Module, 0),
            Key::Value(node) => {
                // An unfinished declaration may have none.
                let value = self.index.values.get(node)?;
                (
                    if value.parameter {
                        SemanticKind::Parameter
                    } else {
                        SemanticKind::Variable
                    },
                    if value.readonly {
                        modifiers::READONLY
                    } else {
                        0
                    },
                )
            }
            Key::Function(name) => {
                let checked = self.checked.as_ref();
                let found = checked.and_then(|c| names::find(&c.program, &c.analysis, name));
                let is_method = found.is_some_and(|(_, f)| names::is_method(f));
                let kind = if is_method {
                    SemanticKind::Method
                } else {
                    SemanticKind::Function
                };
                (kind, 0)
            }
            Key::Operation(_) => (SemanticKind::Function, library(true)),
            Key::Method(..) => (SemanticKind::Method, library(true)),
            Key::Struct(_) => (SemanticKind::Struct, 0),
            Key::Enum(_) => (SemanticKind::Enum, 0),
            Key::Alias(_) | Key::Trait(_) => (SemanticKind::Type, 0),
            Key::Remote(..) => (SemanticKind::Property, 0),
            Key::Field(s, _) => (SemanticKind::Property, library(is_builtin_struct(s))),
            Key::Variant(e, _) => (SemanticKind::EnumMember, library(is_builtin_enum(e))),
        })
    }

    /// The built-in names written right in a node.
    fn builtins(&self, analysis: &Analysis, node: Node<'_>) -> Vec<(Span, SemanticKind, u32)> {
        let name = |span: Span, name: &str, kind| {
            let found = self.name(span, name).map(|span| (span, kind, 0));
            found.into_iter().collect()
        };
        let named = |span: Span, n: &str| {
            if is_builtin_struct(n) {
                name(span, n, SemanticKind::Struct)
            } else if is_builtin_enum(n) {
                name(span, n, SemanticKind::Enum)
            } else if Type::builtin(n).is_some() || n == "Array" {
                name(span, n, SemanticKind::Type)
            } else {
                Vec::new()
            }
        };
        match node {
            Node::Type(t) => match &t.kind {
                TypeKind::Named { name: n, .. } => named(t.span, n),
                _ => Vec::new(),
            },
            Node::Item(item) => match &item.kind {
                ItemKind::Impl(block) => named(block.name_span, &block.name),
                _ => Vec::new(),
            },
            Node::Pattern(p) => match &p.kind {
                PatternKind::Variant { enumeration, .. } if is_builtin_enum(enumeration) => {
                    name(p.span, enumeration, SemanticKind::Enum)
                }
                _ => Vec::new(),
            },
            Node::Expr(e) => match &e.kind {
                ExprKind::Call { callee, .. } if matches!(callee.kind, ExprKind::Name(_)) => {
                    let builtin = analysis.operations.contains_key(&e.id)
                        || is_builtin_function(analysis, callee.id);
                    let found = builtin.then_some((callee.span, SemanticKind::Function, 0));
                    found.into_iter().collect()
                }
                ExprKind::Struct {
                    name: s, fields, ..
                } if is_builtin_struct(s) => {
                    let mut found = name(e.span, s, SemanticKind::Struct);
                    for f in fields {
                        found.extend(name(f.span, &f.name, SemanticKind::Property));
                    }
                    found
                }
                ExprKind::Variant { enumeration, .. } if is_builtin_enum(enumeration) => {
                    name(e.span, enumeration, SemanticKind::Enum)
                }
                ExprKind::Variant { enumeration, .. } if Type::builtin(enumeration).is_some() => {
                    name(e.span, enumeration, SemanticKind::Type)
                }
                ExprKind::Constant(_) => {
                    // In `sensor(@health)` it names a property, not a value.
                    let property = analysis.types.get(&e.id) == Some(&Type::Property);
                    let kind = if property {
                        SemanticKind::Property
                    } else {
                        SemanticKind::Variable
                    };
                    vec![(e.span, kind, modifiers::READONLY)]
                }
                _ => Vec::new(),
            },
            _ => Vec::new(),
        }
    }
}
