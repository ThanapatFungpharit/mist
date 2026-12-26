//! What is left of a text that doesn't parse, without what is wrong
//! (LSP.md L11).

use mist::source::Diagnostic;
use mist::syntax::tokenize;
use mist::syntax::tokens::{Token, TokenKind};

use crate::completion::closers;
use crate::document::syntax_error;

/// How many times a text is mended before it is given up.
const TRIES: usize = 40;

/// `source` with what doesn't parse taken out, so that the rest does, or `None` if
/// too much is wrong. Everything left is where it was: what is taken out becomes
/// spaces, a missing `;` or `}` takes the place of one, and only at the end is
/// anything added.
pub(crate) fn recovered(source: &str) -> Option<String> {
    let mut chars: Vec<char> = source.chars().collect();
    let size = chars.len();
    for _ in 0..TRIES {
        let text: String = chars.iter().collect();
        let mended = match tokenize(&text) {
            Err(e) => blank_unread(&mut chars, &e),
            Ok(tokens) => match syntax_error(&text) {
                None => return Some(text),
                Some(e) => mend(&mut chars, &tokens, &e, size),
            },
        };
        if !mended {
            return None;
        }
    }
    None
}

/// Takes out what the lexer can't read. A string or a comment that isn't closed
/// ends with its line. Gives whether anything changed, as the others here do.
fn blank_unread(chars: &mut [char], e: &Diagnostic) -> bool {
    let (mut start, mut end) = (e.span.start, e.span.end);
    // The line of an open string ends with "\r\n".
    let is_line_end = chars.get(start) == Some(&'\r');
    if is_line_end {
        let quote = chars[..start].iter().rposition(|&c| c == '"');
        start = quote.unwrap_or(start);
    }
    if is_line_end || e.message.starts_with("unterminated") {
        let line = chars[start..].iter().position(|&c| c == '\n');
        end = line.map_or(chars.len(), |n| start + n);
    }
    blank(chars, start, end)
}

fn blank(chars: &mut [char], start: usize, end: usize) -> bool {
    let end = end.min(chars.len());
    let mut changed = false;
    for c in &mut chars[start.min(end)..end] {
        if !c.is_whitespace() {
            *c = ' ';
            changed = true;
        }
    }
    changed
}

/// Mends the syntax error `e`: adds the bracket or the `;` that is missing where
/// there is room, or else takes out the statement, the field or the arm it is in.
fn mend(chars: &mut Vec<char>, tokens: &[Token], e: &Diagnostic, size: usize) -> bool {
    // The token that can't go on; the last one is the end of the file.
    let after = tokens.partition_point(|t| t.span.start <= e.span.start);
    let at = after.saturating_sub(1);
    let place = Place::of(tokens, at);
    let token = &tokens[at];
    if token.kind == TokenKind::Eof && chars.len() == size {
        let text: String = chars.iter().collect();
        let closing = closers(&text);
        if !closing.is_empty() {
            // On a line of its own, as the last may end in a comment.
            chars.push('\n');
            chars.extend(closing.chars());
            return true;
        }
    }
    let previous = at.checked_sub(1).map(|n| tokens[n].span.end);
    if e.message.starts_with("expected ';'") && put(chars, previous, ';') {
        return true;
    }
    // A declaration inside a block, or a statement among fields or methods: what is
    // around wasn't closed.
    let lists = [
        "expected an identifier for the field name",
        "expected 'func' or '}'",
    ];
    let is_list = lists.iter().any(|what| e.message.starts_with(what));
    let is_outside = is_declaration(token.kind) || is_list && starts_statement(tokens, at);
    if place.brace.is_some()
        && place.inner == place.brace
        && is_outside
        && starts_line(tokens, at)
        && put(chars, previous, '}')
    {
        return true;
    }
    let count = |kind| tokens.iter().filter(|t| t.kind == kind).count();
    if e.message.starts_with("expected '{'")
        && count(TokenKind::LBrace) < count(TokenKind::RBrace)
        && put(chars, previous, '{')
    {
        return true;
    }
    // `while a < b {` without its `do` may be noticed after the block, or inside it,
    // where `b {` started a struct.
    let is_header = ["expected 'do'", "expected 'then'"]
        .iter()
        .any(|missing| e.message.starts_with(missing));
    let brace = if is_header && at > 0 && tokens[at - 1].kind == TokenKind::RBrace {
        Place::of(tokens, at - 1).brace
    } else {
        place.brace
    };
    let header = brace.and_then(|brace| Some((unfinished_header(tokens, brace)?, brace)));
    let (start, end) = header.unwrap_or_else(|| place.region(tokens, at));
    let mut changed = false;
    // Token by token, so that comments stay.
    for t in &tokens[start..end] {
        changed |= blank(chars, t.span.start, t.span.end);
    }
    changed
}

/// Writes `c` right after a token that ends at `end`, if there is a space, a line
/// end or nothing.
fn put(chars: &mut Vec<char>, end: Option<usize>, c: char) -> bool {
    let Some(end) = end else {
        return false;
    };
    match chars.get(end) {
        None => chars.push(c),
        Some(space) if space.is_whitespace() => chars[end] = c,
        Some(_) => return false,
    }
    true
}

/// The brackets open before a token, by the tokens that open them.
struct Place {
    inner: Option<usize>,
    brace: Option<usize>,
}

impl Place {
    fn of(tokens: &[Token], at: usize) -> Place {
        use TokenKind::*;
        let mut open: Vec<usize> = Vec::new();
        for (n, t) in tokens[..at].iter().enumerate() {
            match t.kind {
                LParen | LBracket | HashLBracket | LBrace => open.push(n),
                // It closes what was left open inside.
                RBrace => {
                    let brace = open.iter().rposition(|&n| tokens[n].kind == LBrace);
                    open.truncate(brace.unwrap_or(open.len()));
                }
                RParen | RBracket => {
                    open.pop_if(|n| tokens[*n].kind != LBrace);
                }
                _ => {}
            }
        }
        let brace = open.iter().rev().find(|&&n| tokens[n].kind == LBrace);
        Place {
            inner: open.last().copied(),
            brace: brace.copied(),
        }
    }

    /// The tokens of the statement around `at`, or of what a comma parts from the
    /// next: the first, and the one after the last. A block after it is left.
    fn region(&self, tokens: &[Token], at: usize) -> (usize, usize) {
        use TokenKind::*;
        let lists = self.inner == self.brace;
        let first = self.brace.map_or(0, |n| n + 1);
        let mut depth = 0usize;
        // The `;` in `[0; N]` ends nothing.
        let mut is_inside = !lists;
        let mut start = at;
        while start > first {
            let previous = &tokens[start - 1];
            match previous.kind {
                Semicolon if depth == 0 && !is_inside => break,
                Comma if depth == 0 && lists && start < at => break,
                RBrace
                    if depth == 0 && (starts_line(tokens, start) || tokens[start].kind == Else) =>
                {
                    break;
                }
                RParen | RBracket | RBrace => depth += 1,
                LParen | LBracket | HashLBracket | LBrace => {
                    is_inside &= depth > 0;
                    depth = depth.saturating_sub(1);
                }
                _ => {}
            }
            start -= 1;
            if depth == 0 && starts_statement(tokens, start) {
                break;
            }
        }
        let mut depth = 0usize;
        let mut end = at;
        while tokens[end].kind != Eof {
            let kind = tokens[end].kind;
            match kind {
                _ if depth == 0 && end > start && starts_statement(tokens, end) => break,
                Semicolon if depth == 0 => return (start, end + 1),
                Comma if depth == 0 && lists => return (start, end + 1),
                LBrace if depth == 0 && end > start => break,
                LParen | LBracket | HashLBracket | LBrace => depth += 1,
                RBrace if depth == 0 => {
                    // One too many, if nothing comes before it.
                    return (start, if end > start { end } else { end + 1 });
                }
                RParen | RBracket | RBrace => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 && kind == RBrace {
                        return (start, end + 1);
                    }
                }
                _ => {}
            }
            end += 1;
        }
        (start, end)
    }
}

/// Where the header right before the `{` at `brace` starts, if it is that of an `if`
/// or a loop without its `then` or `do`.
fn unfinished_header(tokens: &[Token], brace: usize) -> Option<usize> {
    use TokenKind::*;
    let mut depth = 0usize;
    for (n, t) in tokens[..brace].iter().enumerate().rev() {
        match t.kind {
            RParen | RBracket | RBrace => depth += 1,
            LParen | LBracket | HashLBracket | LBrace => depth = depth.checked_sub(1)?,
            _ if depth > 0 => {}
            Then | Do | Semicolon => return None,
            If | While | For => {
                // In `if p == P { x: 1 } then`, the braces are the condition's.
                let next = after_block(tokens, brace);
                let is_condition = next.is_some_and(|t| matches!(t.kind, Then | Do));
                return (!is_condition).then_some(n);
            }
            _ => {}
        }
    }
    None
}

/// The token after the `}` that closes the `{` at `brace`.
fn after_block(tokens: &[Token], brace: usize) -> Option<&Token> {
    let mut depth = 0usize;
    let close = tokens[brace..].iter().position(|t| {
        match t.kind {
            TokenKind::LBrace => depth += 1,
            TokenKind::RBrace => depth -= 1,
            _ => {}
        }
        depth == 0
    })?;
    tokens.get(brace + close + 1)
}

/// Whether the token `n` is the first on its line.
fn starts_line(tokens: &[Token], n: usize) -> bool {
    n == 0 || tokens[n - 1].span.line < tokens[n].span.line
}

fn is_declaration(kind: TokenKind) -> bool {
    use TokenKind::*;
    matches!(
        kind,
        Const | Enum | Export | Expose | Func | Impl | Import | Inline | Link | Remote | Struct
    )
}

/// Whether a line starts with the token `n`, which begins a statement: what is
/// written before it, unfinished, ends there.
fn starts_statement(tokens: &[Token], n: usize) -> bool {
    use TokenKind::*;
    let kind = tokens[n].kind;
    let begins = matches!(
        kind,
        Break | Continue | For | If | Let | Match | Repeat | Return | Ubind | While
    );
    (begins || is_declaration(kind)) && starts_line(tokens, n)
}
