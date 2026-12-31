//! One version of a source, parsed and checked.

use std::path::Path;
use std::sync::Arc;

use mist::semantics::{Analysis, check};
use mist::source::{Diagnostic, File, Folder, Rule, Sources, Span};
use mist::syntax::ast::{Enum, ItemKind, Program, without_version};
use mist::syntax::lexer::tokenize_file;
use mist::syntax::parser::OPERATOR;
use mist::syntax::recovery::{recovered, syntax_errors};
use mist::syntax::tokens::{Str, Token, TokenKind};
use mist::syntax::{parse_files, tokenize};
use rustc_hash::FxHashSet;

use crate::index::Index;
use crate::positions::Lines;

/// An error or a warning, between two offsets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub start: usize,
    pub end: usize,
    pub message: String,
    /// Where the docs give the rule it is about, if it is about one.
    pub rule: Option<Rule>,
    pub is_warning: bool,
}

impl From<Diagnostic> for Problem {
    fn from(d: Diagnostic) -> Self {
        let Span { start, end, .. } = d.span;
        Problem {
            start,
            end: end.max(start + 1),
            message: d.message,
            rule: Some(d.rule),

            is_warning: false,
        }
    }
}

/// Gets the text of a module, or why there is none (GRAMMAR.md D28).
type Load = dyn Fn(&str) -> Result<File, String> + Send + Sync;

/// Where a document is, and the files that it can import.
#[derive(Clone)]
pub struct Files {
    /// Empty if it isn't on the disk.
    path: String,
    /// The folder of the program that it is of, which paths start from.
    pub(crate) folder: Folder,
    pub(crate) load: Arc<Load>,
}

impl Files {
    /// Those of the program at `path`. `load` is given a module's path from its folder.
    pub fn new(
        path: &str,
        load: impl Fn(&str) -> Result<File, String> + Send + Sync + 'static,
    ) -> Files {
        Files::within(Folder::around(Path::new(path)), path, load)
    }

    /// Those of the file at `path`, of a program in `folder`.
    pub(crate) fn within(
        folder: Folder,
        path: &str,
        load: impl Fn(&str) -> Result<File, String> + Send + Sync + 'static,
    ) -> Files {
        Files {
            path: path.to_owned(),
            folder,
            load: Arc::new(load),
        }
    }

    /// Where the document is, if it is on the disk.
    pub(crate) fn path(&self) -> Option<&str> {
        (!self.path.is_empty()).then_some(&*self.path)
    }

    /// The program with `text`, its line ends as they are, unlike in [`File::new`], so
    /// that offsets are those of the editor's text.
    pub(crate) fn sources(&self, text: &str) -> Sources {
        let main = File {
            path: self.path.clone(),
            text: text.to_owned(),
        };
        let load = self.load.clone();
        Sources::within(self.folder.clone(), main, move |module| load(module))
    }
}

/// A file that a document imports.
pub struct Module {
    pub path: String,
    /// Its text and tokens; what it means is up to the document.
    pub document: Document,
}

pub struct Document {
    pub lines: Lines,
    pub(crate) files: Files,
    /// The other files of the program, from the second on.
    pub modules: Vec<Module>,
    /// The names of those that couldn't be read, or don't parse.
    pub missing: Vec<Str>,
    /// The checker's errors, or the one syntax error (LSP.md L2).
    pub problems: Vec<Problem>,
    /// What is allowed, but hardly what was meant.
    pub warnings: Vec<Problem>,
    pub(crate) tokens: Vec<Token>,
    /// `None` when the text doesn't parse.
    pub(crate) checked: Option<Checked>,
    pub(crate) index: Index,
    /// When the text doesn't parse, what is left without what is wrong (LSP.md L11).
    recovered: Option<Box<Document>>,
    /// The first syntax error, until the others are looked for.
    unread: Option<Diagnostic>,
}

pub(crate) struct Checked {
    pub program: Program,
    pub analysis: Analysis,
}

impl Document {
    /// A document that can't import anything.
    pub fn new(source: &str) -> Document {
        let load = |module: &str| Err(format!("there is no module '{module}' to import here"));
        Document::open(source, Files::new("", load))
    }

    /// Another version of the document, for a feature to look at: it is only
    /// what it says, without what is left of it if it doesn't parse.
    pub(crate) fn again(&self, source: &str) -> Document {
        Document::read(source, &self.files)
    }

    /// The document that says what the names in the text are: this one, or what
    /// is left of it if it doesn't parse. Their offsets are the same, but for
    /// what is added at the end.
    pub(crate) fn legible(&self) -> &Document {
        self.recovered.as_deref().unwrap_or(self)
    }

    fn empty(source: &str, files: Files) -> Document {
        Document {
            lines: Lines::new(source),
            files,
            modules: Vec::new(),
            missing: Vec::new(),
            problems: Vec::new(),
            warnings: Vec::new(),
            tokens: Vec::new(),
            checked: None,
            index: Index::default(),
            recovered: None,
            unread: None,
        }
    }

    pub fn open(source: &str, files: Files) -> Document {
        let mut document = Document::read(source, &files);
        if let Some(first) = document.unread.take() {
            let errors = syntax_errors(source, first);
            document.problems = errors.into_iter().map(Into::into).collect();
        }
        if document.checked.is_none()
            && let Some(rest) = recovered(source)
        {
            document.recovered = Some(Box::new(document.again(&rest)));
        }
        document
    }

    fn read(source: &str, files: &Files) -> Document {
        let mut document = Document::empty(source, files.clone());
        let mut sources = files.sources(source);
        let parsed = tokenize(source).and_then(|tokens| {
            document.tokens = tokens;
            parse_files(&mut sources)
        });
        for (n, file) in (0..).zip(sources.files()).skip(1) {
            let mut module = Document::empty(&file.text, files.clone());
            module.tokens = tokenize_file(&file.text, n).unwrap_or_default();
            document.modules.push(Module {
                path: file.path.clone(),
                document: module,
            });
        }
        match parsed {
            Err(e) => {
                document.problems.push(e.clone().into());
                document.unread = Some(e);
            }
            Ok(program) => {
                let mut analysis = check(&program);
                let errors = std::mem::take(&mut analysis.errors);
                document.problems = document.placed(errors, &program);
                let warnings = program.warnings.iter().chain(&analysis.warnings);
                let own = warnings.filter(|w| w.span.file == 0);
                document.warnings = own
                    .cloned()
                    .map(|w| Problem {
                        is_warning: true,
                        ..w.into()
                    })
                    .collect();
                document.missing.clone_from(&program.missing);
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

            is_warning: false,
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
                let message = format!("in {name}.mist:{}: {}", e.span, e.message);
                let e = Diagnostic::new(e.rule, message, import.span);
                found.push(e.into());
            }
        }
        found
    }

    /// Whether there is a module `name` to import.
    pub(crate) fn can_import(&self, name: &str) -> bool {
        (self.files.load)(name).is_ok()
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

    /// `text` with the names of this file as they are written in it. The program has
    /// longer ones for them if a module imports the file (SEMANTICS.md S30).
    pub(crate) fn shortened(&self, text: &str) -> String {
        let program = self.program();
        program.map_or_else(|| text.to_owned(), |p| p.files[0].shortened(text))
    }

    /// The name in the whole program of what this file writes as `path`.
    pub(crate) fn full(&self, path: &str) -> Str {
        let program = self.program();
        program.map_or_else(|| path.into(), |p| p.files[0].resolved(path))
    }

    pub fn tokens(&self) -> &[Token] {
        &self.tokens
    }

    /// The text between two offsets.
    pub fn text(&self, start: usize, end: usize) -> String {
        self.lines.chars()[start..end].iter().collect()
    }

    /// What the program has at `span`, on one line and without its comments.
    pub(crate) fn code(&self, span: Span) -> String {
        let file = self.file(span);
        let at = file.tokens.partition_point(|t| t.span.start < span.start);
        let mut text = String::new();
        let mut end = span.start;
        for t in file.tokens[at..]
            .iter()
            .take_while(|t| t.span.end <= span.end)
        {
            if t.span.start > end {
                text.push(' ');
            }
            text += &file.text(t.span.start, t.span.end);
            end = t.span.end;
        }
        text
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
        let name = without_version(own(name));
        let found = self.names(span).find(|t| *t.text == *name);
        found.map(|t| t.span)
    }

    pub(crate) fn last_name(&self, span: Span, name: &str) -> Option<Span> {
        let name = without_version(name);
        self.names(span)
            .filter(|t| &*t.text == name)
            .last()
            .map(|t| t.span)
    }

    /// Where a function's name is, in its declaration: a symbol for an operator's.
    pub(crate) fn function_name(&self, span: Span) -> Option<Span> {
        let tokens = &self.file(span).tokens;
        let at = tokens.partition_point(|t| t.span.start < span.start);
        let mut rest = tokens[at..].iter();
        rest.find(|t| t.kind == TokenKind::Func || *t.text == *OPERATOR)?;
        rest.next().map(|t| t.span)
    }

    /// The names of an enum's variants.
    pub(crate) fn variants(&self, e: &Enum) -> impl Iterator<Item = &Token> {
        let spans = e.variants.iter().map(|v| v.span);
        spans.filter_map(|span| self.names(span).next())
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
