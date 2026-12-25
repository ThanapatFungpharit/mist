//! Places in the source, and errors rendered the way rustc does
//! (SEMANTICS.md S15): a header, the file and position, then the source line
//! with the span underlined.
//!
//! ```text
//! error: unknown name 'z'
//!  --> main.mist:3:11
//!   |
//! 3 |   let y = z + 1;
//!   |           ^
//! ```

use std::fmt;

/// A region of source text: offsets in code points, plus the 1-based start
/// position.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub line: usize,
    pub column: usize,
}

impl Span {
    /// No place in the source.
    pub const NONE: Span = Span {
        start: 0,
        end: 0,
        line: 0,
        column: 0,
    };

    /// The span from the start of `self` to the end of `other`.
    pub fn to(self, other: Span) -> Span {
        Span {
            end: other.end,
            ..self
        }
    }
}

impl fmt::Display for Span {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.line, self.column)
    }
}

/// Where the docs give a rule: a decision, such as `S17`, or a section, such as
/// `SEMANTICS.md §3.5` ([`crate::docs`]).
pub type Rule = &'static str;

/// An error at a place in the source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub message: String,
    pub span: Span,
    /// The rule that the source breaks.
    pub rule: Rule,
}

impl Diagnostic {
    pub fn new(rule: Rule, message: impl Into<String>, span: Span) -> Self {
        Diagnostic {
            message: message.into(),
            span,
            rule,
        }
    }
}

impl Diagnostic {
    /// The same error, about `rule` unless it is about another already.
    pub fn within(self, rule: Rule) -> Self {
        if self.rule.is_empty() {
            self.about(rule)
        } else {
            self
        }
    }

    pub fn about(self, rule: Rule) -> Self {
        Diagnostic { rule, ..self }
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.span, self.message)
    }
}

impl std::error::Error for Diagnostic {}

const RESET: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";
const GUTTER: &str = "\x1b[1;34m";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
}

impl Level {
    fn text(self) -> &'static str {
        match self {
            Level::Error => "error",
            Level::Warning => "warning",
        }
    }

    fn style(self) -> &'static str {
        match self {
            Level::Error => "\x1b[1;31m",
            Level::Warning => "\x1b[1;33m",
        }
    }
}

/// Renders diagnostics about one source file.
#[derive(Clone, Copy, Debug)]
pub struct Renderer<'a> {
    pub source: &'a str,
    pub path: &'a str,
    pub color: bool,
}

impl Renderer<'_> {
    fn paint(&self, style: &str, text: &str) -> String {
        if self.color {
            format!("{style}{text}{RESET}")
        } else {
            text.to_owned()
        }
    }

    /// The header line alone, ending in a newline.
    pub fn header(&self, level: Level, message: &str) -> String {
        format!(
            "{}{}\n",
            self.paint(level.style(), level.text()),
            self.paint(BOLD, &format!(": {message}"))
        )
    }

    /// One diagnostic, ending in a newline. Without a place in the source
    /// (`Span::NONE`) only the header line is given.
    pub fn render(&self, level: Level, message: &str, span: Span) -> String {
        let header = self.header(level, message);
        if span.line == 0 {
            return header;
        }
        let chars: Vec<char> = self.source.chars().collect();
        let start = span.start.min(chars.len());
        let line_start = chars[..start]
            .iter()
            .rposition(|&c| c == '\n')
            .map_or(0, |n| n + 1);
        let line_end = chars[start..]
            .iter()
            .position(|&c| c == '\n')
            .map_or(chars.len(), |n| start + n);
        let mut text = &chars[line_start..line_end];
        while let [rest @ .., '\r'] = text {
            text = rest;
        }
        // Underline to the span's end, or to the end of its first line.
        let width = span
            .end
            .min(line_start + text.len())
            .saturating_sub(start)
            .max(1);
        // Keep tabs in the padding, so the carets line up under them.
        let pad: String = text[..(start - line_start).min(text.len())]
            .iter()
            .map(|&c| if c == '\t' { '\t' } else { ' ' })
            .collect();
        let number = span.line.to_string();
        let blank = " ".repeat(number.len());
        let bar = self.paint(GUTTER, "|");
        format!(
            "{header}{blank}{} {}:{}:{}\n{blank} {bar}\n{} {bar} {}\n{blank} {bar} {pad}{}\n",
            self.paint(GUTTER, "-->"),
            self.path,
            span.line,
            span.column,
            self.paint(GUTTER, &number),
            text.iter().collect::<String>(),
            self.paint(level.style(), &"^".repeat(width)),
        )
    }

    /// A line under a rendered diagnostic, for what `label` says.
    pub fn note(&self, span: Span, label: &str, text: &str) -> String {
        let blank = " ".repeat(span.line.to_string().len());
        format!(
            "{blank} {} {}: {text}\n",
            self.paint(GUTTER, "="),
            self.paint(BOLD, label)
        )
    }

    /// The closing line, as rustc gives it.
    pub fn summary(&self, count: usize) -> String {
        let errors = if count == 1 {
            "1 previous error".to_owned()
        } else {
            format!("{count} previous errors")
        };
        self.header(Level::Error, &format!("aborting due to {errors}"))
    }
}

/// `text` in quotes, with what can't be printed escaped: how messages quote
/// the source.
pub fn quoted(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::with_capacity(text.len() + 2);
    out.push(quote);
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            ' '..='~' => out.push(c),
            c if is_printable(c) => out.push(c),
            c => {
                let n = u32::from(c);
                out.push_str(&match n {
                    0..=0xff => format!("\\x{n:02x}"),
                    0x100..=0xffff => format!("\\u{n:04x}"),
                    _ => format!("\\U{n:08x}"),
                });
            }
        }
    }
    out.push(quote);
    out
}

fn is_printable(c: char) -> bool {
    // After another character, so that a combining mark counts as printable.
    let mut pair = String::from("a");
    pair.push(c);
    !c.is_whitespace() && pair.escape_debug().count() == 2
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(source: &str) -> Renderer<'_> {
        Renderer {
            source,
            path: "main.mist",
            color: false,
        }
    }

    #[test]
    fn the_span_is_underlined_as_rustc_does() {
        let source = "let a = 1;\nlet y = z + 1;\n";
        let span = Span {
            start: 19,
            end: 20,
            line: 2,
            column: 9,
        };
        assert_eq!(
            plain(source).render(Level::Error, "unknown name 'z'", span),
            "error: unknown name 'z'\n --> main.mist:2:9\n  |\n2 | let y = z + 1;\n  |         ^\n"
        );
    }

    #[test]
    fn no_span_gives_the_header_only() {
        assert_eq!(
            plain("x").render(Level::Warning, "careful", Span::NONE),
            "warning: careful\n"
        );
    }

    #[test]
    fn a_long_span_stops_at_its_first_line_and_tabs_stay() {
        let source = "\tif a {\n}\n";
        let span = Span {
            start: 1,
            end: 9,
            line: 1,
            column: 2,
        };
        let text = plain(source).render(Level::Error, "m", span);
        assert!(text.ends_with("  | \t^^^^^^\n"), "{text}");
    }

    #[test]
    fn the_summary_counts() {
        assert_eq!(
            plain("").summary(1),
            "error: aborting due to 1 previous error\n"
        );
        assert_eq!(
            plain("").summary(2),
            "error: aborting due to 2 previous errors\n"
        );
    }

    #[test]
    fn color_wraps_each_part() {
        let r = Renderer {
            color: true,
            ..plain("")
        };
        assert_eq!(
            r.header(Level::Error, "m"),
            "\x1b[1;31merror\x1b[0m\x1b[1m: m\x1b[0m\n"
        );
    }

    #[test]
    fn quoting() {
        assert_eq!(quoted("a"), "'a'");
        assert_eq!(quoted("'"), "\"'\"");
        assert_eq!(quoted("'\""), "'\\'\"'");
        assert_eq!(quoted("\u{7}\u{a0}é"), "'\\x07\\xa0é'");
    }
}
