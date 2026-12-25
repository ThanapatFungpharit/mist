//! One version of a source, parsed and checked.

use mist::semantics::{Analysis, check};
use mist::source::{Diagnostic, Rule, Span};
use mist::syntax::ast::Program;
use mist::syntax::tokens::{Token, TokenKind};
use mist::syntax::{parse, tokenize};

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

pub struct Document {
    pub lines: Lines,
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
    pub fn new(source: &str) -> Document {
        let mut document = Document {
            lines: Lines::new(source),
            problems: Vec::new(),
            tokens: Vec::new(),
            checked: None,
            index: Index::default(),
        };
        let parsed = tokenize(source).and_then(|tokens| {
            document.tokens = tokens;
            parse(source)
        });
        match parsed {
            Err(e) => document.problems.push(e.into()),
            Ok(program) => {
                let mut analysis = check(&program);
                let errors = std::mem::take(&mut analysis.errors);
                document.problems = errors.into_iter().map(Problem::from).collect();
                document.index = Index::new(&document, &program, &analysis);
                document.checked = Some(Checked { program, analysis });
            }
        }
        document
    }

    /// A document that says only that the checker failed.
    pub(crate) fn failed(source: &str) -> Document {
        Document {
            lines: Lines::new(source),
            problems: vec![Problem {
                start: 0,
                end: 1,
                message: "internal error in the checker".to_owned(),
                rule: None,
            }],
            tokens: Vec::new(),
            checked: None,
            index: Index::default(),
        }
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
        let at = self.tokens.partition_point(|t| t.span.start < span.start);
        self.tokens[at..]
            .iter()
            .take_while(move |t| t.span.start < span.end)
            .filter(|t| t.kind == TokenKind::Ident)
    }

    /// Where `name` is first written in `span`.
    pub(crate) fn name(&self, span: Span, name: &str) -> Option<Span> {
        self.names(span).find(|t| &*t.text == name).map(|t| t.span)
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
