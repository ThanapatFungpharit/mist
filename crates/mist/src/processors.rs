//! Processor kinds, their speeds, and a program's allocation of processors
//! (CALLS.md C7, C8; DOCS §6.1).
//!
//! `processors { main: hyper, processor1: logic }` says which processors the
//! program may use (GRAMMAR.md D30). The entry program runs on the main one; the
//! others are helpers, linked to it as `processor<n>`.

use std::cmp::Reverse;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Micro,
    Logic,
    Hyper,
}

impl Kind {
    /// The kind that a program calls `name`.
    pub fn named(name: &str) -> Option<Kind> {
        match name {
            "micro" => Some(Kind::Micro),
            "logic" => Some(Kind::Logic),
            "hyper" => Some(Kind::Hyper),
            _ => None,
        }
    }

    /// Instructions it runs per tick (DOCS §6.1).
    pub fn ipt(self) -> u32 {
        match self {
            Kind::Micro => 2,
            Kind::Logic => 8,
            Kind::Hyper => 25,
        }
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Kind::Micro => "micro",
            Kind::Logic => "logic",
            Kind::Hyper => "hyper",
        })
    }
}

/// The most processors that `processors { logic: 4 }` may count.
pub const MOST: u32 = 32;

/// A helper processor: the name the entry processor links it under, and its
/// kind.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Helper {
    pub name: String,
    pub kind: Kind,
}

/// The processors that a program runs on (CALLS.md C8).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Allocation {
    /// The kind of the one that runs the entry program.
    pub main: Kind,
    /// The others, fastest first, then by number: which of two is as good for some
    /// work doesn't depend on the order they are declared in.
    pub helpers: Vec<Helper>,
}

impl Allocation {
    /// Each helper by its number, as in `processor2`, and its kind.
    pub fn new(main: Kind, mut helpers: Vec<(u64, Kind)>) -> Allocation {
        helpers.sort_unstable_by_key(|&(n, kind)| (Reverse(kind.ipt()), n));
        let helper = |(n, kind)| Helper {
            name: format!("processor{n}"),
            kind,
        };
        Allocation {
            main,
            helpers: helpers.into_iter().map(helper).collect(),
        }
    }

    /// `count` processors of one kind, 1 at least, the main one included. The game
    /// names a linked processor `processor<n>`, with the lowest free `n`, so helpers
    /// are numbered after `linked`, the last that the program links itself
    /// (MINDUSTRY.md W1).
    pub fn of_kind(kind: Kind, count: u32, linked: u64) -> Allocation {
        let helpers = (1..u64::from(count)).map(|n| (linked + n, kind));
        Allocation::new(kind, helpers.collect())
    }

    /// Some of each kind, the main one of the fastest, unless there are none.
    pub fn of_counts(counts: &[(Kind, u32)], linked: u64) -> Option<Allocation> {
        let mut kinds: Vec<Kind> = (counts.iter())
            .flat_map(|&(kind, count)| std::iter::repeat_n(kind, count as usize))
            .collect();
        kinds.sort_by_key(|kind| Reverse(kind.ipt()));
        let (main, helpers) = kinds.split_first()?;
        let helpers = (linked + 1..).zip(helpers.iter().copied());
        Some(Allocation::new(*main, helpers.collect()))
    }

    /// As a program declares it (GRAMMAR.md D30).
    pub fn declaration(&self) -> String {
        if self.helpers.iter().all(|h| h.kind == self.main) {
            let count = self.helpers.len() + 1;
            return format!("processors {{ {}: {count} }}", self.main);
        }
        let helpers = self.helpers.iter();
        let helpers: String = helpers
            .map(|h| format!(", {}: {}", h.name, h.kind))
            .collect();
        format!("processors {{ main: {}{helpers} }}", self.main)
    }
}

/// The number of a linked processor: 2 for `processor2`. The game counts from 1.
pub fn number(block: &str) -> Option<u64> {
    let digits = block.strip_prefix("processor")?;
    let is_number = digits.bytes().all(|c| c.is_ascii_digit()) && !digits.starts_with('0');
    is_number.then(|| digits.parse().ok())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers_come_after_the_links() {
        let counts = [(Kind::Micro, 1), (Kind::Hyper, 0), (Kind::Logic, 2)];
        let allocation = Allocation::of_counts(&counts, 3).unwrap();
        assert_eq!(
            allocation.declaration(),
            "processors { main: logic, processor4: logic, processor5: micro }"
        );
        assert_eq!(Allocation::of_counts(&[(Kind::Logic, 0)], 0), None);
        let logic = Allocation::of_kind(Kind::Logic, 3, 3);
        assert_eq!(logic.declaration(), "processors { logic: 3 }");
        assert_eq!(logic.helpers[0].name, "processor4");
    }

    #[test]
    fn helpers_are_ordered_by_speed() {
        let helpers = vec![(1, Kind::Micro), (7, Kind::Logic), (2, Kind::Logic)];
        let allocation = Allocation::new(Kind::Micro, helpers);
        let names: Vec<&str> = (allocation.helpers.iter())
            .map(|h| h.name.as_str())
            .collect();
        assert_eq!(names, ["processor2", "processor7", "processor1"]);
    }

    #[test]
    fn a_linked_processor_has_a_number() {
        for (block, expected) in [
            ("processor2", Some(2)),
            ("processor10", Some(10)),
            ("processor", None),
            ("processor0", None),
            ("processor02", None),
            ("processorx", None),
            ("processor+1", None),
            ("message1", None),
        ] {
            assert_eq!(number(block), expected, "{block}");
        }
    }
}
