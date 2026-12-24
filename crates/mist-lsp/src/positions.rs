//! Offsets in a source, and the protocol's lines and characters (LSP.md L3).

/// What the client counts characters in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    #[default]
    Utf16,
    Utf32,
}

impl Encoding {
    pub fn named(name: &str) -> Option<Encoding> {
        match name {
            "utf-8" => Some(Encoding::Utf8),
            "utf-16" => Some(Encoding::Utf16),
            "utf-32" => Some(Encoding::Utf32),
            _ => None,
        }
    }

    fn units(self, c: char) -> usize {
        match self {
            Encoding::Utf8 => c.len_utf8(),
            Encoding::Utf16 => c.len_utf16(),
            Encoding::Utf32 => 1,
        }
    }
}

/// A source by code points, with its lines, split at `\n` as the lexer splits
/// them.
#[derive(Debug)]
pub struct Lines {
    chars: Vec<char>,
    starts: Vec<usize>,
}

impl Lines {
    pub fn new(source: &str) -> Lines {
        let chars: Vec<char> = source.chars().collect();
        let ends = chars.iter().enumerate().filter(|&(_, &c)| c == '\n');
        let starts = [0].into_iter().chain(ends.map(|(k, _)| k + 1)).collect();
        Lines { chars, starts }
    }

    pub fn chars(&self) -> &[char] {
        &self.chars
    }

    /// The 0-based line and character of `offset`.
    pub fn position(&self, offset: usize, encoding: Encoding) -> (usize, usize) {
        let offset = offset.min(self.chars.len());
        let line = self.starts.partition_point(|&s| s <= offset) - 1;
        let before = &self.chars[self.starts[line]..offset];
        (line, before.iter().map(|&c| encoding.units(c)).sum())
    }

    /// The offset of a position, kept within its line.
    pub fn offset(&self, line: usize, character: usize, encoding: Encoding) -> usize {
        let Some(&start) = self.starts.get(line) else {
            return self.chars.len();
        };
        let mut units = 0;
        let rest = &self.chars[start..];
        let inside = rest.iter().take_while(|&&c| {
            units += encoding.units(c);
            !matches!(c, '\r' | '\n') && units <= character
        });
        start + inside.count()
    }
}
