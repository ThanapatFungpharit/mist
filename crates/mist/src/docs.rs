//! What the docs say about a rule: the texts that errors refer to
//! ([`Rule`]), as they were when the compiler was built.

use crate::source::Rule;

/// Each file that errors refer to, with the letter of its decisions.
const FILES: [(&str, char, &str); 6] = [
    (
        "SEMANTICS.md",
        'S',
        include_str!("../../../docs/SEMANTICS.md"),
    ),
    ("GRAMMAR.md", 'D', include_str!("../../../docs/GRAMMAR.md")),
    (
        "MINDUSTRY.md",
        'W',
        include_str!("../../../docs/MINDUSTRY.md"),
    ),
    ("CALLS.md", 'C', include_str!("../../../docs/CALLS.md")),
    ("STORAGE.md", 'M', include_str!("../../../docs/STORAGE.md")),
    ("DOCS.md", '-', include_str!("../../../docs/DOCS.md")),
];

const FOLDER: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/blob/main/docs/");

/// A decision or a section of the docs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub file: &'static str,
    /// `S17`, or `§3.7`.
    pub name: String,
    /// What it says in a few words.
    pub title: String,
    /// Its Markdown.
    pub text: String,
    /// The heading it is under, or its own.
    heading: &'static str,
}

/// The entry a rule names: `S17`, or `SEMANTICS.md §3.7`. People may leave out
/// the capitals, the `.md` and the `§`.
pub fn find(rule: &str) -> Option<Entry> {
    let words: Vec<&str> = rule.split_whitespace().collect();
    match words[..] {
        [decision] => {
            let letter = decision.chars().next()?.to_ascii_uppercase();
            let &(file, _, text) = FILES.iter().find(|(_, l, _)| *l == letter)?;
            find_decision(file, text, &decision.to_uppercase())
        }
        [file, section] => {
            let wanted = file.to_uppercase();
            let wanted = wanted.trim_end_matches(".MD");
            let &(file, _, text) = FILES
                .iter()
                .find(|(f, _, _)| f.trim_end_matches(".md") == wanted)?;
            find_section(file, text, section.trim_start_matches('§'))
        }
        _ => None,
    }
}

impl Entry {
    /// One line that says where it is and what it is about.
    pub fn summary(&self) -> String {
        format!("{} {}: {}", self.file, self.name, self.title)
    }

    /// Where to read it on the web.
    pub fn link(&self) -> String {
        // GitHub's name for a heading.
        let anchor: String = (self.heading.to_lowercase().chars())
            .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
            .map(|c| if c == ' ' { '-' } else { c })
            .collect();
        format!("{FOLDER}{}#{anchor}", self.file)
    }
}

/// The text of a heading, without its `#`s, and how many it has.
fn heading(line: &str) -> Option<(usize, &str)> {
    let level = line.bytes().take_while(|b| *b == b'#').count();
    let text = line[level..].strip_prefix(' ')?;
    (level > 0).then_some((level, text))
}

/// Each line, and whether it is in a block of code.
fn lines(text: &'static str) -> impl Iterator<Item = (&'static str, bool)> {
    let mut in_code = false;
    text.lines().map(move |line| {
        let fence = line.trim_start().starts_with("```");
        let code = in_code || fence;
        in_code ^= fence;
        (line, code)
    })
}

/// `**Decision S17: title.** text`, as a paragraph or an item of a list, up to
/// the next one.
fn find_decision(file: &'static str, text: &'static str, name: &str) -> Option<Entry> {
    let start = format!("**Decision {name}:");
    let mut under = "";
    let mut found: Option<(String, bool)> = None;
    for (line, code) in lines(text) {
        let item = line.strip_prefix("- ");
        if let Some((_, is_item)) = found {
            let ends = heading(line).is_some()
                || line == "---"
                || line.starts_with("**Decision ")
                || (is_item && item.is_some());
            if ends && !code {
                break;
            }
        } else if let Some((_, h)) = heading(line).filter(|_| !code) {
            under = h;
        } else if item.unwrap_or(line).starts_with(&start) {
            found = Some((String::new(), item.is_some()));
        }
        if let Some((body, _)) = &mut found {
            let first = body.is_empty();
            *body += if first { item.unwrap_or(line) } else { line };
            body.push('\n');
        }
    }
    let text = found?.0.trim_end().to_owned() + "\n";
    let title = text[start.len()..].split_once("**")?.0;
    Some(Entry {
        file,
        name: name.to_owned(),
        title: title.trim().trim_end_matches(['.', ':']).to_owned(),
        text,
        heading: under,
    })
}

/// A section by its number, such as `3.7`, with those inside it.
fn find_section(file: &'static str, text: &'static str, number: &str) -> Option<Entry> {
    let mut found: Option<(usize, &str, String)> = None;
    for (line, code) in lines(text) {
        let here = heading(line).filter(|_| !code);
        match (&mut found, here) {
            (Some((level, ..)), Some((l, _))) if l <= *level => break,
            (Some((.., body)), _) => {
                *body += line;
                body.push('\n');
            }
            (None, Some((level, h))) => {
                let own = h.split_once(' ').map(|(n, _)| n.trim_end_matches('.'));
                if own == Some(number) {
                    found = Some((level, h, format!("{line}\n")));
                }
            }
            (None, None) => {}
        }
    }
    let (_, heading, text) = found?;
    Some(Entry {
        file,
        name: format!("§{number}"),
        title: heading.split_once(' ')?.1.to_owned(),
        text: text.trim_end_matches(['-', '\n']).to_owned() + "\n",
        heading,
    })
}

/// The entry of a rule that the compiler names.
pub fn entry(rule: Rule) -> Entry {
    find(rule).unwrap_or_else(|| unreachable!("the docs have no {rule}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_decision_ends_where_the_next_begins() {
        let s17 = find("s17").unwrap();
        assert_eq!(
            s17.summary(),
            "SEMANTICS.md S17: an iterated array can't change during the loop"
        );
        assert!(s17.text.starts_with("**Decision S17:"));
        assert!(s17.text.contains("\n- Places that don't overlap"));
        assert!(!s17.text.contains("## 4. Functions"));
        assert!(
            s17.link()
                .ends_with("/blob/main/docs/SEMANTICS.md#37-arrays")
        );
        // An item of a list, with its code.
        let d22 = find("D22").unwrap();
        assert_eq!(d22.title, "labels");
        assert!(d22.text.ends_with("```\n"), "{}", d22.text);
        let d10 = find("D10").unwrap();
        assert!(!d10.text.contains("D11"));
    }

    #[test]
    fn a_section_has_those_inside_it() {
        let calls = find("SEMANTICS.md §3.5").unwrap();
        assert_eq!(calls.summary(), "SEMANTICS.md §3.5: Calls");
        assert!(!calls.text.contains("3.6"));
        assert_eq!(find("semantics 3.5"), Some(calls));
        assert!(find("GRAMMAR.md §4").unwrap().text.contains("### 4.3"));
    }

    #[test]
    fn what_isnt_there() {
        for rule in [
            "",
            "S999",
            "S",
            "Q1",
            "SEMANTICS.md §99",
            "NONE.md §1",
            "a b c",
        ] {
            assert_eq!(find(rule), None, "{rule}");
        }
    }

    /// Every rule that the source names, in the files that make errors.
    #[test]
    fn the_docs_have_every_rule() {
        let mut files = Vec::new();
        let mut folders = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else if !path.ends_with("docs.rs") {
                    files.push(std::fs::read_to_string(path).unwrap());
                }
            }
        }
        let is_rule = |text: &str| {
            let decision = text.len() > 1
                && text.starts_with(['S', 'D', 'W', 'C', 'M'])
                && text[1..].bytes().all(|b| b.is_ascii_digit());
            decision || (text.contains(".md §") && !text.contains(['(', '\n']))
        };
        let mut count = 0;
        for rule in files
            .iter()
            .flat_map(|f| f.split('"'))
            .filter(|t| is_rule(t))
        {
            assert!(find(rule).is_some(), "{rule}");
            count += 1;
        }
        assert!(count > 100, "{count}");
    }
}
