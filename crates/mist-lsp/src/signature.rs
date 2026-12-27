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
    /// The function whose arguments `offset` is among.
    pub fn signature(&self, offset: usize) -> Option<Signature> {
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
                        Some(Dot) => self.method_signature(&tokens[i - 1], commas),
                        Some(ColonColon) if i > 2 => {
                            let mut owner = tokens[i - 3].text.clone();
                            if i > 4 && tokens[i - 4].kind == ColonColon {
                                owner = member_path(&tokens[i - 5].text, &owner);
                            }
                            let path = member_path(&owner, &tokens[i - 1].text);
                            self.function_signature(&tokens[i - 1], &path, commas)
                        }
                        _ => self.function_signature(&tokens[i - 1], &tokens[i - 1].text, commas),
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

    fn method_signature(&self, name: &Token, active: usize) -> Option<Signature> {
        let patched = self.patched(name.span.start)?;
        let t = match patched.receiver()? {
            Receiver::Value(t) => t,
            Receiver::Struct(owner) => return self.own_method(&patched, owner, name, active),
            Receiver::Remote(_) => return None,
        };
        if let Type::Enum(owner) = t {
            return self.own_method(&patched, owner, name, active);
        }
        let op = catalog::method(t, &name.text)?;
        let doc = names::operation_doc(op);
        Some(Signature::new(names::operation(op), active, doc))
    }

    /// A method of a type that the program declares.
    fn own_method(
        &self,
        patched: &Document,
        owner: &str,
        name: &Token,
        active: usize,
    ) -> Option<Signature> {
        let documents = [patched, self.legible()].into_iter();
        let (document, item, f) = documents
            .filter_map(|document| {
                let owner = &owner.into();
                let owner = document.checked.as_ref()?.analysis.declared_struct(owner);
                document.declared_function(&member_path(owner, &name.text))
            })
            .find(|(.., f)| names::is_method(f))?;
        let declaration = names::declaration(document, &document.checked.as_ref()?.analysis, f)?;
        let doc = document.comment(item.span);
        let signature = Signature::new(names::method(declaration), active, doc);
        Some(signature.shortened(document))
    }

    /// The function `path`, whose name is at `name`.
    fn function_signature(&self, name: &Token, path: &str, active: usize) -> Option<Signature> {
        let patched = self.patched(name.span.start);
        // Cut at the call, the source may have lost the function.
        let declared = [patched.as_ref(), Some(self.legible())]
            .into_iter()
            .flatten()
            .find_map(|document| document.declared_function(&document.full(path)));
        let builtin = || {
            let doc = descriptions::of(descriptions::FUNCTIONS, path);
            let declaration = match BUILTIN_FUNCTIONS.get(path) {
                Some(sig) => names::function(sig, None),
                None => names::operation(catalog::function(path)?),
            };
            Some(Signature::new(declaration, active, doc))
        };
        let Some((document, item, f)) = declared else {
            return builtin();
        };
        let declaration = names::declaration(document, &document.checked.as_ref()?.analysis, f)?;
        let doc = document.comment(item.span);
        Some(Signature::new(declaration, active, doc).shortened(document))
    }

    fn declared_function(&self, path: &str) -> Option<(&Document, &Item, &Function)> {
        let Checked { program, analysis } = self.checked.as_ref()?;
        let (item, f) = names::find(program, analysis, path)?;
        Some((self, item, f))
    }
}
