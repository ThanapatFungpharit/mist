//! Processor kinds, their speeds, and a program's allocation of processors
//! (CALLS.md C7, C8; DOCS §6.1).
//!
//! `#[parallel(micro = 1, logic = 1, hyper = 1)]` at the top of a file says
//! which processors the program may use. The entry program runs on one of the
//! fastest kind; the others are helpers, linked to it as `processor<n>`.

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Micro,
    Logic,
    Hyper,
}

impl Kind {
    pub const FASTEST_FIRST: [Kind; 3] = [Kind::Hyper, Kind::Logic, Kind::Micro];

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

/// A helper processor: the name the entry processor links it under, and its
/// kind.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Helper {
    pub name: String,
    pub kind: Kind,
}

/// How many processors of each kind the program may use, the one that runs
/// the entry program included (CALLS.md C8): one at least.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Allocation {
    pub micro: u32,
    pub logic: u32,
    pub hyper: u32,
}

impl Allocation {
    pub fn count(self, kind: Kind) -> u32 {
        match kind {
            Kind::Micro => self.micro,
            Kind::Logic => self.logic,
            Kind::Hyper => self.hyper,
        }
    }

    pub fn total(self) -> u32 {
        self.micro + self.logic + self.hyper
    }

    /// The kind that runs the entry program: the fastest given.
    pub fn main(self) -> Kind {
        Kind::FASTEST_FIRST
            .into_iter()
            .find(|&k| self.count(k) > 0)
            .expect("an allocation has at least one processor")
    }

    /// The helpers, fastest first, named `processor<n>` in the order they
    /// must be linked, numbered after any processor the program links itself
    /// (MINDUSTRY.md W1): the game names a processor of any kind
    /// `processor<n>`, with the lowest free `n`, as it is linked.
    pub fn helpers<'a>(self, links: impl IntoIterator<Item = &'a str>) -> Vec<Helper> {
        let mut n = links
            .into_iter()
            .filter_map(|x| x.strip_prefix("processor")?.parse::<u64>().ok())
            .max()
            .unwrap_or(0);
        let mut out = Vec::new();
        for kind in Kind::FASTEST_FIRST {
            for _ in u32::from(kind == self.main())..self.count(kind) {
                n += 1;
                out.push(Helper {
                    name: format!("processor{n}"),
                    kind,
                });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers_come_after_the_links() {
        let allocation = Allocation {
            micro: 1,
            logic: 2,
            hyper: 0,
        };
        assert_eq!(allocation.main(), Kind::Logic);
        let names: Vec<String> = allocation
            .helpers(["processor3", "message1", "processorx"])
            .into_iter()
            .map(|h| format!("{} {}", h.name, h.kind))
            .collect();
        assert_eq!(names, ["processor4 logic", "processor5 micro"]);
    }
}
