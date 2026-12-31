//! Lexer for Mist source text (GRAMMAR.md §1).

use super::tokens::{OPERATORS, Str, Token, TokenKind, TokenValue};
use crate::numbers::{Number, literal_value};
use crate::source::{Diagnostic, Rule, Span, quoted};

pub fn is_ident_start(c: char) -> bool {
    c == '_' || c.is_ascii_alphabetic()
}

pub fn is_ident_char(c: char) -> bool {
    is_ident_start(c) || c.is_ascii_digit()
}

/// Split Mist source text into tokens, ending with an `Eof` token.
pub fn tokenize(source: &str) -> Result<Vec<Token>, Diagnostic> {
    tokenize_file(source, 0)
}

/// [`tokenize`], for the file of this number.
pub fn tokenize_file(source: &str, file: u32) -> Result<Vec<Token>, Diagnostic> {
    Lexer {
        file,
        source: source.chars().collect(),
        pos: 0,
        line: 1,
        line_start: 0,
    }
    .tokens()
}

struct Lexer {
    file: u32,
    source: Vec<char>,
    pos: usize,
    line: usize,
    line_start: usize,
}

/// How deep f-strings can be in one another.
const MAX_FORMATS: usize = 16;

/// What `a // b` is told (D9).
pub(super) const DIVIDED: &str =
    "'//' starts a comment: to divide and round down, use 'div_floor(a, b)'";

const UNCLOSED_PART: &str =
    "this '{' isn't closed on its line: write '{{' for a brace in an f-string";

/// Where a token starts: its offset, line and column.
type Start = (usize, usize, usize);

impl Lexer {
    fn peek(&self, offset: usize) -> Option<char> {
        self.source.get(self.pos + offset).copied()
    }

    fn at(&self, offset: usize, test: impl Fn(char) -> bool) -> bool {
        self.peek(offset).is_some_and(test)
    }

    fn advance(&mut self, count: usize) {
        for _ in 0..count {
            if self.source[self.pos] == '\n' {
                self.line += 1;
                self.line_start = self.pos + 1;
            }
            self.pos += 1;
        }
    }

    fn here(&self) -> Start {
        (self.pos, self.line, self.pos - self.line_start + 1)
    }

    fn span_from(&self, (start, line, column): Start) -> Span {
        Span {
            start,
            end: self.pos,
            line,
            column,
            file: self.file,
        }
    }

    fn text_from(&self, start: Start) -> String {
        self.source[start.0..self.pos].iter().collect()
    }

    fn error(&self, rule: Rule, message: impl Into<String>, start: Start) -> Diagnostic {
        let mut span = self.span_from(start);
        span.end = span.end.max(span.start + 1);
        Diagnostic::new(rule, message, span)
    }

    fn token(&self, kind: TokenKind, value: TokenValue, start: Start) -> Token {
        Token {
            kind,
            text: self.text_from(start).into(),
            value,
            span: self.span_from(start),
        }
    }

    fn tokens(mut self) -> Result<Vec<Token>, Diagnostic> {
        let mut result = Vec::new();
        loop {
            self.skip_trivia()?;
            let start = self.here();
            let Some(c) = self.peek(0) else {
                result.push(self.token(TokenKind::Eof, TokenValue::None, start));
                return Ok(result);
            };
            if c == 'f' && self.peek(1) == Some('"') {
                self.format(start, &mut result, 1)?;
            } else {
                result.push(self.next(c, start)?);
            }
        }
    }

    /// `f"{n} items"` (D35): the texts and the tokens of the parts between braces, between
    /// a `FormatStart` and a `FormatEnd`. It is in `depth - 1` others.
    fn format(
        &mut self,
        start: Start,
        result: &mut Vec<Token>,
        depth: usize,
    ) -> Result<(), Diagnostic> {
        if depth > MAX_FORMATS {
            let message = format!("at most {MAX_FORMATS} f-strings can be in one another");
            return Err(self.error("D35", message, start));
        }
        self.advance(2);
        result.push(self.token(TokenKind::FormatStart, TokenValue::None, start));
        loop {
            let here = self.here();
            let mut text = String::new();
            loop {
                match (self.peek(0), self.peek(1)) {
                    (Some(c @ ('{' | '}')), Some(next)) if c == next => {
                        text.push(c);
                        self.advance(2);
                    }
                    (Some('"' | '{'), _) => break,
                    (Some('}'), _) => {
                        let message = "this '}' closes nothing: write '}}' for a brace in an \
                                       f-string";
                        return Err(self.error("D35", message, self.here()));
                    }
                    _ => text.push(self.character(start)?),
                }
            }
            if !text.is_empty() {
                let value = TokenValue::Text(text.into());
                result.push(self.token(TokenKind::String, value, here));
            }
            let here = self.here();
            self.advance(1);
            if self.source[here.0] == '"' {
                result.push(self.token(TokenKind::FormatEnd, TokenValue::None, here));
                return Ok(());
            }
            result.push(self.token(TokenKind::LBrace, TokenValue::None, here));
            self.format_part(here, result, depth)?;
        }
    }

    /// The tokens after the `{` at `open`, up to its `}`.
    fn format_part(
        &mut self,
        open: Start,
        result: &mut Vec<Token>,
        depth: usize,
    ) -> Result<(), Diagnostic> {
        let mut braces = 1;
        while braces > 0 {
            let from = self.pos;
            self.skip_trivia()?;
            let start = self.here();
            // A string there that doesn't end began with the quote that ends this one.
            let is_open = match self.peek(0) {
                _ if start.1 != open.1 => true,
                None => true,
                Some('"') => !self.has_string(),
                _ => false,
            };
            if is_open {
                // `f"{a // b}"`: the rest of the line is a comment.
                let skipped = &self.source[from..self.pos];
                if let Some(at) = skipped.windows(2).position(|c| c == ['/', '/'])
                    && !skipped[..at].contains(&'\n')
                {
                    let at = from + at;
                    let mut error = self.error("D9", DIVIDED, open);
                    error.span.column += at - open.0;
                    (error.span.start, error.span.end) = (at, at + 2);
                    return Err(error);
                }
                let mut error = self.error("D35", UNCLOSED_PART, open);
                error.span.end = open.0 + 1;
                return Err(error);
            }
            let c = self.peek(0).expect("a character");
            if c == 'f' && self.peek(1) == Some('"') {
                self.format(start, result, depth + 1)?;
                continue;
            }
            let token = self.next(c, start)?;
            match token.kind {
                TokenKind::LBrace => braces += 1,
                TokenKind::RBrace => braces -= 1,
                _ => {}
            }
            result.push(token);
        }
        Ok(())
    }

    fn skip_trivia(&mut self) -> Result<(), Diagnostic> {
        while let Some(c) = self.peek(0) {
            match (c, self.peek(1)) {
                (' ' | '\t' | '\r' | '\n', _) => self.advance(1),
                ('/', Some('/')) => {
                    while self.at(0, |c| c != '\n') {
                        self.advance(1);
                    }
                }
                ('/', Some('*')) => {
                    let start = self.here();
                    self.advance(2);
                    while !(self.peek(0) == Some('*') && self.peek(1) == Some('/')) {
                        if self.peek(0).is_none() {
                            return Err(self.error("D1", "unterminated block comment", start));
                        }
                        self.advance(1);
                    }
                    self.advance(2);
                }
                _ => break,
            }
        }
        Ok(())
    }

    fn next(&mut self, c: char, start: Start) -> Result<Token, Diagnostic> {
        if is_ident_start(c) {
            return Ok(self.identifier(start));
        }
        match c {
            '0'..='9' => return self.number(start),
            '"' => return self.string(start),
            '@' => return self.at_ident(start),
            _ => {}
        }
        for &kind in OPERATORS {
            let text = kind.text();
            if text
                .chars()
                .enumerate()
                .all(|(k, c)| self.peek(k) == Some(c))
            {
                self.advance(text.len());
                return Ok(self.token(kind, TokenValue::None, start));
            }
        }
        self.advance(1);
        if c == '#' {
            return Err(self.error("D1", "a comment starts with '//', not '#'", start));
        }
        if c == '?' {
            // `c ? a : b` goes on with a value, and `x?` doesn't.
            let next = self.source[self.pos..].iter().find(|c| !c.is_whitespace());
            let (rule, message) = if next.is_none_or(|c| ";,.)]}?".contains(*c)) {
                let message = "Mist has no '?': test the value with 'let Some(x) = o else { … };', \
                               or write 'o.unwrap_or(other)'";
                ("D34", message)
            } else {
                let message = "Mist has no '? :': write 'if c { a } else { b }'";
                ("GRAMMAR.md §6.5", message)
            };
            return Err(self.error(rule, message, start));
        }
        Err(self.error(
            "GRAMMAR.md §1.5",
            format!("unexpected character {}", quoted(&c.to_string())),
            start,
        ))
    }

    fn identifier(&mut self, start: Start) -> Token {
        while self.at(0, is_ident_char) {
            self.advance(1);
        }
        let text = self.text_from(start);
        if text == "_" {
            return self.token(TokenKind::Underscore, TokenValue::None, start);
        }
        match TokenKind::keyword(&text) {
            Some(kind) => self.token(kind, TokenValue::None, start),
            None => self.token(TokenKind::Ident, TokenValue::Text(text.into()), start),
        }
    }

    fn digits(&mut self, base: u32, start: Start, what: &str) -> Result<(), Diagnostic> {
        let is_digit = |c: char| c.is_digit(base);
        if !self.at(0, is_digit) {
            return Err(self.error("D2", format!("expected {what} digit"), start));
        }
        while self.at(0, |c| is_digit(c) || c == '_') {
            self.advance(1);
        }
        Ok(())
    }

    fn number(&mut self, start: Start) -> Result<Token, Diagnostic> {
        let value = if self.peek(0) == Some('0') && self.at(1, |c| matches!(c, 'x' | 'b')) {
            let (base, what) = if self.peek(1) == Some('x') {
                (16, "hex")
            } else {
                (2, "binary")
            };
            self.advance(2);
            self.digits(base, start, what)?;
            whole(&self.text_from(start)[2..].replace('_', ""), base)
        } else {
            let decimal = |c: char| c.is_ascii_digit();
            self.digits(10, start, "decimal")?;
            let mut is_float = false;
            // A fraction needs a digit after the dot, so `0..4` is a range.
            if self.peek(0) == Some('.') && self.at(1, decimal) {
                is_float = true;
                self.advance(1);
                self.digits(10, start, "decimal")?;
            }
            if self.at(0, |c| matches!(c, 'e' | 'E')) {
                let signed = self.at(1, |c| matches!(c, '+' | '-'));
                let skipped = if signed { 2 } else { 1 };
                if self.at(skipped, decimal) {
                    is_float = true;
                    self.advance(skipped);
                    self.digits(10, start, "exponent")?;
                }
            }
            let cleaned = self.text_from(start).replace('_', "");
            // A fraction means what the game reads for it (`numbers`).
            if is_float {
                Number::Float(literal_value(&cleaned))
            } else {
                whole(&cleaned, 10)
            }
        };
        if !value.to_f64().is_finite() {
            let message = "this number is too large: the largest is about 1.8e308";
            return Err(self.error("D2", message, start));
        }
        let token = self.token(TokenKind::Number, TokenValue::Number(value), start);
        if self.at(0, is_ident_char) {
            while self.at(0, is_ident_char) {
                self.advance(1);
            }
            let text = quoted(&self.text_from(start));
            return Err(self.error("D2", format!("invalid number literal {text}"), start));
        }
        Ok(token)
    }

    fn string(&mut self, start: Start) -> Result<Token, Diagnostic> {
        self.advance(1); // opening quote
        let mut text = String::new();
        while self.peek(0) != Some('"') {
            text.push(self.character(start)?);
        }
        self.advance(1);
        let value = TokenValue::Text(text.into());
        Ok(self.token(TokenKind::String, value, start))
    }

    /// Whether a string that begins here ends, on its line.
    fn has_string(&self) -> bool {
        let mut rest = self.source[self.pos + 1..].iter();
        while let Some(c) = rest.next() {
            match c {
                '"' => return true,
                '\n' => return false,
                '\\' => _ = rest.next(),
                _ => {}
            }
        }
        false
    }

    /// The next character of a string that began at `start`, or the escape for one.
    fn character(&mut self, start: Start) -> Result<char, Diagnostic> {
        let (c, length) = match self.peek(0) {
            None | Some('\n') => {
                return Err(self.error("D3", "unterminated string literal", start));
            }
            Some('\r') => {
                let here = self.here();
                return Err(self.error("D3", "carriage return in a string literal", here));
            }
            Some('\\') => {
                let escape = self.here();
                let next = self.peek(1);
                let c = match next {
                    Some('n') => '\n',
                    Some(c @ ('"' | '\\')) => c,
                    _ => {
                        self.advance(if matches!(next, None | Some('\n')) {
                            1
                        } else {
                            2
                        });
                        let shown = next.map(String::from).unwrap_or_default();
                        let message = format!(
                            "invalid escape '\\{shown}' (only \\n, \\\" and \\\\ are allowed)"
                        );
                        return Err(self.error("D3", message, escape));
                    }
                };
                (c, 2)
            }
            Some(c) => (c, 1),
        };
        self.advance(length);
        Ok(c)
    }

    fn at_ident(&mut self, start: Start) -> Result<Token, Diagnostic> {
        self.advance(1); // @
        if !self.at(0, |c| c.is_ascii_alphanumeric()) {
            return Err(self.error("D4", "expected a name after '@'", start));
        }
        while self.at(0, |c| c.is_ascii_alphanumeric() || c == '-') {
            self.advance(1);
        }
        let name: Str = self.text_from(start)[1..].into();
        Ok(self.token(TokenKind::AtIdent, TokenValue::Text(name), start))
    }
}

/// A whole number. One past 128 bits, which no literal in MLOG could give
/// either, is the nearest double.
fn whole(digits: &str, base: u32) -> Number {
    i128::from_str_radix(digits, base)
        .map_or_else(
            |_| {
                Number::Float(digits.chars().fold(0.0, |x, c| {
                    x * f64::from(base) + f64::from(c.to_digit(base).expect("a digit"))
                }))
            },
            Number::Int,
        )
        .literal()
}

#[cfg(test)]
mod tests {
    use super::TokenKind as K;
    use super::*;

    fn kinds(source: &str) -> Vec<K> {
        let mut kinds: Vec<K> = tokenize(source).unwrap().iter().map(|t| t.kind).collect();
        assert_eq!(kinds.pop(), Some(K::Eof));
        kinds
    }

    fn message(source: &str) -> String {
        tokenize(source).unwrap_err().message
    }

    #[test]
    fn keywords_and_identifiers() {
        assert_eq!(kinds(""), []);
        assert_eq!(
            kinds("let mut x_1 _ _y struct enum number"),
            [
                K::Let,
                K::Mut,
                K::Ident,
                K::Underscore,
                K::Ident,
                K::Struct,
                K::Enum,
                K::Ident
            ]
        );
        assert_eq!(kinds("number bool str Array Item"), [K::Ident; 5]);
    }

    #[test]
    fn numbers() {
        for (source, value) in [
            ("0", Number::Int(0)),
            ("42", Number::Int(42)),
            ("1_000", Number::Int(1000)),
            ("1.5", Number::Float(1.5)),
            ("1e3", Number::Float(1000.0)),
            ("2.5E-2", Number::Float(0.025)),
            ("1e+2", Number::Float(100.0)),
            ("0xff", Number::Int(255)),
            ("0xFF_FF", Number::Int(65535)),
            ("0b1010", Number::Int(10)),
        ] {
            let tokens = tokenize(source).unwrap();
            assert_eq!(tokens.len(), 2);
            let TokenValue::Number(found) = tokens[0].value else {
                panic!("{source}")
            };
            assert_eq!(found.to_string(), value.to_string());
        }
        for source in ["12abc", "0x", "0b2", "1_x", "0xg"] {
            assert!(tokenize(source).is_err(), "{source}");
        }
        assert_eq!(kinds("0..4"), [K::Number, K::DotDot, K::Number]);
        assert_eq!(kinds("1.x"), [K::Number, K::Dot, K::Ident]);
    }

    #[test]
    fn strings() {
        for (source, value) in [
            (r#""""#, ""),
            (r#""hello""#, "hello"),
            (r#""a\nb""#, "a\nb"),
            (r#""f\"\\.""#, "f\"\\."),
            (r#""{0} // not a comment""#, "{0} // not a comment"),
        ] {
            let token = &tokenize(source).unwrap()[0];
            assert_eq!(token.value, TokenValue::Text(value.into()));
            assert_eq!(&*token.text, source);
        }
        for (source, part) in [
            ("\"abc", "unterminated string"),
            ("\"ab\ncd\"", "unterminated string"),
            (r#""a\tb""#, "invalid escape '\\t'"),
            ("\"a\\", "invalid escape"),
            ("\"a\rb\"", "carriage return"),
        ] {
            assert!(message(source).contains(part), "{source}");
        }
    }

    #[test]
    fn constants() {
        let tokens = tokenize("@copper @phase-fabric @time @0").unwrap();
        let names: Vec<&TokenValue> = tokens[..4].iter().map(|t| &t.value).collect();
        assert_eq!(
            names,
            ["copper", "phase-fabric", "time", "0"]
                .map(|n| TokenValue::Text(n.into()))
                .iter()
                .collect::<Vec<_>>()
        );
        assert!(message("@ x").contains("after '@'"));
    }

    #[test]
    fn the_longest_operator_wins() {
        assert_eq!(
            kinds("a**b <<= >= -> => :: .. #["),
            [
                K::Ident,
                K::StarStar,
                K::Ident,
                K::LtLtEq,
                K::GtEq,
                K::Arrow,
                K::FatArrow,
                K::ColonColon,
                K::DotDot,
                K::HashLBracket
            ]
        );
    }

    #[test]
    fn comments_and_positions() {
        let tokens = tokenize("// é\n/* a\n b */ x").unwrap();
        assert_eq!(tokens[0].span.to_string(), "3:7");
        assert_eq!((tokens[0].span.start, tokens[0].span.end), (16, 17));
        assert_eq!(message("/* a"), "unterminated block comment");
        assert_eq!(message("$"), "unexpected character '$'");
    }
}
