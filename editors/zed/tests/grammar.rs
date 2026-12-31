//! The Tree-sitter grammar against the compiler's own parser.
//!
//! The samples are the repository's programs, the examples in its documents and
//! the texts in the compiler's tests. Each one that the compiler parses must parse
//! here too, with the same extent for every operator, call, loop and so on. The
//! grammar accepts more on purpose, so what the compiler rejects isn't compared.
//!
//! It needs the `tree-sitter` command, as a change to the grammar does.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use mist::semantics::types::BUILTIN_TYPES;
use mist::syntax::ast::{
    BinaryOp, Expr, ExprKind, ItemKind, MatchForm, Stmt, StmtKind, Target, TypeKind,
};
use mist::syntax::parse_written;
use mist::syntax::walk::{walk, Node};

/// How often a kind of node has an extent.
type Nodes = BTreeMap<(&'static str, usize, usize), usize>;

/// The compiler's kind for a node of the grammar. Those that aren't compared
/// have none.
const KINDS: &[(&str, &str)] = &[
    ("binary_expression", "binary"),
    ("range_expression", "range"),
    ("unary_expression", "unary"),
    ("call_expression", "call"),
    ("index_expression", "index"),
    ("field_expression", "field"),
    ("closure_expression", "closure"),
    ("tuple_expression", "tuple"),
    ("array_literal", "array"),
    ("struct_literal", "struct"),
    ("if_expression", "if"),
    ("match_expression", "match"),
    ("while_expression", "while"),
    ("for_expression", "for"),
    ("repeat_expression", "repeat"),
    ("loop_expression", "loop"),
    ("ubind_expression", "ubind"),
    ("draw_expression", "draw"),
    ("function_declaration", "func"),
    ("function_signature", "func"),
    ("generic_type", "generic"),
    ("reference_type", "reference"),
    ("tuple_type", "tuple type"),
    ("function_type", "func type"),
];

fn kind(node: Node<'_>) -> Option<&'static str> {
    Some(match node {
        Node::Expr(e) => match &e.kind {
            ExprKind::Binary { op, .. } => match op {
                BinaryOp::Range | BinaryOp::RangeInclusive => "range",
                _ => "binary",
            },
            ExprKind::Unary { .. } => "unary",
            ExprKind::Call { .. } => "call",
            ExprKind::Index { .. } | ExprKind::Slice { .. } => "index",
            ExprKind::Field { .. } => "field",
            ExprKind::Closure(_) => "closure",
            ExprKind::Tuple(_) => "tuple",
            ExprKind::Array(_) | ExprKind::ArrayRepeat { .. } => "array",
            ExprKind::Struct { .. } => "struct",
            ExprKind::If(_) => "if",
            // The compiler reads `if let` and `while let` as a `match` (GRAMMAR.md D34).
            ExprKind::Match { form, .. } => match form {
                MatchForm::Match => "match",
                MatchForm::IfLet(_) => "if",
                MatchForm::WhileLet => return None,
            },
            ExprKind::While { .. } => "while",
            ExprKind::For(_) => "for",
            ExprKind::Repeat { .. } => "repeat",
            ExprKind::Loop { .. } => "loop",
            ExprKind::Bind(_) => "ubind",
            ExprKind::Draw(_) => "draw",
            _ => return None,
        },
        Node::Item(item) if matches!(item.kind, ItemKind::Function(_)) => "func",
        Node::Type(t) => match &t.kind {
            TypeKind::Named { args, .. } if !args.is_empty() => "generic",
            TypeKind::Ref { .. } => "reference",
            TypeKind::Tuple(_) => "tuple type",
            TypeKind::Function { .. } => "func type",
            _ => return None,
        },
        _ => return None,
    })
}

/// Without what the compiler's spans leave out at the ends of a node: the
/// parentheses around an operand, its `unsafe`, and a `>` that was half of `>>`.
fn trimmed(source: &[char], mut start: usize, mut end: usize) -> (usize, usize) {
    let skipped = |c: char| "() \t\r\n".contains(c);
    loop {
        if start < end && skipped(source[start]) {
            start += 1;
        } else if source[start..end].starts_with(&['u', 'n', 's', 'a', 'f', 'e', ' ']) {
            start += "unsafe ".len();
        } else {
            break;
        }
    }
    while end > start && (skipped(source[end - 1]) || source[end - 1] == '>') {
        end -= 1;
    }
    (start, end)
}

/// The places in `(a, b) = …`, which are a tuple to the grammar as well.
fn places(chars: &[char], stmt: &Stmt) -> Vec<(usize, usize)> {
    let StmtKind::AssignParts { targets, value } = &stmt.kind else {
        return Vec::new();
    };
    let start = stmt.span.start;
    let equals = chars[start..value.span.start]
        .iter()
        .rposition(|&c| c == '=');
    let mut spans = vec![(start, start + equals.unwrap())];
    let mut open: Vec<&Target> = targets.iter().collect();
    while let Some(target) = open.pop() {
        if let Target::Parts(span, parts) = target {
            spans.push((span.start, span.end));
            open.extend(parts);
        }
    }
    spans
}

fn compiler_nodes(source: &str) -> Option<Nodes> {
    let program = parse_written(source).ok()?;
    let chars: Vec<char> = source.chars().collect();
    let mut found = Nodes::new();
    for node in walk(Node::Program(&program)) {
        // `self` has a type that isn't written.
        if matches!(node, Node::Type(_)) {
            let span = node.span();
            let text: String = chars[span.start..span.end].iter().collect();
            if text.ends_with("self") {
                continue;
            }
        }
        if let Node::Stmt(stmt) = node {
            for (start, end) in places(&chars, stmt) {
                let (start, end) = trimmed(&chars, start, end);
                *found.entry(("tuple", start, end)).or_default() += 1;
            }
        }
        // The range between the brackets has no node of its own.
        if let Node::Expr(Expr {
            kind:
                ExprKind::Slice {
                    ends: [Some(start), Some(end)],
                    ..
                },
            ..
        }) = node
        {
            let (start, end) = trimmed(&chars, start.span.start, end.span.end);
            *found.entry(("range", start, end)).or_default() += 1;
        }
        if let Some(kind) = kind(node) {
            let (start, end) = trimmed(&chars, node.span().start, node.span().end);
            *found.entry((kind, start, end)).or_default() += 1;
        }
    }
    Some(found)
}

/// Reads `(kind [row, column] - [row, column]`, with columns in bytes.
fn grammar_nodes(source: &str, tree: &str) -> Nodes {
    let chars: Vec<char> = source.chars().collect();
    let lines: Vec<&str> = source.split('\n').collect();
    let mut starts = vec![0];
    for line in &lines {
        starts.push(starts[starts.len() - 1] + line.chars().count() + 1);
    }
    let mut found = Nodes::new();
    for text in tree.split('(').skip(1) {
        let Some((name, place)) = text.split_once(' ') else {
            continue;
        };
        let Some(&(_, kind)) = KINDS.iter().find(|(n, _)| *n == name) else {
            continue;
        };
        let numbers: Vec<usize> = place
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|n| n.parse().ok())
            .collect();
        let offset = |row: usize, column: usize| starts[row] + lines[row][..column].chars().count();
        let start = offset(numbers[0], numbers[1]);
        let end = offset(numbers[2], numbers[3]);
        let (start, end) = trimmed(&chars, start, end);
        *found.entry((kind, start, end)).or_default() += 1;
    }
    found
}

fn files(folder: &Path, extension: &str, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(&path, extension, found);
        } else if path.extension().is_some_and(|e| e == extension) {
            found.push(path);
        }
    }
}

/// The blocks of a document that start with ```` ```mist ````.
fn examples(document: &str) -> Vec<String> {
    let mut blocks = document.split("```mist\n");
    blocks.next();
    blocks
        .map(|b| b.split("```").next().unwrap().to_owned())
        .collect()
}

/// The string literals of Rust source, near enough: what isn't one, or isn't
/// Mist, is only a sample that the compiler rejects.
fn literals(rust: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = rust;
    while let Some(at) = rest.find('"') {
        let hashes = rest[..at].len() - rest[..at].trim_end_matches('#').len();
        let raw = rest[..at - hashes].ends_with('r');
        rest = &rest[at + 1..];
        if raw {
            let close = format!("\"{}", "#".repeat(hashes));
            let Some(end) = rest.find(&close) else { break };
            found.push(rest[..end].to_owned());
            rest = &rest[end + close.len()..];
            continue;
        }
        let mut text = String::new();
        let mut chars = rest.char_indices();
        while let Some((at, c)) = chars.next() {
            match c {
                '"' => {
                    rest = &rest[at + 1..];
                    break;
                }
                '\\' => match chars.next() {
                    Some((_, 'n')) => text.push('\n'),
                    Some((_, 't')) => text.push('\t'),
                    Some((_, '\n')) => {
                        while chars.as_str().starts_with([' ', '\n']) {
                            chars.next();
                        }
                    }
                    Some((_, c)) => text.push(c),
                    None => return found,
                },
                c => text.push(c),
            }
        }
        found.push(text);
    }
    found
}

fn samples() -> BTreeSet<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let read = |folder: &str, extension: &str| -> Vec<String> {
        let mut found = Vec::new();
        files(&root.join(folder), extension, &mut found);
        found
            .iter()
            .map(|p| fs::read_to_string(p).unwrap())
            .collect()
    };
    let mut found = BTreeSet::new();
    for folder in ["examples", "bench", "research", "crates"] {
        found.extend(read(folder, "mist"));
    }
    for document in read("docs", "md") {
        found.extend(examples(&document));
    }
    for source in read("crates", "rs") {
        found.extend(literals(&source));
    }
    found.retain(|s| !s.contains('\0') && !s.trim().is_empty());
    found
}

#[test]
fn trees_agree_with_the_compiler() {
    let accepted: Vec<(String, Nodes)> = samples()
        .into_iter()
        .filter_map(|s| compiler_nodes(&s).map(|nodes| (s, nodes)))
        .collect();
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("samples");
    fs::create_dir_all(&folder).unwrap();
    let mut paths = String::new();
    for (i, (source, _)) in accepted.iter().enumerate() {
        let path = folder.join(format!("{i:05}.mist"));
        fs::write(&path, source).unwrap();
        paths += &format!("{}\n", path.display());
    }
    let list = folder.join("paths");
    fs::write(&list, paths).unwrap();
    let output = Command::new("tree-sitter")
        .args(["parse", "--paths"])
        .arg(&list)
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("tree-sitter-mist"))
        .output()
        .expect("the `tree-sitter` command, from `cargo install tree-sitter-cli`");
    let output = String::from_utf8(output.stdout).unwrap();
    let mut trees: Vec<String> = Vec::new();
    for line in output.lines() {
        if line.starts_with("(source_file") || line.starts_with("(ERROR") {
            trees.push(String::new());
        }
        if let Some(tree) = trees.last_mut() {
            *tree += line;
        }
    }
    assert_eq!(trees.len(), accepted.len(), "one tree for each sample");

    let mut failures = Vec::new();
    let mut compared = 0;
    for ((source, expected), tree) in accepted.iter().zip(&trees) {
        compared += expected.values().sum::<usize>();
        if tree.contains("(ERROR") || tree.contains("(MISSING") {
            let at = tree.find("(ERROR").or(tree.find("(MISSING")).unwrap();
            let error: String = tree[at..].chars().take(60).collect();
            failures.push(format!("doesn't parse: {error}\n{source}"));
            continue;
        }
        let found = grammar_nodes(source, tree);
        if found != *expected {
            let chars: Vec<char> = source.chars().collect();
            let only = |a: &Nodes, b: &Nodes| -> Vec<String> {
                a.iter()
                    .filter(|(key, count)| b.get(key) != Some(count))
                    .map(|((kind, s, e), _)| {
                        format!("{kind} {:?}", chars[*s..*e].iter().collect::<String>())
                    })
                    .take(4)
                    .collect()
            };
            failures.push(format!(
                "only the compiler: {:?}\nonly the grammar: {:?}",
                only(expected, &found),
                only(&found, expected)
            ));
        }
    }
    println!("{} programs, {compared} nodes", accepted.len());
    let shown = failures.iter().take(12).cloned().collect::<Vec<_>>();
    assert!(
        failures.is_empty(),
        "{} of {} differ\n\n{}",
        failures.len(),
        accepted.len(),
        shown.join("\n\n")
    );
    assert!(accepted.len() > 1000, "too few samples: {}", accepted.len());
}

/// Each word that the grammar has as a token of its own.
#[test]
fn keywords_are_colored() {
    let queries = include_str!("../languages/mist/highlights.scm");
    let nodes = include_str!("../tree-sitter-mist/src/node-types.json");
    let words: BTreeSet<&str> = nodes
        .split("\"type\": \"")
        .skip(1)
        .filter_map(|rest| rest.split_once("\",\n"))
        .filter(|(_, rest)| rest.trim_start().starts_with("\"named\": false"))
        .map(|(word, _)| word)
        .filter(|word| word.chars().all(|c| c.is_ascii_lowercase()))
        // The nodes of these are colored whole.
        .filter(|word| !["true", "false", "null", "self"].contains(word))
        .collect();
    assert!(
        words.contains("overload") && words.contains("func"),
        "{words:?}"
    );
    let missing: Vec<&&str> = words
        .iter()
        .filter(|word| !queries.contains(&format!("\"{word}\"")))
        .collect();
    assert!(missing.is_empty(), "not in highlights.scm: {missing:?}");
}

#[test]
fn built_in_types_are_colored() {
    let queries = include_str!("../languages/mist/highlights.scm");
    let list = queries.split("#any-of? @type.builtin").nth(1).unwrap();
    let list = list.split("))").next().unwrap();
    let missing: Vec<String> = BUILTIN_TYPES
        .iter()
        .map(|t| format!("{:?}", t.to_string()))
        .filter(|name| !list.contains(name))
        .collect();
    assert!(missing.is_empty(), "not in highlights.scm: {missing:?}");
}
