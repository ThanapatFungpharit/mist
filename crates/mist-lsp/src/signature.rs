//! Signature help (LSP.md L5).

use mist::semantics::analysis::{BUILTIN_FUNCTIONS, FunctionSig};
use mist::semantics::catalog;
use mist::syntax::tokenize;
use mist::syntax::tokens::{Token, TokenKind};

use crate::completion::Receiver;
use crate::descriptions;
use crate::document::Document;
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
}

impl Document {
    /// The function whose arguments `offset` is among.
    pub fn signature(&self, offset: usize) -> Option<Signature> {
        use TokenKind::*;
        let tokens = tokenize(&self.text(0, offset)).ok()?;
        let mut depth = 0;
        let mut commas = 0;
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
                        _ => self.function_signature(&tokens[i - 1], commas),
                    };
                }
                // The commas of an array literal, or parentheses around an
                // expression.
                LParen | LBracket | HashLBracket => commas = 0,
                Comma if depth == 0 => commas += 1,
                _ => {}
            }
        }
        None
    }

    fn method_signature(&self, name: &Token, active: usize) -> Option<Signature> {
        let patched = self.patched(name.span.start)?;
        let Receiver::Value(t) = patched.receiver()? else {
            return None;
        };
        let op = catalog::method(t, &name.text)?;
        let doc = names::operation_doc(op);
        Some(Signature::new(names::operation(op), active, doc))
    }

    fn function_signature(&self, name: &Token, active: usize) -> Option<Signature> {
        let patched = self.patched(name.span.start);
        // Cut at the call, the source may have lost the function.
        let declared = [patched.as_ref(), Some(self)]
            .into_iter()
            .flatten()
            .find_map(|document| Some((document, document.declared_function(&name.text)?)));
        let builtin = || {
            let doc = descriptions::of(descriptions::FUNCTIONS, &name.text);
            let declaration = match BUILTIN_FUNCTIONS.get(&*name.text) {
                Some(sig) => names::function(sig, None),
                None => names::operation(catalog::function(&name.text)?),
            };
            Some(Signature::new(declaration, active, doc))
        };
        let Some((document, sig)) = declared else {
            return builtin();
        };
        let (item, f) = names::function_of(document.program()?, sig)?;
        let doc = document.comment(item.span);
        Some(Signature::new(names::function(sig, Some(f)), active, doc))
    }

    fn declared_function(&self, name: &str) -> Option<&FunctionSig> {
        self.checked.as_ref()?.analysis.functions.get(name)
    }
}
