//! The content table: the names `lookup` + `sensor @name` give for each index
//! of a category, in the target game, v8 (STORAGE.md M5, DOCS §5.5).

use std::sync::LazyLock;

use indexmap::IndexMap;

use crate::intern::Name;

/// The content names of each `lookup` category, in order.
pub type Content = IndexMap<Name, Vec<Name>>;

/// Each category's name in brackets, then its content.
const TABLE: &str = include_str!("../content/v8.txt");

/// The content table, as read in game (STORAGE.md §8.1).
pub fn load() -> Content {
    let mut content = Content::new();
    for line in TABLE.lines() {
        if line.is_empty() || line.starts_with('#') {
        } else if let Some(category) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            content.insert(Name::new(category), Vec::new());
        } else {
            let (_, names) = content.last_mut().expect("a category first");
            names.push(Name::new(line));
        }
    }
    content
}

/// The content table, for what is known of content before storage selection.
pub static CONTENT: LazyLock<Content> = LazyLock::new(load);

/// Whether the game has a built-in variable for the content `name`. A retired
/// block is still found by `lookup`, but `@command-center` reads `null`.
pub fn has_constant(name: &str) -> bool {
    name != "command-center"
}

/// The `lookup` categories, the largest first.
pub fn categories() -> Vec<Name> {
    let mut found: Vec<Name> = CONTENT.keys().copied().collect();
    found.sort_by_key(|c| std::cmp::Reverse(CONTENT[c].len()));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table() {
        let content = load();
        let of = |category| &content[&Name::new(category)];
        assert_eq!(of("item")[..3], ["copper", "lead", "metaglass"]);
        assert_eq!(of("liquid")[..3], ["water", "slag", "oil"]);
        let sizes: Vec<(&str, usize)> = (content.iter())
            .map(|(c, names)| (c.as_str(), names.len()))
            .collect();
        assert_eq!(
            sizes,
            [("item", 20), ("liquid", 11), ("block", 262), ("unit", 56)]
        );
        assert_eq!(of("unit")[21], "poly");
        assert_eq!(of("block")[261], "target-dummy");
    }
}
