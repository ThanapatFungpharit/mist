//! Renaming (LSP.md L6).

use std::fmt;

use mist::syntax::tokenize;
use mist::syntax::tokens::TokenKind;
use rustc_hash::FxHashMap;

use crate::document::Document;
use crate::index::{Key, Occurrence};

/// Why a name can't be renamed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenameError(pub String);

impl fmt::Display for RenameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RenameError {}

impl Document {
    /// The name at `offset`, if it can be renamed.
    pub fn renameable(&self, offset: usize) -> Result<&Occurrence, RenameError> {
        let declared = |here: &&Occurrence| {
            let mut all = self.index.occurrences.iter();
            all.any(|o| o.declaration && o.key == here.key)
        };
        let here = self.index.at(offset).filter(declared).ok_or_else(|| {
            RenameError("only names declared in this file can be renamed".to_owned())
        })?;
        let shared = matches!(here.key, Key::Remote(..))
            || self.index.detail(&here.key).starts_with("expose ");
        if shared {
            return Err(RenameError(
                "another processor reads this variable by its name (MINDUSTRY.md W6)".to_owned(),
            ));
        }
        Ok(here)
    }

    /// The spans to replace with `new`. Refused when the program would then
    /// mean something else.
    pub fn rename(&self, offset: usize, new: &str) -> Result<Vec<(usize, usize)>, RenameError> {
        let here = self.renameable(offset)?;
        let is_name = tokenize(new).is_ok_and(|tokens| {
            tokens.len() == 2 && tokens[0].kind == TokenKind::Ident && &*tokens[0].text == new
        });
        if !is_name {
            return Err(RenameError(format!("'{new}' isn't a name")));
        }
        let spans = self.references(offset, true);
        let mut renamed = String::new();
        let mut last = 0;
        for &(start, end) in &spans {
            renamed += &self.text(last, start);
            renamed += new;
            last = end;
        }
        renamed += &self.text(last, self.lines.chars().len());
        let after = Document::new(&renamed);
        if after.problems.len() != self.problems.len() || groups(&after) != groups(self) {
            return Err(RenameError(format!(
                "renaming '{}' to '{new}' would change what the program means, or clash with \
                 another name",
                self.text(here.start, here.end)
            )));
        }
        Ok(spans)
    }
}

/// Which names stand for the same thing, however they are spelled.
fn groups(document: &Document) -> Vec<usize> {
    let mut seen: FxHashMap<&Key, usize> = FxHashMap::default();
    document
        .index
        .occurrences
        .iter()
        .map(|o| {
            let next = seen.len();
            *seen.entry(&o.key).or_insert(next)
        })
        .collect()
}
