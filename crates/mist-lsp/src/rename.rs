//! Renaming (LSP.md L6).

use std::fmt;

use mist::syntax::ast::{ItemKind, Program, SELF, without_version};
use mist::syntax::tokenize;
use mist::syntax::tokens::TokenKind;
use rustc_hash::FxHashMap;

use crate::document::Document;
use crate::index::{Key, Occurrence};

/// The text to write between two offsets.
pub type Edit = (usize, usize, String);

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
        if self.checked.is_none() {
            // What a new name would mean can't be told.
            return Err(RenameError(
                "correct the syntax error first: until then a rename can't be checked".to_owned(),
            ));
        }
        let declared = |here: &&Occurrence| {
            let mut all = self.index.occurrences.iter();
            all.any(|o| o.declaration && o.key == here.key)
        };
        let here = self.index.at(offset).filter(declared).ok_or_else(|| {
            RenameError("only names declared in this file can be renamed".to_owned())
        })?;
        if &*self.text(here.start, here.end) == SELF {
            return Err(RenameError(
                "'self' is how a method names what it is called on (GRAMMAR.md D24)".to_owned(),
            ));
        }
        if self.index.detail(&here.key).starts_with("operator ") {
            return Err(RenameError(
                "an operator has no name to change (GRAMMAR.md D49)".to_owned(),
            ));
        }
        let shared = matches!(here.key, Key::Remote(..))
            || self.index.detail(&here.key).starts_with("expose ");
        if shared {
            return Err(RenameError(
                "another processor reads this variable by its name (MINDUSTRY.md W6)".to_owned(),
            ));
        }
        if self.is_exported(&here.key) {
            return Err(RenameError(
                "other files may use this name: it is exported (GRAMMAR.md D28)".to_owned(),
            ));
        }
        Ok(here)
    }

    fn is_exported(&self, key: &Key) -> bool {
        let (name, node) = match key {
            Key::Function(name)
            | Key::Struct(name)
            | Key::Enum(name)
            | Key::Alias(name)
            | Key::Trait(name)
            | Key::Field(name, _)
            | Key::Variant(name, _) => (&**name, None),
            Key::Value(node) => ("", Some(*node)),
            _ => return false,
        };
        let mut items = self.program().into_iter().flat_map(Program::own_items);
        items.any(|item| {
            // The functions of a type are exported with it.
            let is_it = match &item.kind {
                ItemKind::Function(f) => *f.name == *name && f.owner.is_none(),
                ItemKind::Alias(a) => *a.name == *name,
                ItemKind::Trait(t) => *t.name == *name,
                ItemKind::Struct(s) => *s.name == *name || is_of(name, &s.name),
                ItemKind::Enum(e) => *e.name == *name || is_of(name, &e.name),
                _ => node == Some(item.id),
            };
            is_it && item.exported
        })
    }

    /// What to write where, to call the name at `offset` `new`. Refused when the program would then
    /// mean something else.
    pub fn rename(&self, offset: usize, new: &str) -> Result<Vec<Edit>, RenameError> {
        let here = self.renameable(offset)?;
        let is_name = tokenize(new).is_ok_and(|tokens| {
            tokens.len() == 2 && tokens[0].kind == TokenKind::Ident && &*tokens[0].text == new
        });
        if !is_name {
            return Err(RenameError(format!("'{new}' isn't a name")));
        }
        let places = self.index.occurrences.iter();
        let edits: Vec<Edit> = places
            .filter(|o| is_one_name(&o.key, &here.key))
            .map(|o| (o.start, o.end, self.written(here, (o.start, o.end), new)))
            .collect();
        let mut renamed = String::new();
        let mut last = 0;
        for (start, end, text) in &edits {
            renamed += &self.text(last, *start);
            renamed += text;
            last = *end;
        }
        renamed += &self.text(last, self.lines.chars().len());
        let after = self.again(&renamed);
        if after.problems.len() != self.problems.len() || groups(&after) != groups(self) {
            return Err(RenameError(format!(
                "renaming '{}' to '{new}' would change what the program means, or clash with \
                 another name",
                self.text(here.start, here.end)
            )));
        }
        Ok(edits)
    }

    /// What stands for the name `here`, now called `new`, at one of its spans:
    /// `new` itself, but `x` in `P { x }` is a field and a variable, and only
    /// one of them changes (GRAMMAR.md D21).
    fn written(&self, here: &Occurrence, span: (usize, usize), new: &str) -> String {
        let mut others = self.index.occurrences.iter();
        if !others.any(|o| (o.start, o.end) == span && !is_one_name(&o.key, &here.key)) {
            return new.to_owned();
        }
        let old = self.text(span.0, span.1);
        if matches!(here.key, Key::Field(..)) {
            format!("{new}: {old}")
        } else {
            format!("{old}: {new}")
        }
    }
}

/// Whether `path` is that of a function of the type `owner`.
fn is_of(path: &str, owner: &str) -> bool {
    path.strip_prefix(owner)
        .is_some_and(|rest| rest.starts_with("::"))
}

/// Whether two keys are renamed together: those of the versions of a function, which have
/// one name (SEMANTICS.md S52).
fn is_one_name(a: &Key, b: &Key) -> bool {
    match (a, b) {
        (Key::Function(a), Key::Function(b)) => without_version(a) == without_version(b),
        (a, b) => a == b,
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
