//! What to link to the main processor of a program with helpers (CALLS.md C8).

use std::fmt::Write;

use crate::intern::Name;
use crate::ir::{Layout, Program};
use crate::processors::{Allocation, Helper, Kind, number};

/// The links of the main processor. The helpers have none: the main one writes
/// and reads their variables (CALLS.md C7).
#[derive(Clone, Debug)]
pub struct Connections {
    main: Kind,
    /// Processors by number, then the program's blocks, then its memory.
    links: Vec<Link>,
    /// The helpers that nothing needs, by number.
    spare: Vec<String>,
}

#[derive(Clone, Debug)]
struct Link {
    /// A block, or several of them: `processor1 to processor3`.
    name: String,
    /// The kind of a helper.
    kind: Option<Kind>,
    role: Role,
}

#[derive(Clone, Debug)]
enum Role {
    /// A helper that runs these functions.
    Runs(Vec<Name>),
    /// Only there so that the next processor gets its number: a helper without
    /// work, or any processors, as many as this.
    Filler(u64),
    /// A block that the program links itself.
    Own,
    Memory,
}

impl Connections {
    /// `program` is that of the main processor, as planned, and `runs` the
    /// functions of each helper that has any, by its index in the allocation.
    pub fn new(
        program: &Program,
        allocation: &Allocation,
        runs: &[(usize, Vec<Name>)],
    ) -> Connections {
        let numbered = |h: &Helper| number(&h.name).expect("a helper's number");
        let mut processors: Vec<(u64, Link)> = Vec::new();
        let mut blocks: Vec<Name> = Vec::new();
        for (h, functions) in runs {
            let helper = &allocation.helpers[*h];
            let role = Role::Runs(functions.clone());
            processors.push((numbered(helper), Link::new(&helper.name, role).of(helper)));
        }
        let is_helper = |block: &Name| allocation.helpers.iter().any(|h| *block == *h.name);
        for block in program.links.iter().filter(|b| !is_helper(b)) {
            match number(block) {
                Some(n) => processors.push((n, Link::new(block, Role::Own))),
                None => blocks.push(*block),
            }
        }
        // The game gives a linked processor the lowest free number (MINDUSTRY.md
        // W1), so each number below the last one needs a processor.
        let last = processors.iter().map(|(n, _)| *n).max().unwrap_or(0);
        let mut idle: Vec<&Helper> = (allocation.helpers.iter().enumerate())
            .filter(|(h, _)| runs.iter().all(|(used, _)| used != h))
            .map(|(_, helper)| helper)
            .collect();
        idle.sort_by_key(|h| numbered(h));
        let (fillers, spare): (Vec<&Helper>, Vec<&Helper>) =
            idle.into_iter().partition(|h| numbered(h) < last);
        processors.extend(
            (fillers.into_iter()).map(|h| (numbered(h), Link::new(&h.name, Role::Filler(1)).of(h))),
        );
        processors.sort_by_key(|(n, _)| *n);

        let mut links = Vec::new();
        let mut next = 1;
        for (n, link) in processors {
            if next < n {
                let mut name = format!("processor{next}");
                if next + 1 < n {
                    write!(name, " to processor{}", n - 1).expect("written to a string");
                }
                links.push(Link::new(&name, Role::Filler(n - next)));
            }
            next = n + 1;
            links.push(link);
        }
        blocks.sort_by_key(|b| in_order(b));
        links.extend(blocks.iter().map(|b| Link::new(b, Role::Own)));
        links.extend(memory(program).iter().map(|b| Link::new(b, Role::Memory)));
        Connections {
            main: allocation.main,
            links,
            spare: spare.into_iter().map(|h| h.name.clone()).collect(),
        }
    }

    /// The map, a line for each link. `file` gives where the program of a helper
    /// is, by its name, or that of the main processor.
    pub fn shown(&self, file: impl Fn(Option<&str>) -> Option<String>) -> String {
        let mut rows = vec![(
            format!("main ({})", self.main),
            file(None).unwrap_or_default(),
        )];
        for (k, link) in self.links.iter().enumerate() {
            let branch = if k + 1 < self.links.len() {
                "├─"
            } else {
                "└─"
            };
            let kind = link.kind.map(|kind| format!(" ({kind})"));
            let name = format!("{branch} {}{}", link.name, kind.unwrap_or_default());
            let note = match &link.role {
                Role::Runs(functions) => {
                    let names: Vec<&str> = functions.iter().map(|f| f.as_str()).collect();
                    let runs = format!("runs {}", names.join(", "));
                    let file = file(Some(&link.name));
                    file.map_or(runs.clone(), |file| format!("{file}, {runs}"))
                }
                Role::Filler(1) if link.kind.is_some() => {
                    "no program; link it to keep the numbering".to_owned()
                }
                Role::Filler(1) => "any processor; link it to keep the numbering".to_owned(),
                Role::Filler(_) => "any processors; link them to keep the numbering".to_owned(),
                Role::Own => String::new(),
                Role::Memory => "memory".to_owned(),
            };
            rows.push((name, note));
        }
        let is_processor = |link: &&Link| link.name.starts_with("processor");
        let mut out = String::from(match self.links.iter().filter(is_processor).count() {
            0 | 1 => "Connections:\n",
            _ => "Connections (link processors in this order):\n",
        });
        let width = rows.iter().map(|(name, _)| name.chars().count()).max();
        let width = width.expect("the main processor") + 3;
        for (name, note) in &rows {
            out += format!("  {name:width$}{note}").trim_end();
            out.push('\n');
        }
        let is_used = |link: &Link| matches!(link.role, Role::Runs(_));
        out += if self.links.iter().any(is_used) {
            "Link from main only: helpers need no link back.\n"
        } else {
            "No helper is used: none would make this program faster.\n"
        };
        if !self.spare.is_empty() {
            writeln!(out, "Not needed: {}", self.spare.join(", ")).expect("written to a string");
        }
        out
    }
}

impl Link {
    fn new(name: &str, role: Role) -> Link {
        Link {
            name: name.to_owned(),
            kind: None,
            role,
        }
    }

    fn of(self, helper: &Helper) -> Link {
        Link {
            kind: Some(helper.kind),
            ..self
        }
    }
}

/// The memory blocks that hold the program's arrays and its stack.
fn memory(program: &Program) -> Vec<Name> {
    let mut blocks: Vec<Name> = Vec::new();
    if let Some(storage) = &program.storage {
        blocks.extend(storage.memory.keys());
        for spanned in &storage.spans {
            blocks.extend(&spanned.blocks);
            blocks.push(spanned.table);
        }
    }
    if let Some(stack) = &program.stack
        && let Layout::Memory { block, .. } = stack.layout
    {
        blocks.push(block);
    }
    blocks.sort_by_key(|b| in_order(b));
    blocks.dedup();
    blocks
}

/// Sorts `message2` before `message10`.
fn in_order(block: &str) -> (String, usize, String) {
    let kind = block.trim_end_matches(|c: char| c.is_ascii_digit());
    let digits = &block[kind.len()..];
    (kind.to_owned(), digits.len(), digits.to_owned())
}
