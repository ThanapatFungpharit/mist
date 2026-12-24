//! The specs, whose examples are tests.

use std::path::Path;

pub fn read(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The code blocks of a language in a spec, and the line each starts on.
pub fn blocks(name: &str, language: &str) -> Vec<(usize, String)> {
    let text = read(name);
    let fence = format!("```{language}\n");
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(start) = text[at..].find(&fence) {
        let open = at + start;
        let body = open + fence.len();
        let end = body + text[body..].find("```").expect("a closed code block");
        let line = text[..open].matches('\n').count() + 1;
        found.push((line, text[body..end].to_owned()));
        at = end + 3;
    }
    found
}

/// The program of GRAMMAR.md §8.
pub fn grammar_example() -> String {
    let text = read("GRAMMAR.md");
    let (_, rest) = text
        .split_once("## 8. A complete example\n\n```mist\n")
        .expect("the example");
    rest.split_once("```")
        .expect("a closed code block")
        .0
        .to_owned()
}
