//! What is left of a text that doesn't parse, without what is wrong (LSP.md L11), and so
//! every syntax error in it (SEMANTICS.md S15).

use super::lexer::tokenize;
use super::parser::{parse_files, starts_declaring, starts_drawing};
use super::tokens::{Token, TokenKind};
use crate::source::{Diagnostic, File, Sources};

/// How many times a text is mended before it is given up.
const TRIES: usize = 40;

/// `source` with what doesn't parse taken out, so that the rest does, or `None` if
/// too much is wrong. Everything left is where it was: what is taken out becomes
/// spaces, a missing `;` or `}` takes the place of one, and only at the end is
/// anything added.
pub fn recovered(source: &str) -> Option<String> {
    let mut chars: Vec<char> = source.chars().collect();
    let size = chars.len();
    for _ in 0..TRIES {
        let text: String = chars.iter().collect();
        let Some(e) = syntax_error(&text) else {
            return Some(text);
        };
        if mended(&mut chars, &text, &e, size) == Mended::Not {
            return None;
        }
    }
    None
}

/// The syntax errors in `source`, whose first one is `first`: after each, the rest is read
/// without what is wrong there. There is one for a line at most, and they end where a
/// brace is missing, or anything else that the meaning of the rest depends on: the others
/// would mostly come of the first.
pub fn syntax_errors(source: &str, first: Diagnostic) -> Vec<Diagnostic> {
    let mut chars: Vec<char> = source.chars().collect();
    let size = chars.len();
    let mut last = first.clone();
    let mut found = vec![first];
    for _ in 0..TRIES {
        let text: String = chars.iter().collect();
        if mended(&mut chars, &text, &last, size) != Mended::Here {
            break;
        }
        let text: String = chars.iter().collect();
        // Nothing before the last error is new: it comes of what was taken out.
        let next = syntax_error(&text).filter(|e| e.span.start > last.span.start);
        let Some(mut e) = next.filter(|e| !e.message.ends_with("found end of file")) else {
            break;
        };
        e.span.file = last.span.file;
        // A `;` may have taken the place of a line end.
        let before = source.chars().take(e.span.start);
        (e.span.line, e.span.column) = before.fold((1, 1), |(line, column), c| match c {
            '\n' => (line + 1, 1),
            _ => (line, column + 1),
        });
        // An `else` is left of an `if` that was taken out.
        let is_new = found.last().is_some_and(|f| f.span.line < e.span.line);
        if is_new && !e.message.ends_with("found 'else'") {
            found.push(e.clone());
        }
        last = e;
    }
    found
}

/// The first syntax error in a text, if there is one. What is wrong with an import is
/// none.
pub fn syntax_error(source: &str) -> Option<Diagnostic> {
    // As it is, with its line ends: `File::new` would move what is after them.
    let main = File {
        path: String::new(),
        text: source.to_owned(),
    };
    parse_files(&mut Sources::with(main, |_| Err(String::new()))).err()
}

/// How a text was mended.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mended {
    Not,
    /// What is after the error reads as it did.
    Here,
    /// So that the rest may mean something else, as with a brace.
    Guess,
}

impl Mended {
    /// `Here` if anything changed.
    fn if_changed(changed: bool) -> Mended {
        if changed { Mended::Here } else { Mended::Not }
    }
}

/// Mends `chars`, which are `text`, whose first error is `e`.
fn mended(chars: &mut Vec<char>, text: &str, e: &Diagnostic, size: usize) -> Mended {
    match tokenize(text) {
        Err(e) => match blank_unread(chars, &e) {
            // The rest of the line of an open string goes with it, and so may a `)`.
            true if e.message.starts_with("unterminated") => Mended::Guess,
            changed => Mended::if_changed(changed),
        },
        Ok(tokens) => mend(chars, &tokens, e, size),
    }
}

/// The brackets that close those left open in `source`.
pub fn closers(source: &str) -> String {
    use TokenKind::*;
    let tokens: Vec<Token> = tokenize(source).unwrap_or_default();
    let mut open = Vec::new();
    for t in &tokens {
        match t.kind {
            LParen => open.push(')'),
            LBracket | HashLBracket => open.push(']'),
            LBrace => open.push('}'),
            RParen | RBracket | RBrace => {
                open.pop();
            }
            _ => {}
        }
    }
    open.into_iter().rev().collect()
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
    let is_line = e.message.starts_with("unterminated") || chars.get(start) == Some(&'#');
    if is_line_end || is_line {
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
fn mend(chars: &mut Vec<char>, tokens: &[Token], e: &Diagnostic, size: usize) -> Mended {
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
            return Mended::Guess;
        }
    }
    let previous = at.checked_sub(1).map(|n| tokens[n].span.end);
    if e.message.starts_with("expected ';'") && put(chars, previous, ';') {
        // In the middle of a line, as in `class P { … }`, more than a `;` is wrong.
        let is_end = token.kind == TokenKind::Eof || starts_line(tokens, at);
        return if is_end { Mended::Here } else { Mended::Guess };
    }
    // A declaration inside a block, or a statement among fields or methods: what is
    // around wasn't closed.
    let lists = [
        "expected an identifier for the field name",
        "expected 'func' or '}'",
        "expected 'func', 'const' or '}'",
    ];
    let is_list = lists.iter().any(|what| e.message.starts_with(what));
    let is_outside = is_declaration(tokens, at) || is_list && starts_statement(tokens, at);
    if place.brace.is_some()
        && place.inner == place.brace
        && is_outside
        && starts_line(tokens, at)
        && put(chars, previous, '}')
    {
        return Mended::Guess;
    }
    // In `match a[k {`, the block is read as the fields of a `k { … }`.
    if e.message.starts_with(lists[0])
        && let Some(brace) = place.brace
        && let Some(closing) = left_open(tokens, brace)
        && put(chars, Some(tokens[brace - 1].span.end), closing)
    {
        return Mended::Guess;
    }
    let count = |kind| tokens.iter().filter(|t| t.kind == kind).count();
    if e.message.starts_with("expected '{'")
        && count(TokenKind::LBrace) < count(TokenKind::RBrace)
        && put(chars, previous, '{')
    {
        return Mended::Guess;
    }
    // In `while a < {`, the block is read as the operand that is missing, so the
    // error comes after it.
    let is_header = e.message.starts_with("expected '{' after the '")
        && at > 0
        && tokens[at - 1].kind == TokenKind::RBrace;
    let header = is_header
        .then(|| Place::of(tokens, at - 1).brace)
        .flatten()
        .and_then(|brace| Some((header_start(tokens, brace)?, brace)));
    let (start, end) = header.unwrap_or_else(|| place.region(tokens, at));
    let mut changed = false;
    // Token by token, so that comments stay.
    for t in &tokens[start..end] {
        changed |= blank(chars, t.span.start, t.span.end);
    }
    let count = |kind| tokens[start..end].iter().filter(|t| t.kind == kind).count();
    let is_uneven = count(TokenKind::LBrace) != count(TokenKind::RBrace);
    let is_open = count(TokenKind::LParen) != count(TokenKind::RParen)
        || count(TokenKind::LBracket) != count(TokenKind::RBracket);
    // The block of what was taken out stays, and reads as statements: those of a `switch`
    // or a `struct` are none.
    let has_statements = match tokens[start].kind {
        TokenKind::If | TokenKind::While | TokenKind::For | TokenKind::Repeat => true,
        TokenKind::Func => place.brace.is_none(),
        _ => false,
    };
    let is_block = tokens[end].kind == TokenKind::LBrace && (is_open || !has_statements);
    let is_cut = is_open && !starts_line(tokens, end);
    // `count {`, after an `if` that is missing, reads as a struct literal.
    let is_literal = e.message.contains(" the field name")
        && (place.brace).is_some_and(|brace| tokens[brace].span.line < token.span.line);
    // The bracket belongs somewhere on the lines before.
    let is_unclosed = e.message.contains(" to close ") && starts_line(tokens, at);
    if changed && (is_uneven || is_block || is_cut || is_literal || is_unclosed) {
        return Mended::Guess;
    }
    Mended::if_changed(changed)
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
                Comma if depth == 0 && lists && start < at && !in_type(tokens, start - 1) => break,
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
                Comma if depth == 0 && lists && !in_type(tokens, end) => return (start, end + 1),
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
/// or a loop.
fn header_start(tokens: &[Token], brace: usize) -> Option<usize> {
    use TokenKind::*;
    let mut depth = 0usize;
    for (n, t) in tokens[..brace].iter().enumerate().rev() {
        match t.kind {
            RParen | RBracket | RBrace => depth += 1,
            LParen | LBracket | HashLBracket | LBrace => depth = depth.checked_sub(1)?,
            _ if depth > 0 => {}
            Semicolon => return None,
            If | While | For => return Some(n),
            _ => {}
        }
    }
    None
}

/// What closes the bracket left open on the line of the `{` at `brace`, if a `match`, an
/// `if` or a loop starts there before it.
fn left_open(tokens: &[Token], brace: usize) -> Option<char> {
    use TokenKind::*;
    let inner = Place::of(tokens, brace).inner?;
    let closing = match tokens[inner].kind {
        LParen => ')',
        LBracket => ']',
        _ => return None,
    };
    let line = tokens[brace].span.line;
    let before = tokens[..inner].iter().rev();
    let is_header = before
        .take_while(|t| t.span.line == line)
        .any(|t| matches!(t.kind, If | While | For | Match));
    is_header.then_some(closing)
}

/// Whether the token `n` is between the `<` and `>` of a type, as in `Array<number, 8>`.
fn in_type(tokens: &[Token], n: usize) -> bool {
    use TokenKind::*;
    let mut closed = 0usize;
    for at in (1..n).rev() {
        match tokens[at].kind {
            Semicolon | LBrace | RBrace => return false,
            Gt => closed += 1,
            GtGt => closed += 2,
            // A type's name starts with a capital letter; `a < b` compares.
            Lt if tokens[at - 1].text.starts_with(char::is_uppercase) => {
                if closed == 0 {
                    return true;
                }
                closed -= 1;
            }
            _ => {}
        }
    }
    false
}

/// Whether the token `n` is the first on its line.
fn starts_line(tokens: &[Token], n: usize) -> bool {
    n == 0 || tokens[n - 1].span.line < tokens[n].span.line
}

fn is_declaration(tokens: &[Token], n: usize) -> bool {
    use TokenKind::*;
    matches!(
        tokens[n].kind,
        Const | Enum | Export | Func | Impl | Import | Struct
    ) || starts_declaring(tokens, n)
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
    (begins || starts_drawing(tokens, n) || is_declaration(tokens, n)) && starts_line(tokens, n)
}
