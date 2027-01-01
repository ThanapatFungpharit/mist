//! The guide: its programs compile and do what it says, its links lead somewhere,
//! and nothing that the compiler has is left out of the docs.
//!
//! A `mist` code block is a whole program, which must compile. The block right after
//! it may say what comes of it:
//!
//! - `output`: what one run prints, up to spaces at its end;
//! - `mlog`: the MLOG, line for line;
//! - `errors`: the program is wrong, and this is what `mist` reports.
//!
//! A block that starts with `mist shapes.mist` is a module, which the programs after
//! it in the same file can import.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use mist::semantics::catalog::{
    BUILTIN_ENUMS, BUILTIN_STRUCTS, MATH_FUNCTIONS, OPERATIONS, PROPERTIES,
};
use mist::semantics::types::BUILTIN_TYPES;
use mist::source::{File, Level, Renderer, Sources};
use mist::{CompileError, Options, compile_files};
use mist_vm::{Emulator, check};
use rayon::prelude::*;

use crate::docs;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &str) -> String {
    let path = root().join(path);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The Markdown files of a folder.
fn markdown(folder: &str) -> Vec<String> {
    let entries = std::fs::read_dir(root().join(folder)).expect("a folder");
    let names = entries.map(|e| e.unwrap().file_name().into_string().unwrap());
    let mut found: Vec<String> = names
        .filter(|name| name.ends_with(".md"))
        .map(|name| format!("{folder}/{name}"))
        .collect();
    found.sort();
    found
}

/// The files whose `mist` blocks are whole programs.
fn guides() -> Vec<String> {
    let mut files = markdown("docs/guide");
    files.push("README.md".into());
    files
}

struct Block {
    /// What follows the fence, such as `mist shapes.mist`.
    info: String,
    line: usize,
    text: String,
}

fn code_blocks(text: &str) -> Vec<Block> {
    let mut found: Vec<Block> = Vec::new();
    let mut is_open = false;
    for (i, line) in text.lines().enumerate() {
        if let Some(info) = line.trim_start().strip_prefix("```") {
            is_open = !is_open;
            if is_open {
                found.push(Block {
                    info: info.trim().to_owned(),
                    line: i + 1,
                    text: String::new(),
                });
            }
        } else if is_open {
            let block = found.last_mut().expect("an open block");
            block.text.push_str(line);
            block.text.push('\n');
        }
    }
    assert!(!is_open, "a code block isn't closed");
    found
}

/// What `mist` writes to stderr for a program that is wrong.
fn reported(sources: &Sources, error: &CompileError) -> String {
    let errors = match error {
        CompileError::Syntax(errors) | CompileError::Source(errors) => errors,
        other => return format!("error: {other}\n"),
    };
    let rendered = errors.iter().map(|e| {
        let file = sources.of(e.span);
        let text = Renderer::new(&file.text, &file.path, false);
        text.render(Level::Error, &e.message, e.span)
    });
    rendered.collect::<Vec<_>>().join("\n")
}

/// Checks one program of `file` against the block after it, if that says something
/// about it. Gives what is wrong.
fn problem(modules: &[(String, String)], program: &Block, after: Option<&Block>) -> Option<String> {
    let modules = modules.to_vec();
    let mut sources = Sources::with(File::new("main.mist", &program.text), move |name| {
        let path = format!("{name}.mist");
        let module = modules.iter().rfind(|(own, _)| *own == path);
        let (_, text) = module.ok_or_else(|| format!("no module '{name}'"))?;
        Ok(File::new(path, text))
    });
    let compiled = compile_files(&mut sources, &Options::default());
    let said = after.map_or("", |b| b.info.as_str());
    let compiled = match (compiled, said) {
        (Err(e), "errors") => {
            let actual = reported(&sources, &e);
            // The last line counts the errors.
            let expected = after.unwrap().text.split("error: aborting").next();
            let is_same = actual.trim() == expected.unwrap().trim();
            return (!is_same).then(|| format!("it reports\n{actual}"));
        }
        (Err(e), _) => return Some(format!("it doesn't compile:\n{}", reported(&sources, &e))),
        (Ok(_), "errors") => return Some("it compiles".into()),
        (Ok(compiled), _) => compiled,
    };
    let output = &compiled.output;
    let (actual, what) = match said {
        "mlog" => (output.text.clone(), "it compiles to"),
        "output" => {
            let options = check::options(&compiled.program, output);
            let run = Emulator::new(&output.text, options)
                .unwrap()
                .run(300_000, 1);
            (run.unwrap().printed.concat(), "it prints")
        }
        _ => return None,
    };
    let is_same = actual.trim_end() == after.unwrap().text.trim_end();
    (!is_same).then(|| format!("{what}\n{actual}"))
}

#[test]
fn programs_of_the_guide_do_what_it_says() {
    let failed: Vec<String> = guides()
        .par_iter()
        .flat_map_iter(|path| {
            let blocks = code_blocks(&read(path));
            let mut modules = Vec::new();
            let mut failed = Vec::new();
            for (i, block) in blocks.iter().enumerate() {
                if let Some(name) = block.info.strip_prefix("mist ") {
                    modules.push((name.to_owned(), block.text.clone()));
                } else if block.info == "mist"
                    && let Some(problem) = problem(&modules, block, blocks.get(i + 1))
                {
                    failed.push(format!("{path}:{}: {problem}", block.line));
                }
            }
            failed
        })
        .collect();
    assert!(failed.is_empty(), "{}", failed.join("\n\n"));
}

/// The anchor that GitHub gives a heading.
fn anchor(heading: &str) -> String {
    let text = heading.to_lowercase();
    let kept = text.chars().filter_map(|c| match c {
        ' ' => Some('-'),
        '-' | '_' => Some(c),
        c => c.is_alphanumeric().then_some(c),
    });
    kept.collect()
}

/// The text without its code blocks and code spans.
fn prose(text: &str) -> String {
    let mut is_code = false;
    let mut kept = String::new();
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            is_code = !is_code;
        } else if !is_code {
            let outside = line.split('`').step_by(2);
            kept.push_str(&outside.collect::<Vec<_>>().join("`"));
            kept.push('\n');
        }
    }
    kept
}

fn anchors(text: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut is_code = false;
    for line in text.lines() {
        is_code ^= line.starts_with("```");
        if is_code || !line.starts_with('#') {
            continue;
        }
        let name = anchor(line.trim_start_matches('#').trim());
        let mut unique = name.clone();
        let mut n = 0;
        while !found.insert(unique) {
            n += 1;
            unique = format!("{name}-{n}");
        }
    }
    found
}

/// The path without `.` and `..`.
fn plain(path: &Path) -> PathBuf {
    let mut parts = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts
}

#[test]
fn links_of_the_docs_lead_somewhere() {
    let mut files = guides();
    files.extend(markdown("docs"));
    files.extend(markdown("research"));
    let others = [
        "CONTRIBUTING.md",
        "CHANGELOG.md",
        "CLAUDE.md",
        "examples/README.md",
    ];
    files.extend(others.map(String::from));
    let mut broken = Vec::new();
    for path in &files {
        let text = read(path);
        let prose = prose(&text);
        for link in prose.split("](").skip(1) {
            let link = link.split(')').next().unwrap();
            if link.contains("://") {
                continue;
            }
            let (target, wanted) = link.split_once('#').unwrap_or((link, ""));
            let target = if target.is_empty() {
                PathBuf::from(path)
            } else {
                plain(&Path::new(path).parent().unwrap().join(target))
            };
            let is_found = root().join(&target).exists()
                && (wanted.is_empty() || anchors(&read(target.to_str().unwrap())).contains(wanted));
            if !is_found {
                broken.push(format!("{path}: {link}"));
            }
        }
    }
    assert!(broken.is_empty(), "{broken:#?}");
}

/// Every page of the guide and every spec is in the index.
#[test]
fn the_index_has_every_page() {
    let index = docs::read("README.md");
    let mut files = markdown("docs/guide");
    files.extend(markdown("docs"));
    let missing: Vec<_> = (files.iter())
        .map(|path| path.strip_prefix("docs/").unwrap())
        .filter(|path| *path != "README.md" && !index.contains(&format!("]({path})")))
        .collect();
    assert!(missing.is_empty(), "{missing:?}");
}

/// Whether `text` has a name in code, as a word of its own.
fn has_word(text: &str, word: &str) -> bool {
    let is_part = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    text.match_indices(word).any(|(at, _)| {
        !text[..at].ends_with(is_part) && !text[at + word.len()..].starts_with(is_part)
    })
}

#[test]
fn the_reference_names_everything_built_in() {
    let game = docs::read("MINDUSTRY.md");
    let language = docs::read("SEMANTICS.md");
    let mut missing = Vec::new();
    for op in OPERATIONS.iter() {
        // What blocks and loops compile to are no names of the language.
        let is_hidden = ["ubind", "found_unit", "found_building"].contains(&op.name);
        if !is_hidden && !has_word(&game, op.method()) {
            missing.push(op.name.to_owned());
        }
    }
    for (name, _) in PROPERTIES {
        if !game.contains(&format!("`@{name}`")) {
            missing.push(format!("@{name}"));
        }
    }
    for (name, _) in BUILTIN_STRUCTS {
        if !has_word(&game, name) {
            missing.push(name.to_owned());
        }
    }
    for (name, variants) in BUILTIN_ENUMS.iter() {
        for part in [name].into_iter().chain(variants) {
            if !game.contains(&format!("`{part}`")) {
                missing.push(format!("{name}::{part}"));
            }
        }
    }
    for (name, _) in MATH_FUNCTIONS {
        if !has_word(&language, name) {
            missing.push(name.to_owned());
        }
    }
    for t in &BUILTIN_TYPES {
        if !language.contains(&format!("`{t}`")) {
            missing.push(t.to_string());
        }
    }
    let library = [
        ("Vec", include_str!("../../src/syntax/vec.mist")),
        ("Map", include_str!("../../src/syntax/map.mist")),
        ("Array", include_str!("../../src/syntax/array.mist")),
        ("number", include_str!("../../src/syntax/number.mist")),
        ("Option", include_str!("../../src/syntax/option.mist")),
        ("Result", include_str!("../../src/syntax/result.mist")),
        ("Range", include_str!("../../src/syntax/range.mist")),
    ];
    for (of, library) in library {
        let functions = library.match_indices("func ");
        for (_, rest) in functions.map(|(at, f)| library.split_at(at + f.len())) {
            let name = rest.split(['(', '<']).next().unwrap();
            if !has_word(&language, name) {
                missing.push(format!("{of}::{name}"));
            }
        }
    }
    assert!(missing.is_empty(), "{missing:#?}");
}
