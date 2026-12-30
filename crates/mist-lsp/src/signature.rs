//! Signature help (LSP.md L5).

use mist::semantics::analysis::BUILTIN_FUNCTIONS;
use mist::semantics::{Type, catalog};
use mist::syntax::ast::{Function, Item, member_path};
use mist::syntax::tokenize;
use mist::syntax::tokens::{Token, TokenKind};

use crate::completion::Receiver;
use crate::descriptions;
use crate::document::{Checked, Document};
use crate::names::{self, Declaration};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    pub label: String,
    pub parameters: Vec<String>,
    /// The parameter being written.
    pub active: usize,
    pub doc: String,
}

impl Signature {
    fn new(declaration: Declaration, active: usize, doc: impl Into<String>) -> Signature {
        let last = declaration.parameters.len().saturating_sub(1);
        let is_open = (declaration.parameters.last()).is_some_and(|p| p == names::MORE);
        Signature {
            label: declaration.label,
            parameters: declaration.parameters,
            active: if is_open { active.min(last) } else { active },
            doc: doc.into(),
        }
    }

    /// With the names of `document`'s file as they are written there.
    fn shortened(self, document: &Document) -> Signature {
        let parameters = self.parameters.iter();
        Signature {
            label: document.shortened(&self.label),
            parameters: parameters.map(|p| document.shortened(p)).collect(),
            ..self
        }
    }
}

impl Document {
    /// The function whose arguments `offset` is among: the likeliest of its versions.
    pub fn signature(&self, offset: usize) -> Option<Signature> {
        self.signatures(offset).into_iter().next()
    }

    /// The versions of the function whose arguments `offset` is among (SEMANTICS.md S52):
    /// first those with a parameter for the argument there.
    pub fn signatures(&self, offset: usize) -> Vec<Signature> {
        let mut found = self.called_at(offset).unwrap_or_default();
        found.sort_by_key(|s| s.active >= s.parameters.len().max(1));
        found
    }

    fn called_at(&self, offset: usize) -> Option<Vec<Signature>> {
        use TokenKind::*;
        let tokens = tokenize(&self.text(0, offset)).ok()?;
        let mut depth = 0;
        let mut commas = 0;
        // The commas after the last `|`, as those of a closure's parameters don't count.
        let mut after = 0;
        for i in (0..tokens.len() - 1).rev() {
            match tokens[i].kind {
                RParen | RBracket | RBrace => depth += 1,
                LParen | LBracket | HashLBracket | LBrace if depth > 0 => depth -= 1,
                LBrace => return None,
                LParen if i > 0 && tokens[i - 1].kind == Ident => {
                    let before = i.checked_sub(2).map(|k| tokens[k].kind);
                    return match before {
                        Some(Func) => None,
                        Some(Dot) => self.method_signatures(&tokens[i - 1], commas),
                        Some(ColonColon) if i > 2 => {
                            let mut owner = tokens[i - 3].text.clone();
                            if i > 4 && tokens[i - 4].kind == ColonColon {
                                owner = member_path(&tokens[i - 5].text, &owner);
                            }
                            let path = member_path(&owner, &tokens[i - 1].text);
                            Some(self.function_signatures(&tokens[i - 1], &path, commas))
                        }
                        _ => {
                            let name = &tokens[i - 1];
                            Some(self.function_signatures(name, &name.text, commas))
                        }
                    };
                }
                // The commas of an array literal, or parentheses around an
                // expression.
                LParen | LBracket | HashLBracket => commas = 0,
                Comma if depth == 0 => commas += 1,
                Pipe if depth == 0 => {
                    let opens = i > 0 && matches!(tokens[i - 1].kind, LParen | Comma);
                    if opens {
                        commas = after;
                    }
                    after = commas;
                }
                _ => {}
            }
        }
        None
    }

    fn method_signatures(&self, name: &Token, active: usize) -> Option<Vec<Signature>> {
        let patched = self.patched(name.span.start)?;
        let t = match patched.receiver()? {
            Receiver::Value(t) => t,
            Receiver::Struct(owner) => {
                return Some(self.own_methods(&patched, owner, name, active));
            }
            Receiver::Remote(_) => return None,
        };
        if let Type::Enum(owner) = t {
            return Some(self.own_methods(&patched, owner, name, active));
        }
        let mut found = self.own_methods(&patched, &t.to_string(), name, active);
        found.extend(catalog::method(t, &name.text).map(|op| {
            let doc = descriptions::of(descriptions::FUNCTIONS, op.name);
            Signature::new(names::operation(op), active, doc)
        }));
        Some(found)
    }

    /// The methods that the program and its modules give a type.
    fn own_methods(
        &self,
        patched: &Document,
        owner: &str,
        name: &Token,
        active: usize,
    ) -> Vec<Signature> {
        let mut documents = [patched, self.legible()].into_iter();
        let found = documents.find_map(|document| {
            let owner = &owner.into();
            let owner = document.checked.as_ref()?.analysis.declared_struct(owner);
            let mut all = document.declared_functions(&member_path(owner, &name.text));
            all.retain(|(_, f)| names::is_method(f));
            (!all.is_empty()).then_some((document, all))
        });
        let Some((document, all)) = found else {
            return Vec::new();
        };
        let signature = |(item, f)| document.declared_signature(item, f, active, true);
        all.into_iter().filter_map(signature).collect()
    }

    /// The signature of a function that this document's program has.
    fn declared_signature(
        &self,
        item: &Item,
        f: &Function,
        active: usize,
        is_called_on_value: bool,
    ) -> Option<Signature> {
        let mut declaration = names::declaration(self, &self.checked.as_ref()?.analysis, f)?;
        if is_called_on_value {
            declaration = names::method(declaration);
        }
        let doc = self.comment(item.span);
        Some(Signature::new(declaration, active, doc).shortened(self))
    }

    /// The functions `path`, whose name is at `name`.
    fn function_signatures(&self, name: &Token, path: &str, active: usize) -> Vec<Signature> {
        let patched = self.patched(name.span.start);
        // Cut at the call, the source may have lost the function.
        let declared = [patched.as_ref(), Some(self.legible())]
            .into_iter()
            .flatten()
            .map(|document| (document, document.declared_functions(&document.full(path))))
            .find(|(_, all)| !all.is_empty());
        let builtin = || {
            let (declaration, name) = if let Some(sig) = BUILTIN_FUNCTIONS.get(path) {
                (names::function(sig, None), path)
            } else {
                let op = catalog::function(&self.legible().full(path))?;
                (names::operation(op), op.name)
            };
            let doc = descriptions::of(descriptions::FUNCTIONS, name);
            Some(Signature::new(declaration, active, doc))
        };
        let Some((document, all)) = declared else {
            return builtin().into_iter().collect();
        };
        let signature = |(item, f)| document.declared_signature(item, f, active, false);
        all.into_iter().filter_map(signature).collect()
    }

    fn declared_functions(&self, path: &str) -> Vec<(&Item, &Function)> {
        let Some(Checked { program, analysis }) = &self.checked else {
            return Vec::new();
        };
        names::seen(program, analysis, path)
    }
}
