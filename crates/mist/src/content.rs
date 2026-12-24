//! Content tables: the names `lookup` + `sensor @name` give for each index of
//! a category, per game version (STORAGE.md M5, DOCS §5.5).

use indexmap::IndexMap;

use crate::intern::Name;

pub const DEFAULT_VERSION: &str = "v8";

/// The content names of each `lookup` category, in order.
pub type Content = IndexMap<Name, Vec<Name>>;

/// The tables, in `content/`: `confirmed` if it is, then each category's name
/// in brackets and its content.
const VERSIONS: [(&str, &str); 2] = [
    ("146", include_str!("../content/146.txt")),
    (DEFAULT_VERSION, include_str!("../content/v8.txt")),
];

pub struct ContentTable {
    pub version: &'static str,
    pub categories: Content,
    /// Whether the order and names were checked in game (STORAGE.md §8.1).
    pub is_confirmed: bool,
}

/// The game versions with a table.
pub fn versions() -> impl Iterator<Item = &'static str> {
    VERSIONS.iter().map(|(version, _)| *version)
}

/// The content table of a game version, or why there is none.
pub fn load(version: &str) -> Result<ContentTable, String> {
    let Some((version, text)) = VERSIONS.iter().find(|(v, _)| *v == version) else {
        let known: Vec<&str> = versions().collect();
        return Err(format!(
            "no content table for game version '{version}'; known: {}",
            known.join(", ")
        ));
    };
    let mut table = ContentTable {
        version,
        categories: Content::new(),
        is_confirmed: false,
    };
    for line in text.lines() {
        if line.is_empty() || line.starts_with('#') {
        } else if line == "confirmed" {
            table.is_confirmed = true;
        } else if let Some(category) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            table.categories.insert(Name::new(category), Vec::new());
        } else {
            let (_, names) = table.categories.last_mut().expect("a category first");
            names.push(Name::new(line));
        }
    }
    Ok(table)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tables() {
        let table = load(DEFAULT_VERSION).unwrap();
        assert!(table.is_confirmed); // read in game (STORAGE.md §8.1)
        let of = |category| &table.categories[&Name::new(category)];
        assert_eq!(of("item")[..3], ["copper", "lead", "metaglass"]);
        assert_eq!(of("liquid")[..3], ["water", "slag", "oil"]);
        let sizes: Vec<(&str, usize)> = (table.categories.iter())
            .map(|(c, names)| (c.as_str(), names.len()))
            .collect();
        assert_eq!(
            sizes,
            [("item", 20), ("liquid", 11), ("block", 262), ("unit", 56)]
        );
        assert_eq!(of("unit")[21], "poly");
        assert_eq!(of("block")[261], "target-dummy");
        assert!(!load("146").unwrap().is_confirmed);
        assert_eq!(
            load("v9").err().unwrap(),
            "no content table for game version 'v9'; known: 146, v8"
        );
    }
}
