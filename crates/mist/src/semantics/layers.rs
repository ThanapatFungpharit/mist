//! Which functions a type has where: those of the type itself, what the modules that a
//! file imports add to it, and what the file adds, one on top of the other (SEMANTICS.md
//! S52).

use rustc_hash::{FxHashMap, FxHashSet};

use crate::source::Span;
use crate::syntax::ast::{Function, Item, ItemKind, Program, member_path};
use crate::syntax::tokens::Str;

/// A function of a type, and where it is seen.
#[derive(Clone, Copy, Debug)]
pub struct Version<'a> {
    pub item: &'a Item,
    pub function: &'a Function,
    /// Whether it goes where the type does: one in the file that declares the type, or of
    /// a trait (S43). Others are seen in their own file and in those that import it.
    pub is_everywhere: bool,
    /// Whether it is in the `impl` block of a trait, which has no overloads.
    pub is_of_trait: bool,
}

/// Who asks for a function.
#[derive(Clone, Copy, Debug)]
pub struct Viewer<'n> {
    pub file: usize,
    /// The function that the call is in, as it is declared: an overload sees only what is
    /// below it under its own name.
    pub function: &'n str,
}

#[derive(Debug, Default)]
pub struct Layers<'a> {
    /// By their path, without what tells versions apart, as they are declared.
    versions: FxHashMap<Str, Vec<Version<'a>>>,
    /// The files that each file imports, in order.
    imports: Vec<Vec<usize>>,
    /// The operators that some type has on its right.
    rights: FxHashSet<Str>,
}

impl<'a> Layers<'a> {
    pub fn of(program: &'a Program) -> Layers<'a> {
        let mut homes: FxHashMap<&str, u32> = FxHashMap::default();
        for item in program.items() {
            let name = match &item.kind {
                ItemKind::Struct(s) => &s.name,
                ItemKind::Enum(e) => &e.name,
                _ => continue,
            };
            homes.entry(name).or_insert(item.span.file);
        }
        let mut versions: FxHashMap<Str, Vec<Version>> = FxHashMap::default();
        for block in program.items() {
            let ItemKind::Impl(own) = &block.kind else {
                continue;
            };
            // The library's file for a built-in type, such as `number`, is as its home.
            let mut library = program.library.iter();
            let is_home = homes.get(&*own.name) == Some(&block.span.file)
                || library.any(|(file, of)| *file == block.span.file && *of == own.name);
            for item in &own.members {
                let ItemKind::Function(function) = &item.kind else {
                    continue;
                };
                let path = member_path(&own.name, function.own_name());
                versions.entry(path).or_default().push(Version {
                    item,
                    function,
                    is_everywhere: is_home || own.of.is_some(),
                    is_of_trait: own.of.is_some(),
                });
            }
        }
        let file_of = |module: &Str| program.files.iter().position(|f| f.module == *module);
        let imports = (program.files.iter())
            .map(|f| f.imports.values().filter_map(file_of).collect())
            .collect();
        let functions = versions.values().flatten().map(|v| v.function);
        let rights = functions.filter(|f| f.is_on_right());
        let rights = rights.map(|f| f.own_name().into()).collect();
        Layers {
            versions,
            imports,
            rights,
        }
    }

    /// The functions `name` of the type `owner`, without its type arguments, that
    /// `viewer` sees: the topmost first.
    pub fn seen(&self, owner: &str, name: &str, viewer: Viewer) -> Vec<Version<'a>> {
        let Some(all) = self.versions.get(&member_path(owner, name)) else {
            return Vec::new();
        };
        let mut seen: Vec<(usize, Version)> = (all.iter())
            .filter_map(|v| Some((self.layer(v, viewer.file)?, *v)))
            .collect();
        seen.sort_by_key(|(layer, _)| *layer);
        // An overload adds to what is below it, and calls that by its own name.
        let own = seen
            .iter()
            .position(|(_, v)| v.function.overload && is_in(viewer.function, &v.function.name));
        seen.truncate(own.unwrap_or(seen.len()));
        seen.into_iter().rev().map(|(_, v)| v).collect()
    }

    /// The functions that are below `function`, one of the type `owner`, in its own file.
    pub fn below(&self, owner: &str, function: &Function, file: usize) -> Vec<Version<'a>> {
        let everyone = Viewer { file, function: "" };
        let mut all = self.seen(owner, function.own_name(), everyone).into_iter();
        all.by_ref().find(|v| std::ptr::eq(v.function, function));
        // Those of one name are an error of their own (S1).
        all.filter(|v| v.function.name != function.name).collect()
    }

    /// Whether `function`, one of the type `owner`, could be an overload: it isn't in the
    /// `impl` block of a trait.
    pub fn can_overload(&self, owner: &str, function: &Function) -> bool {
        let all = self.versions.get(&member_path(owner, function.own_name()));
        let mut all = all.into_iter().flatten();
        all.any(|v| std::ptr::eq(v.function, function) && !v.is_of_trait)
    }

    /// Where a function `name` of the type `owner` is in the `impl` block of a trait.
    pub fn of_trait(&self, owner: &str, name: &str) -> Option<Span> {
        let all = self.versions.get(&member_path(owner, name));
        let version = all.into_iter().flatten().find(|v| v.is_of_trait)?;
        Some(version.item.span)
    }

    /// Whether some type has the operator `name` with that type on its right (S45).
    pub fn has_right(&self, name: &str) -> bool {
        self.rights.contains(name)
    }

    /// Versions of a function that `viewer` doesn't see.
    pub fn unseen(&self, owner: &str, name: &str, file: usize) -> Vec<Version<'a>> {
        let all = self.versions.get(&member_path(owner, name));
        let all = all.into_iter().flatten();
        all.filter(|v| self.layer(v, file).is_none())
            .copied()
            .collect()
    }

    /// How far up a function is for a file, if it sees it.
    fn layer(&self, version: &Version, file: usize) -> Option<usize> {
        let own = version.item.span.file as usize;
        if version.is_everywhere {
            return Some(0);
        }
        if own == file {
            return Some(usize::MAX);
        }
        let place = self.imports[file].iter().position(|f| *f == own)?;
        Some(place + 1)
    }
}

/// Whether `function` is the one called `name`, or in its body (GRAMMAR.md D41).
pub fn is_in(function: &str, name: &str) -> bool {
    let rest = function.strip_prefix(name);
    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
}
