//! Completion of the path of an `import` (LSP.md L5, GRAMMAR.md D28).

use std::fs;
use std::path::Path;

use mist::syntax::parser::{MODULES, MODULES_FOLDER};
use mist::syntax::tokenize;
use mist::syntax::tokens::{KEYWORDS, Token, TokenKind as K};

use crate::completion::{Completion, CompletionKind};
use crate::descriptions;
use crate::document::Document;

impl Document {
    /// Whether `offset` is in the path of an `import`.
    pub(crate) fn in_import(&self, offset: usize) -> bool {
        let tokens = tokenize(&self.text(0, offset));
        tokens.is_ok_and(|tokens| self.import_completions(&tokens, offset).is_some())
    }

    /// What can go on the `import` that the line at `start` is in, one part of its path
    /// at a time. `None` if it is in none. `tokens` are those before `start`.
    pub(crate) fn import_completions(
        &self,
        tokens: &[Token],
        start: usize,
    ) -> Option<Vec<Completion>> {
        let import = tokens.iter().rposition(|t| t.kind == K::Import)?;
        let line = &self.lines.chars()[tokens[import].span.end..start];
        let written: Vec<&Token> = (tokens[import + 1..].iter())
            .filter(|t| t.kind != K::Eof)
            .collect();
        let is_path_part = |t: &Token| matches!(t.kind, K::DotDot | K::Slash | K::Ident);
        // `.` is a `..` that is being written.
        let is_part = |t: &Token| is_path_part(t) || matches!(t.kind, K::Dot | K::As);
        // Without its `;`, it doesn't take the lines below.
        if line.contains(&'\n') || !written.iter().copied().all(is_part) {
            return None;
        }
        let is_path = written.iter().copied().all(is_path_part);
        Some(match written.last().map(|t| t.kind) {
            None | Some(K::Slash) if is_path => {
                let path: String = written.iter().map(|t| &*t.text).collect();
                self.modules_in(&path)
            }
            Some(K::Ident) if is_path => {
                vec![Completion::new("as", CompletionKind::Keyword, "", "")]
            }
            _ => Vec::new(),
        })
    }

    /// The modules and then the folders in `path`, which is empty or ends with a `/`.
    fn modules_in(&self, path: &str) -> Vec<Completion> {
        if path == MODULES_FOLDER {
            let doc = |name| {
                let module = format!("{MODULES_FOLDER}{name}");
                descriptions::of(descriptions::MODULES, &module)
            };
            let all = MODULES.iter();
            return all
                .map(|(name, ..)| Completion::new(*name, CompletionKind::Module, "", doc(name)))
                .collect();
        }
        let mut found = self.own_modules_in(path);
        if path.is_empty() {
            let name = MODULES_FOLDER.trim_end_matches('/');
            let doc = "The modules of the library.";
            found.push(Completion::new(
                name,
                CompletionKind::Folder,
                "library",
                doc,
            ));
        }
        found
    }

    /// Those of the folder that the file is in.
    fn own_modules_in(&self, path: &str) -> Vec<Completion> {
        let Some(own) = self.files.path() else {
            return Vec::new(); // it isn't in a folder yet
        };
        let inside = self.files.folder.file(&format!("{path}_"));
        let entries = inside.parent().and_then(|folder| fs::read_dir(folder).ok());
        let (mut modules, mut folders) = (Vec::new(), Vec::new());
        for entry in entries.into_iter().flatten().flatten() {
            let file = entry.path();
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if file.is_dir() {
                folders.extend(is_name(name).then(|| name.to_owned()));
            } else if let Some(name) = name.strip_suffix(".mist")
                && is_name(name)
                && file != Path::new(own)
            {
                modules.push(name.to_owned());
            }
        }
        // The disk gives them in any order.
        modules.sort();
        folders.sort();
        // `..` only goes at the start.
        if path.split('/').all(|part| matches!(part, "" | "..")) {
            folders.push("..".to_owned());
        }
        let module = |name| Completion::new(name, CompletionKind::Module, "", "");
        let folder = |name| Completion::new(name, CompletionKind::Folder, "folder", "");
        let modules = modules.into_iter().map(module);
        modules.chain(folders.into_iter().map(folder)).collect()
    }
}

/// Whether an import can write it: other files may have any name.
fn is_name(name: &str) -> bool {
    let is_word = |c: char| c == '_' || c.is_ascii_alphanumeric();
    !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(is_word)
        && !matches!(name, "" | "_")
        && KEYWORDS.iter().all(|k| k.text() != name)
}
