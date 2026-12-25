//! One version of a source, parsed and checked.

use std::path::Path;
use std::sync::Arc;

use mist::semantics::{Analysis, check};
use mist::source::{Diagnostic, File, Rule, Sources, Span};
use mist::syntax::ast::{ItemKind, Program};
use mist::syntax::lexer::tokenize_file;
use mist::syntax::tokens::{Token, TokenKind};
use mist::syntax::{parse_files, tokenize};
use rustc_hash::FxHashSet;

use crate::index::Index;
use crate::positions::Lines;

/// An error, between two offsets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub start: usize,
    pub end: usize,
    pub message: String,
    /// Where the docs give the rule it is about, if it is about one.
    pub rule: Option<Rule>,
}

impl From<Diagnostic> for Problem {
    fn from(d: Diagnostic) -> Self {
        let Span { start, end, .. } = d.span;
        Problem {
            start,
            end: end.max(start + 1),
            message: d.message,
            rule: Some(d.rule),
        }
    }
}

/// Gets the text of a module, or why there is none (GRAMMAR.md D28).
pub type Loader = Arc<dyn Fn(&str) -> Result<File, String> + Send + Sync>;

/// A file that a document imports.
pub struct Module {
    pub path: String,
    /// Its text and tokens; what it means is up to the document.
    pub document: Document,
}

pub struct Document {
    pub lines: Lines,
    load: Loader,
    /// The other files of the program, from the second on.
    pub modules: Vec<Module>,
    /// The checker's errors, or the one syntax error (LSP.md L2).
    pub problems: Vec<Problem>,
    pub(crate) tokens: Vec<Token>,
    /// `None` when the text doesn't parse.
    pub(crate) checked: Option<Checked>,
    pub(crate) index: Index,
}

pub(crate) struct Checked {
    pub program: Program,
    pub analysis: Analysis,
}

impl Document {
    /// A document that can't import anything.
    pub fn new(source: &str) -> Document {
        let load = |module: &str| Err(format!("there is no module '{module}' to import here"));
        Document::open(source, Arc::new(load))
    }

    /// Another version of the document.
    pub(crate) fn again(&self, source: &str) -> Document {
        Document::open(source, self.load.clone())
    }

    fn empty(source: &str, load: Loader) -> Document {
        Document {
            lines: Lines::new(source),
            load,
            modules: Vec::new(),
            problems: Vec::new(),
            tokens: Vec::new(),
            checked: None,
            index: Index::default(),
        }
    }

    pub fn open(source: &str, load: Loader) -> Document {
        let mut document = Document::empty(source, load.clone());
        let main = File {
            path: String::new(),
            text: source.to_owned(),
        };
        let own = load.clone();
        let mut sources = Sources::with(main, move |module| own(module));
        let parsed = tokenize(source).and_then(|tokens| {
            document.tokens = tokens;
            parse_files(&mut sources)
        });
        for (n, file) in (0..).zip(sources.files()).skip(1) {
            let mut module = Document::empty(&file.text, load.clone());
            module.tokens = tokenize_file(&file.text, n).unwrap_or_default();
            document.modules.push(Module {
                path: file.path.clone(),
                document: module,
            });
        }
        match parsed {
            Err(e) => document.problems.push(e.into()),
            Ok(program) => {
                let mut analysis = check(&program);
                let errors = std::mem::take(&mut analysis.errors);
                document.problems = document.placed(errors, &program);
                document.index = Index::new(&document, &program, &analysis);
                document.checked = Some(Checked { program, analysis });
            }
        }
        document
    }

    /// A document that says only that the checker failed.
    pub(crate) fn failed(source: &str) -> Document {
        let mut document = Document::new("");
        document.lines = Lines::new(source);
        document.problems.push(Problem {
            start: 0,
            end: 1,
            message: "internal error in the checker".to_owned(),
            rule: None,
        });
        document
    }

    /// The errors, those of a module at the first import that leads to it.
    fn placed(&self, errors: Vec<Diagnostic>, program: &Program) -> Vec<Problem> {
        let mut found = Vec::new();
        let mut told = FxHashSet::default();
        let imports = || {
            program.own_items().filter_map(|item| match &item.kind {
                ItemKind::Import(i) => Some(i),
                _ => None,
            })
        };
        for e in errors {
            let file = e.span.file as usize;
            if file == 0 {
                found.push(e.into());
                continue;
            }
            let name = &program.files[file].module;
            let import = imports().find(|i| i.module == *name).or(imports().next());
            // The rest of them show in that file.
            if let Some(import) = import.filter(|_| told.insert(file)) {
                let path = Path::new(&self.modules[file - 1].path);
                let shown = path.file_name().unwrap_or(path.as_os_str());
                let message = format!("in {}:{}: {}", shown.display(), e.span, e.message);
                let e = Diagnostic::new(e.rule, message, import.span);
                found.push(e.into());
            }
        }
        found
    }

    /// The text and the tokens of the file that `span` is in.
    pub(crate) fn file(&self, span: Span) -> &Document {
        let module = (span.file as usize).checked_sub(1);
        // A module's own document is given its spans as they are.
        module.map_or(self, |n| self.modules.get(n).map_or(self, |m| &m.document))
    }

    pub fn program(&self) -> Option<&Program> {
        self.checked.as_ref().map(|c| &c.program)
    }

    pub fn tokens(&self) -> &[Token] {
        &self.tokens
    }

    /// The text between two offsets.
    pub fn text(&self, start: usize, end: usize) -> String {
        self.lines.chars()[start..end].iter().collect()
    }

    // Names in the source.

    /// The identifiers in a span.
    pub(crate) fn names(&self, span: Span) -> impl Iterator<Item = &Token> {
        let tokens = &self.file(span).tokens;
        let at = tokens.partition_point(|t| t.span.start < span.start);
        tokens[at..]
            .iter()
            .take_while(move |t| t.span.start < span.end)
            .filter(|t| t.kind == TokenKind::Ident)
    }

    /// Where `name` is first written in `span`.
    pub(crate) fn name(&self, span: Span, name: &str) -> Option<Span> {
        let found = self.names(span).find(|t| *t.text == *own(name));
        found.map(|t| t.span)
    }

    pub(crate) fn last_name(&self, span: Span, name: &str) -> Option<Span> {
        self.names(span)
            .filter(|t| &*t.text == name)
            .last()
            .map(|t| t.span)
    }

    /// The names of an enum's variants, given its declaration.
    pub(crate) fn variants(&self, declaration: Span) -> impl Iterator<Item = &Token> {
        self.names(declaration).skip(1) // the enum's own name
    }

    /// The `//` comment that describes the declaration at `span`: the lines
    /// right above it, or else the end of its line (L7).
    pub(crate) fn comment(&self, span: Span) -> String {
        if !self.modules.is_empty() && span.file > 0 {
            return self.file(span).comment(span);
        }
        let chars = self.lines.chars();
        let line_start = |at: usize| {
            let newline = chars[..at].iter().rposition(|&c| c == '\n');
            newline.map_or(0, |n| n + 1)
        };
        let mut line = line_start(span.start);
        if chars[line..span.start].iter().all(|c| c.is_whitespace()) {
            let mut above = Vec::new();
            while line > 0 {
                let previous = line_start(line - 1);
                let text = self.text(previous, line - 1);
                if !text.trim().starts_with("//") {
                    break;
                }
                above.push(text);
                line = previous;
            }
            if !above.is_empty() {
                above.reverse();
                return plain(&above);
            }
        }
        if chars[span.start..span.end].contains(&'\n') {
            return String::new();
        }
        let rest: String = chars[span.end..]
            .iter()
            .take_while(|&&c| c != '\n')
            .collect();
        let rest = rest.trim_start_matches([' ', '\t', ';', ',']);
        if rest.starts_with("//") {
            plain(&[rest.to_owned()])
        } else {
            String::new()
        }
    }
}

/// The last part of a path, `area` of `shapes::area`: what it is called where it is
/// declared.
pub(crate) fn own(path: &str) -> &str {
    path.rsplit("::").next().unwrap_or(path)
}

/// The text of `//` comments. A line of dashes, which Markdown would make a
/// heading of, ends a paragraph as an empty one does.
fn plain(lines: &[String]) -> String {
    let texts: Vec<&str> = lines
        .iter()
        .map(|line| line.trim().trim_start_matches('/').trim())
        .map(|text| {
            if text.contains(char::is_alphanumeric) {
                text
            } else {
                ""
            }
        })
        .collect();
    texts.join("\n").trim().to_owned()
}
