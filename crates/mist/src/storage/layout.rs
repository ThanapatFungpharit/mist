//! Laying the groups out: which variables and which numbers of which memory
//! blocks they get (STORAGE.md §5, M4, M5).

use std::cmp::Reverse;

use indexmap::IndexMap;
use rustc_hash::FxHashSet;

use super::choice::{Choice, Selection, Unplaced};
use super::{PER_WORD, Strategy};
use crate::content::Content;
use crate::intern::Name;
use crate::ir::*;

/// The memory blocks, and what is left of each.
struct Room(IndexMap<Name, Free>);

#[derive(Clone, Copy)]
struct Free {
    capacity: u64,
    left: u64,
}

impl Free {
    fn is_whole(self) -> bool {
        self.left == self.capacity
    }
}

impl Room {
    /// Takes `n` numbers of `block`, and returns the first one's place.
    fn take(&mut self, block: Name, n: u64) -> u64 {
        let free = &mut self.0[&block];
        let base = free.capacity - free.left;
        free.left -= n;
        base
    }
}

/// A layout in the making.
struct Plan<'s, 'a> {
    selection: &'s Selection<'a>,
    /// The groups to lay out: those of packed ones' words, not the packed ones.
    groups: Vec<usize>,
    /// What each group got, by its number.
    layouts: Vec<Option<Layout>>,
    chosen: Vec<Choice>,
    room: Room,
    /// The capacity of each memory block in use.
    used: IndexMap<Name, u64>,
    spans: Vec<Spanned>,
    /// The groups keyed in each content category.
    keyed: IndexMap<Name, Vec<usize>>,
    declared: FxHashSet<Name>,
}

impl Selection<'_> {
    /// Gives each array its layout. An error when a group doesn't fit what the
    /// others leave.
    pub fn lay_out(&mut self, arrays: &mut Arrays) -> Result<StorageInfo, Unplaced> {
        // Tables at the heads of unused blocks, unless one takes room or a
        // place an array needed: the layout fails, an array goes from memory to
        // keyed, or a memory array shares the table's block, off base 0 and
        // paying an add. Then they go where they always did.
        let first = Plan::made(self, true).ok();
        let first = first.filter(|p| p.chosen == self.chosen && !p.shares_a_head_table());
        let plan = match first {
            Some(plan) => plan,
            None => Plan::made(self, false)?,
        };
        let (info, layouts, chosen) = plan.finish(arrays);
        self.chosen = chosen;
        for (k, g) in self.groups.iter().enumerate() {
            let layout = match self.words.get(&k) {
                Some(words) => Some(Layout::Packed {
                    words: words.array,
                    per_word: PER_WORD,
                    bits: 1,
                }),
                None => layouts[k].clone(),
            };
            for a in &g.arrays {
                arrays[*a].layout.clone_from(&layout);
            }
        }
        Ok(info)
    }
}

impl<'s, 'a> Plan<'s, 'a> {
    fn made(selection: &'s Selection<'a>, head_tables: bool) -> Result<Plan<'s, 'a>, Unplaced> {
        let is_packed = |k: &usize| selection.words.contains_key(k);
        let own = selection.groups.len() - selection.words.len();
        let words = selection.chosen_words();
        let whole = |(name, capacity)| {
            let left = capacity;
            (name, Free { capacity, left })
        };
        let mut plan = Plan {
            selection,
            groups: (0..own).filter(|k| !is_packed(k)).chain(words).collect(),
            layouts: vec![None; selection.groups.len()],
            chosen: selection.chosen.clone(),
            room: Room(selection.blocks().map(whole).collect()),
            used: IndexMap::new(),
            spans: Vec::new(),
            keyed: (selection.table.keys())
                .filter(|c| selection.options.reserved != Some(**c))
                .map(|c| (*c, Vec::new()))
                .collect(),
            declared: FxHashSet::default(),
        };
        plan.span(head_tables)?;
        plan.fill_memory()?;
        plan.key()?;
        plan.number_scalars_and_tables();
        for k in plan.of(Strategy::Text) {
            plan.layouts[k] = selection.groups[k].text.clone().map(Layout::Text);
        }
        Ok(plan)
    }

    /// The groups chosen for `strategy`, in order.
    fn of(&self, strategy: Strategy) -> Vec<usize> {
        let chosen = |k: &&usize| self.chosen[**k] == Choice::In(strategy);
        self.groups.iter().filter(chosen).copied().collect()
    }

    /// The same, the largest first.
    fn largest_first(&self, strategy: Strategy) -> Vec<usize> {
        let mut found = self.of(strategy);
        found.sort_by_key(|k| Reverse(self.size(*k)));
        found
    }

    fn size(&self, k: usize) -> u64 {
        self.selection.groups[k].size()
    }

    fn unplaced<T>(&self, k: usize, why: &str) -> Result<T, Unplaced> {
        Err(Unplaced {
            group: k,
            message: format!("array '{}' {why}", self.selection.groups[k].hint),
        })
    }

    /// Spanned groups: whole blocks of the largest size, the largest array
    /// first; each one's table goes in the room the data leaves, or any
    /// block's.
    fn span(&mut self, head_tables: bool) -> Result<(), Unplaced> {
        let capacity = self.selection.largest_block();
        let mut data: Vec<(usize, Vec<Name>)> = Vec::new();
        for k in self.largest_first(Strategy::Spanned) {
            let count = self.size(k).div_ceil(capacity);
            let blocks: Vec<Name> = (self.room.0.iter())
                .filter(|(_, free)| free.capacity == capacity && free.is_whole())
                .map(|(name, _)| *name)
                .take(count as usize)
                .collect();
            if (blocks.len() as u64) < count {
                return self.unplaced(
                    k,
                    &format!("needs {count} free memory blocks of {capacity} numbers"),
                );
            }
            for (n, m) in (0..).zip(&blocks) {
                self.room
                    .take(*m, capacity.min(self.size(k) - n * capacity));
                self.used.insert(*m, capacity);
            }
            data.push((k, blocks));
        }
        for (k, blocks) in data {
            // At the head of an unused block, the smallest, the table is read
            // at the part itself, with no add (§5.4); else in the room the data
            // leaves, or any block's.
            let entries = blocks.len() as u64;
            let room = &self.room.0;
            let head = (room.iter())
                .filter(|(_, free)| free.is_whole() && free.left >= entries)
                .min_by_key(|(_, free)| free.capacity)
                .filter(|_| head_tables)
                .map(|(name, _)| *name);
            let last = blocks.last().copied();
            let mut places = head.into_iter().chain(last).chain(room.keys().copied());
            let Some(table) = places.find(|m| room[m].left >= entries) else {
                let why = format!("has no room left for its table of {entries} blocks");
                return self.unplaced(k, &why);
            };
            let layout = Spanned {
                blocks,
                capacity,
                table,
                table_base: self.room.take(table, entries),
            };
            self.used.insert(table, self.room.0[&table].capacity);
            self.layouts[k] = Some(Layout::Spanned(layout.clone()));
            self.spans.push(layout);
        }
        Ok(())
    }

    /// Whether an array in memory is off base 0 because of a span's table.
    fn shares_a_head_table(&self) -> bool {
        let is_head = |block: &Name| {
            (self.spans.iter()).any(|span| span.table_base == 0 && span.table == *block)
        };
        (self.layouts.iter())
            .any(|l| matches!(l, Some(Layout::Memory { block, .. }) if is_head(block)))
    }

    /// Memory: the largest first, the first block that fits; what doesn't fit
    /// goes keyed.
    fn fill_memory(&mut self) -> Result<(), Unplaced> {
        for k in self.largest_first(Strategy::Memory) {
            let size = self.size(k);
            let Some(block) = self.room.0.iter().find(|(_, free)| free.left >= size) else {
                if size > self.selection.largest_category() {
                    return self.unplaced(k, "doesn't fit the memory left, and can't be keyed");
                }
                self.chosen[k] = Choice::In(Strategy::Keyed);
                continue;
            };
            let (block, free) = (*block.0, *block.1);
            let base = self.room.take(block, size);
            self.used.insert(block, free.capacity);
            self.layouts[k] = Some(Layout::Memory { block, base });
        }
        Ok(())
    }

    /// Keyed: the largest first, into the category with the most room, or, beside a
    /// keyed stack, the least that is enough (CALLS.md C6).
    fn key(&mut self) -> Result<(), Unplaced> {
        let selection = self.selection;
        let categories = selection.table;
        let run_times: Vec<f64> = (self.selection.groups.iter())
            .map(|g| g.run_time())
            .collect();
        for k in self.largest_first(Strategy::Keyed) {
            let fits = |members: &[usize], names: &[Name]| {
                let taken: u64 = members.iter().map(|m| self.size(*m)).sum();
                self.size(k) + taken <= names.len() as u64
            };
            // Only one array of a category is at base 0, and the others pay to
            // add theirs: share where that adds the fewest steps.
            let rank = |members: &[usize]| {
                let most = members.iter().map(|m| run_times[*m]).fold(0.0, f64::max);
                most.min(run_times[k])
            };
            // Content of its own category names an element by itself (§5.3).
            let own = self.selection.named_by(k);
            let best = (self.keyed.iter())
                .filter(|(c, members)| fits(members, &categories[*c]))
                .min_by(|(c, x), (d, y)| {
                    let names = |c: &Name| {
                        let count = categories[c].len() as i64;
                        if selection.options.stacked {
                            count
                        } else {
                            -count
                        }
                    };
                    let other = |c: &Name| own != Some(*c);
                    (rank(x).total_cmp(&rank(y))).then_with(|| {
                        (x.len(), other(c), names(c)).cmp(&(y.len(), other(d), names(d)))
                    })
                })
                .map(|(c, _)| *c);
            let Some(best) = best else {
                return self.unplaced(
                    k,
                    "doesn't fit the content categories left for keyed arrays",
                );
            };
            self.keyed[&best].push(k);
        }
        for (category, members) in &self.keyed {
            let mut members = members.clone();
            members.sort_by(|a, b| run_times[*b].total_cmp(&run_times[*a]));
            let mut base = 0;
            for k in members {
                self.layouts[k] = Some(Layout::Keyed {
                    category: *category,
                    base,
                });
                let end = base + self.selection.groups[k].size();
                self.declared
                    .extend(&categories[category][base as usize..end as usize]);
                base = end;
            }
        }
        Ok(())
    }

    fn number_scalars_and_tables(&mut self) {
        let mut id = 0;
        for k in self.of(Strategy::Scalar) {
            self.layouts[k] = Some(Layout::Scalar(id));
            id += 1;
        }
        // Tables (§5.7): a hybrid keys what a category left free holds.
        let categories = self.selection.table;
        let mut free: Vec<Name> = (self.keyed.iter())
            .filter(|(_, members)| members.is_empty())
            .map(|(c, _)| *c)
            .collect();
        let mut tables = self.of(Strategy::Table);
        tables.extend(self.of(Strategy::Hybrid));
        tables.sort_by_key(|k| {
            let place = self.groups.iter().position(|g| g == k);
            (Reverse(self.size(*k)), place)
        });
        for k in tables {
            let size = self.size(k);
            let (mut keyed, mut prefix) = (None, 0);
            if self.chosen[k] == Choice::In(Strategy::Hybrid)
                && let Some(n) =
                    (0..free.len()).min_by_key(|n| Reverse(categories[&free[*n]].len()))
            {
                let category = free.remove(n);
                prefix = (categories[&category].len() as u64).min(size) / 2 * 2;
                keyed = (prefix > 0).then_some(category);
                self.keyed[&category].push(k); // the category is in use
            }
            let table = Table {
                id,
                size,
                keyed,
                prefix,
            };
            id += 1;
            self.declared
                .extend((0..size as i64).filter_map(|n| table.element(n, categories)));
            self.layouts[k] = Some(Layout::Table(table));
        }
    }

    fn finish(self, arrays: &Arrays) -> (StorageInfo, Vec<Option<Layout>>, Vec<Choice>) {
        let selection = self.selection;
        let content = selection.table;
        let words = (selection.words.values())
            .flat_map(|words| {
                let size = arrays[words.array].size();
                variable_names(self.layouts[words.group].as_ref(), size, content)
            })
            .collect();
        let named = |k: usize| (selection.groups[k].hint, selection.groups[k].size());
        let info = StorageInfo {
            content: content.clone(),
            categories: (self.keyed.iter())
                .filter(|(_, members)| !members.is_empty())
                .map(|(c, _)| *c)
                .collect(),
            packed: (selection.packed_groups())
                .map(|(k, words)| {
                    let (hint, size) = named(k);
                    (hint, size, arrays[words].size())
                })
                .collect(),
            texts: self.of(Strategy::Text).into_iter().map(named).collect(),
            declared: self.declared,
            memory: self.used,
            spans: self.spans,
            words,
        };
        (info, self.layouts, self.chosen)
    }
}

impl Selection<'_> {
    /// The packed groups and their words, in the order of the groups.
    fn packed_groups(&self) -> impl Iterator<Item = (usize, ArrayId)> + '_ {
        (0..self.groups.len()).filter_map(|k| Some((k, self.words.get(&k)?.array)))
    }

    /// The groups of the packed groups' words, in the order of those.
    fn chosen_words(&self) -> Vec<usize> {
        let packed = (0..self.groups.len()).filter_map(|k| self.words.get(&k));
        packed.map(|words| words.group).collect()
    }
}

/// The processor variables that hold the elements of an array: none when it
/// lives in memory.
fn variable_names(layout: Option<&Layout>, size: u64, content: &Content) -> Vec<Name> {
    match layout {
        Some(Layout::Scalar(id)) => (0..size).map(|k| element_name(*id, k)).collect(),
        Some(Layout::Keyed { category, base }) => {
            content[category][*base as usize..(base + size) as usize].to_vec()
        }
        Some(Layout::Table(table)) => (0..size as i64)
            .filter_map(|k| table.element(k, content))
            .collect(),
        _ => Vec::new(),
    }
}
