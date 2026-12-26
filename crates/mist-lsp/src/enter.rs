//! What Enter completes: the `;` of a statement, or the block of a header
//! such as `if ready` (LSP.md L10).

use mist::syntax::tokens::TokenKind;

use crate::document::{Document, syntax_error};

/// Text to put in place of what is between two offsets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

impl Edit {
    pub(crate) fn insert(at: usize, text: impl Into<String>) -> Edit {
        Edit {
            start: at,
            end: at,
            text: text.into(),
        }
    }
}

impl Document {
    /// The edits that complete the line above `offset`, where Enter has just
    /// put the cursor. `unit` is one level of indentation.
    ///
    /// The parser says what is missing: only an error right after the line's
    /// last token counts, so that an unfinished expression is left alone.
    pub fn on_enter(&self, offset: usize, unit: &str) -> Vec<Edit> {
        self.completed(offset, unit).unwrap_or_default()
    }

    fn completed(&self, offset: usize, unit: &str) -> Option<Vec<Edit>> {
        if self.checked.is_some() {
            return None;
        }
        let chars = self.lines.chars();
        let newline = |before: usize| chars[..before].iter().rposition(|&c| c == '\n');
        let line_end = newline(offset)?;
        let above = newline(line_end).map_or(0, |n| n + 1);
        let blank = |c: &&char| c.is_whitespace() && **c != '\n';
        let after = chars[offset..].iter().find(|c| !blank(c));
        if !chars[line_end + 1..offset].iter().all(|c| blank(&c))
            || after.is_some_and(|&c| c != '\n')
        {
            return None;
        }

        // The line's tokens, and the one that follows them.
        let first = self.tokens.partition_point(|t| t.span.start < above);
        let next = self.tokens.partition_point(|t| t.span.start < offset);
        let following = self.tokens.get(next)?;
        let last = self.tokens[first..next].last()?;

        let mut edits = Vec::new();
        let problem = self.problems.first()?;
        let (mut at, mut message) = (problem.start, problem.message.clone());
        // The statement before was a block's value until this one followed it.
        if first > 0 && at == self.tokens[first].span.start && message.starts_with("expected ';'") {
            let end = self.tokens[first - 1].span.end;
            edits.push(Edit::insert(end, ";"));
            let text = self.text(0, end) + ";" + &self.text(end, chars.len());
            let Some(error) = syntax_error(&text) else {
                return Some(edits);
            };
            at = error.span.start - 1; // without the `;`
            message = error.message;
        }
        if at != following.span.start {
            return Some(edits);
        }

        let end = last.span.end;
        let header = [("'then'", " then {"), ("'do'", " do {"), ("'{'", " {")]
            .into_iter()
            .find(|(missing, _)| message.starts_with(&format!("expected {missing}")));
        if message.starts_with("expected ';'") {
            edits.push(Edit::insert(end, ";"));
        } else if let Some((_, open)) = header
            && following.kind != TokenKind::LBrace
        {
            let indent: String = chars[above..].iter().take_while(blank).collect();
            // One edit up to the cursor, so that it ends up inside the block.
            let rest = self.text(end, line_end + 1);
            edits.push(Edit {
                start: end,
                end: offset,
                text: format!("{open}{rest}{indent}{unit}"),
            });
            edits.push(Edit::insert(offset, format!("\n{indent}}}")));
        }
        Some(edits)
    }
}
