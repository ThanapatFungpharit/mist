//! Quick fixes: the edits that solve an error (LSP.md L12).

use mist::semantics::Type;
use mist::syntax::ast::{Expr, ExprKind};
use mist::syntax::parser::{starts_declaring, written_imports};
use mist::syntax::tokenize;
use mist::syntax::tokens::{Token, TokenKind};
use mist::syntax::walk::{Node, walk};

use crate::completion::CompletionKind;
use crate::document::{Checked, Document, Problem, own};
use crate::enter::Edit;

/// How many names are offered for one that nothing has.
const NAMES: usize = 3;

/// What solves a problem.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fix {
    pub title: String,
    pub problem: Problem,
    /// In the order of the source.
    pub edits: Vec<Edit>,
    /// Whether it is the only one for its problem.
    pub is_only: bool,
}

type Candidate = (String, Vec<Edit>);

impl Document {
    /// The fixes for the problems that touch what is between two offsets.
    pub fn fixes(&self, start: usize, end: usize) -> Vec<Fix> {
        let near = |p: &&Problem| p.start <= end && start <= p.end;
        let mut found = Vec::new();
        for problem in self.problems.iter().chain(&self.warnings).filter(near) {
            let (mut solved, mut named) = (Vec::new(), Vec::new());
            for candidate in self.candidates(problem) {
                match self.others(problem, &candidate.1) {
                    Some(others) if others.is_empty() => solved.push(candidate),
                    // The right name may be used wrongly.
                    Some(others) if others.iter().all(|m| unknown(m).is_none()) => {
                        named.push(candidate);
                    }
                    _ => {}
                }
            }
            let is_named = solved.is_empty() && unknown(&problem.message).is_some();
            let mut candidates = if is_named { named } else { solved };
            candidates.truncate(NAMES);
            let is_only = candidates.len() == 1;
            found.extend(candidates.into_iter().map(|(title, edits)| Fix {
                title,
                problem: problem.clone(),
                edits,
                is_only,
            }));
        }
        found
    }

    /// The errors in the place of `problem` after `edits`, if it is gone: none, when
    /// they solve it.
    fn others(&self, problem: &Problem, edits: &[Edit]) -> Option<Vec<String>> {
        let mut text = String::new();
        let mut last = 0;
        // Where the problem is afterwards: an edit may be right before it.
        let (mut first, mut place) = (problem.start, problem.start);
        for e in edits {
            text += &self.text(last, e.start);
            text += &e.text;
            last = e.end;
            if e.end <= problem.start {
                let moved = |at: usize| at + e.text.chars().count() - (e.end - e.start);
                place = moved(place);
                if e.end < problem.start {
                    first = moved(first);
                }
            }
        }
        text += &self.text(last, self.lines.chars().len());
        let after = self.again(&text);
        if self.checked.is_none() {
            // The parser stops at the first error: it has to get further.
            let is_further =
                after.checked.is_some() || after.problems.iter().all(|p| p.start > place);
            return is_further.then(Vec::new);
        }
        after.checked.as_ref()?;
        let mut messages: Vec<String> = (after.problems.into_iter())
            .filter(|p| (first..=place).contains(&p.start))
            .map(|p| p.message)
            .collect();
        for known in self.problems.iter().filter(|p| p.start == problem.start) {
            if known != problem
                && let Some(n) = messages.iter().position(|m| *m == known.message)
            {
                messages.remove(n);
            }
        }
        (!messages.contains(&problem.message)).then_some(messages)
    }

    /// What may solve a problem, the likeliest first.
    fn candidates(&self, problem: &Problem) -> Vec<Candidate> {
        let message = &*problem.message;
        let mut found = self.words(problem);
        if let Some(token) = message.strip_prefix("expected '").and_then(quoted) {
            found.extend(self.missing_token(problem, token));
        }
        if message.starts_with("type arguments in an expression need '::'") {
            found.push(insert("Add '::'", problem.start, "::"));
        }
        if message.contains(" takes no type arguments: ") {
            let edit = Edit {
                start: problem.start,
                end: problem.end,
                text: String::new(),
            };
            found.push(("Remove the type arguments".to_owned(), vec![edit]));
        }
        if message.starts_with("Mist has no 'inline'") {
            let next = self.tokens.iter().find(|t| t.span.start > problem.start);
            let edit = Edit {
                start: problem.start,
                end: next.map_or(problem.end, |t| t.span.start),
                text: String::new(),
            };
            found.push(("Remove 'inline'".to_owned(), vec![edit]));
        }
        if message.starts_with("'==' only compares") {
            let is_in = |t: &&Token| (problem.start..problem.end).contains(&t.span.start);
            // The operands may have one in brackets, but the last one compares.
            let mut depth = 0;
            let compares = self.tokens.iter().filter(is_in).rfind(|t| {
                match t.kind {
                    TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => depth += 1,
                    TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => depth -= 1,
                    _ => {}
                }
                depth == 0 && t.kind == TokenKind::EqEq
            });
            found.extend(compares.map(|t| {
                let edit = Edit {
                    start: t.span.start,
                    end: t.span.end,
                    text: "=".to_owned(),
                };
                ("Assign with '='".to_owned(), vec![edit])
            }));
        }
        if message.starts_with("'//' starts a comment") {
            found.extend(self.division(problem));
        }
        if message.contains("; to copy its value, write 'copy(") {
            let edits = vec![
                Edit::insert(problem.start, "copy("),
                Edit::insert(problem.end, ")"),
            ];
            found.push(("Copy it".to_owned(), edits));
        }
        if message.contains("; to read its value, write '*")
            || message.contains("; write through it with '*")
        {
            found.push(insert("Write '*' before it", problem.start, "*"));
        }
        if message.contains(", put parentheses around the ") {
            let edits = vec![
                Edit::insert(problem.start, "("),
                Edit::insert(problem.end, ")"),
            ];
            found.push(("Add parentheses".to_owned(), edits));
        }
        if message.contains("'let mut'") {
            found.extend(self.mutable(problem));
        }
        if message.contains("add ';'") {
            found.push(insert("Add ';'", problem.end, ";"));
        }
        if let Some((_, rest)) = message.split_once("pass a borrow such as '") {
            let amp = quoted(rest).unwrap_or("").trim_end_matches('x');
            found.push(insert(&format!("Pass '{amp}'"), problem.start, amp));
        }
        if message.ends_with("borrow with '&mut'") {
            found.push(insert("Pass '&mut'", problem.start + 1, "mut "));
        }
        if message.contains("use 'copy(&") {
            let edits = vec![
                Edit::insert(problem.start, "copy(&"),
                Edit::insert(problem.end, ")"),
            ];
            found.push(("Move a copy".to_owned(), edits));
        }
        if message.starts_with("missing field(s) ") {
            found.extend(self.missing_fields(problem));
        }
        if let Some((_, arms)) = message.split_once("is not exhaustive: missing ") {
            found.extend(self.missing_arms(problem, arms));
        }
        if let Some(name) = unknown(message)
            && !message.contains("; to subtract, ")
        {
            found.extend(self.similar(problem, name));
        }
        let import = self.missing_import(problem);
        found.extend(import.or_else(|| self.named_import(problem)));
        found.extend(self.overload(problem));
        found
    }

    /// The `import` that a message says to write.
    fn named_import(&self, problem: &Problem) -> Option<Candidate> {
        let (_, rest) = problem.message.split_once("write 'import ")?;
        let (module, _) = rest.split_once(';')?;
        // It may be there with another name.
        let mut imports = written_imports(&self.tokens).into_iter();
        if imports.any(|(path, _)| path == module) {
            return None;
        }
        let edit = Edit::insert(self.import_place(), format!("import {module};\n"));
        Some((format!("Import '{module}'"), vec![edit]))
    }

    /// `overload` before a function that adds to another (SEMANTICS.md S52).
    fn overload(&self, problem: &Problem) -> Option<Candidate> {
        if !problem.message.contains("write 'overload ") {
            return None;
        }
        Some(insert("Make it an overload", problem.start, "overload "))
    }

    /// Words of other languages.
    fn words(&self, problem: &Problem) -> Vec<Candidate> {
        let message = &*problem.message;
        let (start, end) = (problem.start, problem.end);
        let write = |text: &str| {
            let edit = Edit {
                start,
                end,
                text: text.to_owned(),
            };
            (format!("Write '{}'", text.trim()), vec![edit])
        };
        if message.starts_with("Mist has no 'public'") {
            let after = self.lines.chars()[end..].iter();
            let blank = after.take_while(|c| **c == ' ').count();
            let edit = Edit {
                start,
                end: end + blank,
                text: String::new(),
            };
            return vec![("Remove 'public'".to_owned(), vec![edit]), write("export")];
        }
        if message.starts_with("a function is declared with 'func'") {
            return vec![write("func")];
        }
        if message.starts_with("a variable is declared with 'let'") {
            return vec![write("let mut")];
        }
        if message.starts_with("variables are declared with 'let'") {
            return vec![write("let")];
        }
        if let Some((_, new)) = message.split_once("put a space before it: '") {
            return vec![write(quoted(new).unwrap_or(new))];
        }
        if message.starts_with("unknown constant ")
            && let Some((_, new)) = message.split_once("before the '-': '")
        {
            return vec![write(quoted(new).unwrap_or(new))];
        }
        if message.starts_with("unknown constant ")
            && let Some((_, new)) = message.split_once("; it is now '")
        {
            return vec![write(quoted(new).unwrap_or(new))];
        }
        if message.ends_with(", found '=': to compare, write '=='") {
            return vec![write("==")];
        }
        if message.contains(" is a variant of '")
            && let Some((_, new)) = message.rsplit_once(": write '")
        {
            return vec![write(quoted(new).unwrap_or(new))];
        }
        let Some(rest) = message.strip_prefix("Mist has no '") else {
            return Vec::new();
        };
        let Some(new) = rest.split_once("': use '").and_then(|(_, new)| quoted(new)) else {
            return Vec::new();
        };
        // `x++` becomes `x += 1`, and `!x` becomes `not x`.
        let chars = self.lines.chars();
        let is_apart = |c: Option<&char>| c.is_none_or(|c| c.is_whitespace() || *c == ';');
        let before = start.checked_sub(1).and_then(|n| chars.get(n));
        let is_first = is_apart(before) || matches!(before, Some('(' | '[' | '{'));
        let left = if is_first { "" } else { " " };
        let right = if is_apart(chars.get(end)) { "" } else { " " };
        vec![write(&format!("{left}{new}{right}"))]
    }

    /// The token that the parser misses, after the one before the error.
    fn missing_token(&self, problem: &Problem, token: &str) -> Option<Candidate> {
        // Where a brace is missing can't be told from where it is noticed.
        if matches!(token, "{" | "}") {
            return None;
        }
        let before = self
            .tokens
            .partition_point(|t| t.span.start < problem.start);
        let end = self.tokens[..before].last()?.span.end;
        let is_apart =
            token.starts_with(|c: char| c.is_alphabetic()) || matches!(token, "=" | "=>");
        let space = if is_apart { " " } else { "" };
        Some(insert(
            &format!("Add '{token}'"),
            end,
            &format!("{space}{token}"),
        ))
    }

    /// `div_floor(a, b)` for `a // b`, where the operands are simple enough to tell
    /// where they start and end.
    fn division(&self, problem: &Problem) -> Option<Candidate> {
        use TokenKind::{
            Amp, AtIdent, Bang, ColonColon, Dot, Eq, Ident, LBracket, LParen, Minus, Mut, Number,
            Percent, RBracket, RParen, Semicolon, Slash, Star, StarStar, Tilde,
        };
        let is_operand = |t: &Token| matches!(t.kind, Number | Ident | AtIdent);
        let next = (self.tokens).partition_point(|t| t.span.start < problem.start);
        let (left, before) = self.tokens[..next].split_last()?;
        let is_infix = |n: usize| {
            let t = before.len().checked_sub(n).map(|n| &before[n]);
            t.is_some_and(|t| is_operand(t) || matches!(t.kind, RParen | RBracket))
        };
        let binds = match before.last().map(|t| t.kind) {
            Some(Minus | Amp) => !is_infix(2),
            Some(kind) => matches!(
                kind,
                Star | Slash | Percent | StarStar | Tilde | Bang | Dot | ColonColon | Mut
            ),
            None => false,
        };
        if !is_operand(left) || binds {
            return None;
        }

        let chars = self.lines.chars();
        let line = chars[problem.end..].iter().take_while(|c| **c != '\n');
        let comment = tokenize(&line.collect::<String>()).ok()?;
        let is_assigned = comment.first()?.kind == Eq;
        let (right, after) = comment[usize::from(is_assigned)..].split_first()?;
        let goes_on = matches!(
            after.first()?.kind,
            Dot | LParen | LBracket | ColonColon | StarStar
        );
        // `a //= b + c` divides by all of it.
        let is_all = !is_assigned || after.first()?.kind == Semicolon;
        if !is_operand(right) || goes_on || !is_all {
            return None;
        }
        let assigned = if is_assigned {
            format!("{} = ", left.text)
        } else {
            String::new()
        };
        let edit = Edit {
            start: left.span.start,
            end: problem.end + right.span.end,
            text: format!("{assigned}div_floor({}, {})", left.text, right.text),
        };
        Some(("Use 'div_floor'".to_owned(), vec![edit]))
    }

    /// `mut` where the variable at the problem is declared.
    fn mutable(&self, problem: &Problem) -> Option<Candidate> {
        let (start, end) = self.definition(problem.start)?;
        let title = format!("Declare '{}' with 'let mut'", self.text(start, end));
        Some(insert(&title, start, "mut "))
    }

    /// The names that can be written instead of `name`, which nothing has.
    fn similar(&self, problem: &Problem, name: &str) -> Vec<Candidate> {
        let inside = |t: &&Token| problem.start <= t.span.start && t.span.end <= problem.end;
        let mut tokens = self.tokens.iter().filter(inside);
        let Some(token) = tokens.rfind(|t| *t.text == *own(name)) else {
            return Vec::new();
        };
        let (start, end) = (token.span.start, token.span.end);
        let now = problem
            .message
            .split_once("; it is now ")
            .map(|(_, new)| new);
        let mut near: Vec<(usize, String)> = (self.completions(end).into_iter())
            .filter(|c| c.kind != CompletionKind::Keyword && *c.label != *token.text)
            .filter_map(|c| {
                if now.is_some_and(|new| new.contains(&format!("'{}'", c.label))) {
                    return Some((0, c.label));
                }
                let far = distance(&token.text.to_lowercase(), &c.label.to_lowercase());
                (far <= (end - start + 1) / 3).then_some((far + 1, c.label))
            })
            .collect();
        // One that is in a module or of a type now is no completion here.
        if let Some(new) = now.and_then(quoted).filter(|new| new.contains("::")) {
            near.push((0, new.to_owned()));
        }
        near.sort_by_key(|(far, _)| *far);
        let write = |text: String| {
            let title = format!("Write '{text}'");
            (title, vec![Edit { start, end, text }])
        };
        near.into_iter().map(|(_, label)| write(label)).collect()
    }

    /// The expression that a problem is about, and what the checker knows.
    fn expression(&self, problem: &Problem) -> Option<(&Checked, &Expr)> {
        let checked = self.checked.as_ref()?;
        let found = walk(Node::Program(&checked.program)).find_map(|node| match node {
            Node::Expr(e) if (e.span.start, e.span.end) == (problem.start, problem.end) => Some(e),
            _ => None,
        });
        Some((checked, found?))
    }

    fn missing_fields(&self, problem: &Problem) -> Option<Candidate> {
        let (checked, e) = self.expression(problem)?;
        let ExprKind::Struct { name, fields, .. } = &e.kind else {
            return None;
        };
        let info = checked.analysis.structs.get(name)?;
        let missing = info.fields.iter().filter(|(n, _)| {
            !info.defaults.contains_key(*n) && !fields.iter().any(|f| f.name == **n)
        });
        let items: Vec<String> = missing
            .map(|(name, t)| {
                let value = match t {
                    Type::Number => "0",
                    Type::Bool => "false",
                    _ => "null",
                };
                format!("{name}: {value}")
            })
            .collect();
        let edit = self.listed(problem, &items)?;
        Some(("Add the missing fields".to_owned(), vec![edit]))
    }

    fn missing_arms(&self, problem: &Problem, patterns: &str) -> Option<Candidate> {
        let items: Vec<String> = patterns
            .split(", ")
            .map(|p| format!("{p} => {{}}"))
            .collect();
        let edit = self.listed(problem, &items)?;
        Some(("Add the missing arms".to_owned(), vec![edit]))
    }

    /// Adds `items` at the end of the list in the braces that end a problem's
    /// place: each on a line of its own if the list is on several.
    fn listed(&self, problem: &Problem, items: &[String]) -> Option<Edit> {
        let after = self.tokens.partition_point(|t| t.span.start < problem.end);
        let close = self.tokens[..after].last()?;
        let last = self.tokens[..after - 1].last()?;
        if close.kind != TokenKind::RBrace {
            return None;
        }
        let separator = if matches!(last.kind, TokenKind::Comma | TokenKind::LBrace) {
            ""
        } else {
            ","
        };
        let end = last.span.end;
        if last.span.line == close.span.line {
            let space = if close.span.start == end { " " } else { "" };
            return Some(Edit::insert(
                end,
                format!("{separator} {}{space}", items.join(", ")),
            ));
        }
        let chars = self.lines.chars();
        let line = chars[..close.span.start].iter().rposition(|&c| c == '\n')? + 1;
        let blank = chars[line..].iter().take_while(|c| matches!(c, ' ' | '\t'));
        let mut indent: String = blank.collect();
        indent += if indent.starts_with('\t') {
            "\t"
        } else {
            "    "
        };
        let lines: String = items.iter().map(|i| format!("{indent}{i},\n")).collect();
        if separator.is_empty() {
            return Some(Edit::insert(line, lines));
        }
        // A comment may follow the last one.
        let rest = self.text(end, line);
        Some(Edit {
            start: end,
            end: line,
            text: format!("{separator}{rest}{lines}"),
        })
    }

    /// An `import` of the module that the name at the problem starts with, if there
    /// is one.
    fn missing_import(&self, problem: &Problem) -> Option<Candidate> {
        let first = self
            .tokens
            .iter()
            .position(|t| t.span.start == problem.start)?;
        let name = &self.tokens[first];
        if name.kind != TokenKind::Ident || self.tokens[first + 1].kind != TokenKind::ColonColon {
            return None;
        }
        let mut imports = written_imports(&self.tokens).into_iter();
        if imports.any(|(_, own)| own == name.text) || !self.can_import(&name.text) {
            return None;
        }
        let edit = Edit::insert(self.import_place(), format!("import {};\n", name.text));
        Some((format!("Import '{}'", name.text), vec![edit]))
    }

    /// Where an import goes: before the first there is, or else before the first
    /// declaration or statement and the comment above it.
    fn import_place(&self) -> usize {
        let chars = self.lines.chars();
        let line_start = |at: usize| {
            let newline = chars[..at].iter().rposition(|&c| c == '\n');
            newline.map_or(0, |n| n + 1)
        };
        let import = self.tokens.iter().find(|t| t.kind == TokenKind::Import);
        if let Some(import) = import {
            return line_start(import.span.start);
        }
        // The processors that the program is for stay at the top (GRAMMAR.md D30).
        let mut first = 0;
        if starts_declaring(&self.tokens, 0) && *self.tokens[0].text == *"processors" {
            let mut rest = self.tokens.iter();
            let close = rest.position(|t| matches!(t.kind, TokenKind::RBrace | TokenKind::Eof));
            first = close.map_or(0, |n| (n + 1).min(self.tokens.len() - 1));
        }
        let mut place = line_start(self.tokens[first].span.start);
        while place > 0 {
            let above = line_start(place - 1);
            if !self.text(above, place).trim_start().starts_with("//") {
                break;
            }
            place = above;
        }
        place
    }
}

fn insert(title: &str, at: usize, text: &str) -> Candidate {
    (title.to_owned(), vec![Edit::insert(at, text)])
}

/// The name that nothing has, if a message is about one.
fn unknown(message: &str) -> Option<&str> {
    ["unknown ", " has no "].into_iter().find_map(|what| {
        let (_, rest) = message.split_once(what)?;
        quoted(rest.split_once(" '")?.1)
    })
}

/// What comes before the next quote.
fn quoted(text: &str) -> Option<&str> {
    text.split_once('\'').map(|(inside, _)| inside)
}

/// How many characters to add, drop, change or swap with the next to get from `a`
/// to `b`.
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut before: Vec<usize> = Vec::new();
    let mut last: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut row = vec![i];
        for j in 1..=b.len() {
            let changed = last[j - 1] + usize::from(a[i - 1] != b[j - 1]);
            let mut best = changed.min(last[j] + 1).min(row[j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(before[j - 2] + 1);
            }
            row.push(best);
        }
        before = std::mem::replace(&mut last, row);
    }
    last[b.len()]
}
