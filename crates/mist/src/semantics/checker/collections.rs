//! The library's structs whose fields only the library reaches: `Vec` (SEMANTICS.md S31)
//! and `Map` (S50).

use super::Checker;
use crate::semantics::types::Type;
use crate::source::Rule;
use crate::syntax::parser::{MAP, OPTION};

/// A struct of the library that keeps its length and its elements in step.
#[derive(Clone, Copy)]
pub(super) enum Collection {
    Vec,
    Map,
}

impl Collection {
    pub fn rule(self) -> Rule {
        match self {
            Collection::Vec => "S31",
            Collection::Map => "S50",
        }
    }

    /// Whether a program can't name the field `name`.
    pub fn hides(self, name: &str) -> bool {
        match self {
            Collection::Vec => name == "items",
            Collection::Map => matches!(name, "keys" | "values"),
        }
    }

    /// How to get at what it holds, for one that reads its fields.
    pub fn reached(self) -> &'static str {
        match self {
            Collection::Vec => {
                "the elements of a Vec are reached with 'v[i]', 'for x in v' and its functions"
            }
            Collection::Map => {
                "the entries of a Map are reached with 'get', 'key_at' and its other functions"
            }
        }
    }

    /// How its length changes, for one that sets it.
    pub fn resized(self) -> &'static str {
        match self {
            Collection::Vec => {
                "the length of a Vec changes with 'push', 'pop' and its other functions"
            }
            Collection::Map => {
                "the length of a Map changes with 'set', 'remove' and its other functions"
            }
        }
    }

    /// How one is made, for a literal.
    pub fn made(self) -> &'static str {
        match self {
            Collection::Vec => "a Vec is made with 'Vec::new()' or 'Vec::from(&items)'",
            Collection::Map => "a Map is made with 'Map::new()'",
        }
    }
}

impl Checker<'_> {
    /// The collection that `t` is, if any.
    pub(super) fn collection(&self, t: &Type) -> Option<Collection> {
        if self.result.vec_parts(t).is_some() {
            return Some(Collection::Vec);
        }
        let Type::Struct(name) = t else {
            return None;
        };
        let origin = self.result.structs.get(name)?.origin.as_ref()?;
        let is_map = &*origin.name == MAP && self.program.is_library_type(MAP);
        is_map.then_some(Collection::Map)
    }

    /// The collection that `t` is, but in the library itself.
    pub(super) fn is_opaque(&self, t: &Type) -> Option<Collection> {
        let is_library = self.program.is_library(self.file as u32);
        self.collection(t).filter(|_| !is_library)
    }

    /// Why a program has no `Map`, for an error about an unknown type `name`.
    pub(super) fn why_no_map(&self, name: &str) -> &'static str {
        if name == MAP && self.program.files[0].types.contains(OPTION) {
            "; the library's 'Map' gives its 'Option', and this program has an 'Option' of its own"
        } else {
            ""
        }
    }
}
