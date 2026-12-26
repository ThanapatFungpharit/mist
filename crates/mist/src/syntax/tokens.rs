//! Tokens produced by the lexer (GRAMMAR.md §1).

use std::fmt;
use std::sync::Arc;

use crate::numbers::Number;
use crate::source::{Span, quoted};

/// A name or a text, shared by everything that mentions it.
pub type Str = Arc<str>;

macro_rules! tokens {
    ($($group:ident { $($name:ident = $text:literal),* $(,)? })*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum TokenKind { $($($name,)*)* }

        impl TokenKind {
            /// The token as it is written, or what it is.
            pub fn text(self) -> &'static str {
                match self { $($(TokenKind::$name => $text,)*)* }
            }
        }

        $(
            #[doc = concat!("Every token of the group `", stringify!($group), "`.")]
            pub const $group: &[TokenKind] = &[$(TokenKind::$name),*];
        )*
    };
}

tokens! {
    LITERALS {
        Ident = "identifier",
        Number = "number",
        String = "string",
        FormatStart = "f\"",
        FormatEnd = "\"",
        AtIdent = "@constant",
        Eof = "end of file",
        Underscore = "_",
    }
    KEYWORDS {
        And = "and",
        As = "as",
        Break = "break",
        Const = "const",
        Continue = "continue",
        Else = "else",
        Enum = "enum",
        Export = "export",
        Expose = "expose",
        False = "false",
        For = "for",
        Func = "func",
        If = "if",
        Impl = "impl",
        Import = "import",
        In = "in",
        Inline = "inline",
        Let = "let",
        Link = "link",
        Match = "match",
        Mut = "mut",
        Not = "not",
        Or = "or",
        Processors = "processors",
        Public = "public",
        Remote = "remote",
        Repeat = "repeat",
        Return = "return",
        Struct = "struct",
        Ubind = "ubind",
        Unsafe = "unsafe",
        True = "true",
        Null = "null",
        Until = "until",
        While = "while",
    }
    // Longest first, so that the lexer always takes the longest match.
    OPERATORS {
        StarStarEq = "**=",
        LtLtEq = "<<=",
        GtGtEq = ">>=",
        StarStar = "**",
        EqEq = "==",
        BangEq = "!=",
        LtEq = "<=",
        GtEq = ">=",
        LtLt = "<<",
        GtGt = ">>",
        PlusEq = "+=",
        MinusEq = "-=",
        StarEq = "*=",
        SlashEq = "/=",
        PercentEq = "%=",
        AmpEq = "&=",
        PipeEq = "|=",
        CaretEq = "^=",
        Arrow = "->",
        FatArrow = "=>",
        DotDotEq = "..=",
        DotDot = "..",
        ColonColon = "::",
        HashLBracket = "#[",
        Plus = "+",
        Minus = "-",
        Star = "*",
        Slash = "/",
        Percent = "%",
        Lt = "<",
        Gt = ">",
        Amp = "&",
        Pipe = "|",
        Caret = "^",
        Tilde = "~",
        Bang = "!",
        Eq = "=",
        Dot = ".",
        Comma = ",",
        Colon = ":",
        Semicolon = ";",
        LParen = "(",
        RParen = ")",
        LBrace = "{",
        RBrace = "}",
        LBracket = "[",
        RBracket = "]",
    }
}

impl TokenKind {
    /// The keyword `text`, if it is one.
    pub fn keyword(text: &str) -> Option<TokenKind> {
        KEYWORDS.iter().copied().find(|k| k.text() == text)
    }
}

/// What a token stands for.
#[derive(Clone, Debug, PartialEq)]
pub enum TokenValue {
    None,
    Number(Number),
    /// The unescaped text of a string, the name of an identifier, or that of
    /// a constant without its `@`.
    Text(Str),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    /// The source text of the token.
    pub text: Str,
    pub value: TokenValue,
    pub span: Span,
}

impl fmt::Display for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.kind == TokenKind::Eof {
            f.write_str("end of file")
        } else {
            f.write_str(&quoted(&self.text))
        }
    }
}
