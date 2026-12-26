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
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use unicode_width::UnicodeWidthStr;

/// A region of source text: offsets in code points, plus the 1-based start
/// position.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub line: usize,
    pub column: usize,
    /// Which of the program's files, by its place in [`Sources::files`].
    pub file: u32,
}

impl Span {
    /// No place in the source.
    pub const NONE: Span = Span {
        start: 0,
        end: 0,
        line: 0,
        column: 0,
        file: 0,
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

/// A file of a program.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct File {
    /// As it is shown in errors.
    pub path: String,
    pub text: String,
}

impl File {
    /// `text`, with one kind of line end, so that a string over two lines prints
    /// the same.
    pub fn new(path: impl Into<String>, text: &str) -> File {
        File {
            path: path.into(),
            text: text.replace("\r\n", "\n").replace('\r', "\n"),
        }
    }
}

impl File {
    /// The module `name`, from the file at `path`.
    pub fn read(name: &str, path: &Path) -> Result<File, String> {
        let shown = path.display().to_string();
        match std::fs::read_to_string(path) {
            Ok(text) => Ok(File::new(shown, &text)),
            Err(e) => Err(format!("can't read module '{name}' from '{shown}': {e}")),
        }
    }
}

/// The folder of a program, which the paths of all its imports start from
/// (GRAMMAR.md D28).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Folder {
    path: PathBuf,
    /// Its name and those of the folders it is in, the outermost first.
    names: Arc<[String]>,
}

impl Folder {
    pub fn new(path: &Path) -> Folder {
        Folder {
            path: path.to_owned(),
            names: names(path).into(),
        }
    }

    /// The folder that the file at `path` is in.
    pub fn around(path: &Path) -> Folder {
        Folder::new(path.parent().unwrap_or(path))
    }

    /// The module that an import of `path` means, such as `lib/shapes`: every path to
    /// a file gives the same.
    pub fn module(&self, path: &str) -> String {
        let is_up = |part: &&str| *part == "..";
        let ups = path.split('/').take_while(is_up).count();
        let Some(outer) = self.names.len().checked_sub(ups) else {
            return path.to_owned(); // there is no such folder
        };
        let mut target = self.names[..outer].to_vec();
        target.extend(path.split('/').skip(ups).map(str::to_owned));
        self.path_to(&target)
    }

    /// The module that the file at `path` is, if it can be one.
    pub fn module_at(&self, path: &Path) -> Option<String> {
        let mut target = names(path);
        let file = target.pop()?;
        target.push(file.strip_suffix(".mist")?.to_owned());
        Some(self.path_to(&target))
    }

    fn path_to(&self, target: &[String]) -> String {
        let both = self.names.iter().zip(target);
        let shared = both.take_while(|(a, b)| a == b).count();
        // The last is a file's name, not that of a folder.
        let shared = shared.min(target.len() - 1);
        "../".repeat(self.names.len() - shared) + &target[shared..].join("/")
    }

    /// Where the file of `module` is.
    pub fn file(&self, module: &str) -> PathBuf {
        let mut path = self.path.clone();
        for part in module.split('/') {
            if part != ".." {
                path.push(part);
            } else if path.file_name().is_some() {
                path.pop();
            } else {
                path.push("..");
            }
        }
        path.as_mut_os_string().push(".mist");
        path
    }
}

/// The names in a path, from the root of the disk on.
fn names(path: &Path) -> Vec<String> {
    let is_here = path.as_os_str().is_empty();
    let path = if is_here { Path::new(".") } else { path };
    let mut names = Vec::new();
    for part in std::path::absolute(path).unwrap_or_default().components() {
        match part {
            Component::Normal(name) => names.push(name.to_string_lossy().into_owned()),
            Component::ParentDir => drop(names.pop()),
            _ => {}
        }
    }
    names
}

type Load = Box<dyn Fn(&str) -> Result<File, String> + Send + Sync>;

/// The files of a program: the one that is compiled, and the modules it imports,
/// once they are read (GRAMMAR.md D28).
pub struct Sources {
    files: Vec<File>,
    folder: Folder,
    load: Load,
}

impl Sources {
    /// `text` alone: it can't import anything.
    pub fn new(text: &str) -> Sources {
        let load = |module: &str| Err(format!("there is no module '{module}' to import here"));
        Sources::with(File::new("", text), load)
    }

    /// Gets each module from `load`, given its path from the folder of `main`, such as
    /// `lib/shapes`, or why there is none.
    pub fn with(
        main: File,
        load: impl Fn(&str) -> Result<File, String> + Send + Sync + 'static,
    ) -> Sources {
        let folder = Folder::around(Path::new(&main.path));
        Sources::within(folder, main, load)
    }

    /// The same with paths that start from `folder`, which `main` may be a module of.
    pub fn within(
        folder: Folder,
        main: File,
        load: impl Fn(&str) -> Result<File, String> + Send + Sync + 'static,
    ) -> Sources {
        Sources {
            files: vec![main],
            folder,
            load: Box::new(load),
        }
    }

    /// `text`, from the file at `path`: its modules are found from the folder of that.
    pub fn beside(path: &Path, text: &str) -> Sources {
        let main = File::new(path.display().to_string(), text);
        let folder = Folder::around(path);
        Sources::within(folder.clone(), main, move |module| {
            File::read(module, &folder.file(module))
        })
    }

    pub fn main(&self) -> &str {
        &self.files[0].text
    }

    /// What the others import the main file as, if it is a file that can be imported.
    pub(crate) fn main_module(&self) -> Option<String> {
        self.folder.module_at(Path::new(&self.files[0].path))
    }

    pub(crate) fn folder(&self) -> &Folder {
        &self.folder
    }

    /// Every file read so far, by number.
    pub fn files(&self) -> &[File] {
        &self.files
    }

    /// The file that `span` is in.
    pub fn of(&self, span: Span) -> &File {
        &self.files[span.file as usize]
    }

    pub(crate) fn load(&mut self, module: &str) -> Result<&str, String> {
        let file = (self.load)(module)?;
        Ok(self.add(file))
    }

    /// Forgets the modules, to read them again.
    pub(crate) fn restart(&mut self) {
        self.files.truncate(1);
    }

    pub(crate) fn add(&mut self, file: File) -> &str {
        self.files.push(file);
        &self.files.last().expect("it was just added").text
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
#[derive(Clone, Debug)]
pub struct Renderer<'a> {
    /// Without their line ends.
    lines: Vec<&'a str>,
    path: &'a str,
    color: bool,
}

impl<'a> Renderer<'a> {
    pub fn new(source: &'a str, path: &'a str, color: bool) -> Renderer<'a> {
        let lines = source.split('\n').map(|l| l.trim_end_matches('\r'));
        Renderer {
            lines: lines.collect(),
            path,
            color,
        }
    }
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
        let line = self.lines.get(span.line - 1).copied().unwrap_or_default();
        // Underline to the span's end, or to the end of its first line.
        let (before, rest) = split_after(line, span.column - 1);
        let (marked, _) = split_after(rest, span.end.saturating_sub(span.start));
        let pad = " ".repeat(shown(before).width());
        let width = shown(marked).width().max(1);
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
            shown(line),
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

/// The first `count` characters of `text`, and the rest.
fn split_after(text: &str, count: usize) -> (&str, &str) {
    let end = text
        .char_indices()
        .nth(count)
        .map_or(text.len(), |(n, _)| n);
    text.split_at(end)
}

/// `text` as a terminal is given it: with characters that have a width, so that
/// what is under it lines up. As in rustc, a tab is four spaces, and what would
/// move the cursor or turn the text around has a visible stand-in.
fn shown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\t' => out.push_str("    "),
            '\0'..='\x1f' => out.extend(char::from_u32(0x2400 + u32::from(c))),
            '\x7f' => out.push('\u{2421}'),
            '\u{80}'..='\u{9f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => {
                out.push(char::REPLACEMENT_CHARACTER);
            }
            c => out.push(c),
        }
    }
    out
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
        Renderer::new(source, "main.mist", false)
    }

    /// The source line and the carets under it, for the first `wanted`.
    fn underlined(source: &str, wanted: &str) -> (String, String) {
        let at = source.find(wanted).unwrap();
        let before = &source[..at];
        let start = before.chars().count();
        let line_start = before.rfind('\n').map_or(0, |n| n + 1);
        let span = Span {
            start,
            end: start + wanted.chars().count(),
            line: before.matches('\n').count() + 1,
            column: before[line_start..].chars().count() + 1,
            file: 0,
        };
        let text = plain(source).render(Level::Error, "m", span);
        let lines: Vec<&str> = text.lines().collect();
        let after_bar = |line: &str| line.split_once("| ").unwrap().1.to_owned();
        (after_bar(lines[3]), after_bar(lines[4]))
    }

    #[test]
    fn a_module_has_one_path() {
        let folder = Folder::around(Path::new("/games/maps/main.mist"));
        for (written, module, file) in [
            ("shapes", "shapes", "/games/maps/shapes.mist"),
            ("lib/shapes", "lib/shapes", "/games/maps/lib/shapes.mist"),
            (
                "../maps/lib/shapes",
                "lib/shapes",
                "/games/maps/lib/shapes.mist",
            ),
            ("../../games/x", "../x", "/games/x.mist"),
            ("../maps", "../maps", "/games/maps.mist"),
            ("../../x", "../../x", "/x.mist"),
            ("../../../x", "../../../x", "/../x.mist"),
        ] {
            assert_eq!(folder.module(written), module, "{written}");
            assert_eq!(folder.file(module), Path::new(file), "{written}");
        }
        let at = |path: &str| folder.module_at(Path::new(path));
        assert_eq!(at("/games/maps/lib/a.mist").as_deref(), Some("lib/a"));
        assert_eq!(at("/games/a.mist").as_deref(), Some("../a"));
        assert_eq!(at("/games/a.txt"), None);
        assert_eq!(at(""), None);
        let here = Folder::around(Path::new("main.mist"));
        assert_eq!(here.file("a/b"), Path::new("a/b.mist"));
        assert_eq!(here.file("../../b"), Path::new("../../b.mist"));
        assert_eq!(
            here.module_at(Path::new("a/b.mist")).as_deref(),
            Some("a/b")
        );
    }

    #[test]
    fn the_span_is_underlined_as_rustc_does() {
        let source = "let a = 1;\nlet y = z + 1;\n";
        let span = Span {
            start: 19,
            end: 20,
            line: 2,
            column: 9,
            file: 0,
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
    fn a_long_span_stops_at_its_first_line() {
        let source = "\tif a {\n}\n";
        let span = Span {
            start: 1,
            end: 9,
            line: 1,
            column: 2,
            file: 0,
        };
        let text = plain(source).render(Level::Error, "m", span);
        assert!(text.ends_with("1 |     if a {\n  |     ^^^^^^\n"), "{text}");
    }

    #[test]
    fn carets_line_up_under_any_character() {
        let carets = |source, wanted| underlined(source, wanted).1;
        // Two columns wide.
        assert_eq!(
            carets("x = \"日本\" + zz;", "zz"),
            format!("{}^^", " ".repeat(13))
        );
        assert_eq!(
            carets("x = \"日本\";", "\"日本\""),
            format!("{}^^^^^^", " ".repeat(4))
        );
        // None: an accent of its own.
        assert_eq!(carets("\"e\u{301}\" zz", "zz"), "    ^^");
        // A family joined into one picture.
        assert_eq!(carets("\"👨\u{200d}👩\u{200d}👧\" zz", "zz"), "     ^^");
        // Tabs, also in what is underlined.
        assert_eq!(
            underlined("\ta\t+ b", "a\t+ b"),
            ("    a    + b".to_owned(), "    ^^^^^^^^".to_owned())
        );
        // What would move the cursor or reverse the text.
        assert_eq!(
            underlined("\"\x1b\u{202e}\" zz", "zz"),
            ("\"␛\u{fffd}\" zz".to_owned(), "     ^^".to_owned())
        );
        // On a later line, of a file with Windows line ends.
        assert_eq!(
            underlined("é\r\né zz\r\n", "zz\r\n"),
            ("é zz".to_owned(), "  ^^".to_owned())
        );
    }

    #[test]
    fn a_place_past_the_end_is_the_end() {
        let span = Span {
            start: 2,
            end: 3,
            line: 2,
            column: 1,
            file: 0,
        };
        let text = plain("a\n").render(Level::Error, "m", span);
        assert!(text.ends_with("2 | \n  | ^\n"), "{text}");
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
        let r = Renderer::new("", "main.mist", true);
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
