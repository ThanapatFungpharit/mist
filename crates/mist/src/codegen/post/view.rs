//! The lines of a program with their control flow and liveness.

use std::cell::OnceCell;
use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::codegen::line::{Item, Kind, Label, Line};
use crate::intern::Name;

/// Where each line may go on to.
struct Flow {
    /// Where each line's part of `to` starts, and the end of the last.
    start: Vec<usize>,
    to: Vec<usize>,
    /// Whether the line may go to any line.
    anywhere: Vec<bool>,
}

/// The generated variables live after each line, as bits.
struct Liveness {
    index: FxHashMap<Name, usize>,
    words: usize,
    after: Vec<u64>,
}

/// A program and what is true of it. A rewrite puts one line in the place of
/// another with [`View::replace`], which the view follows at once, or queues
/// other changes, which [`View::apply`] makes once the rewrite is done: until
/// then the view describes the program as it was.
pub struct View {
    pub items: Vec<Item>,
    /// The item index of each line.
    pub pos: Vec<usize>,
    /// The line each label stands before.
    at: FxHashMap<Label, usize>,
    leader: Vec<bool>,
    edits: Vec<(usize, Item)>,
    insertion: Option<(usize, Vec<Item>)>,
    returns: OnceCell<Vec<usize>>,
    returns_only: OnceCell<bool>,
    flow: OnceCell<Flow>,
    live: OnceCell<Liveness>,
}

impl View {
    pub fn new(items: Vec<Item>) -> View {
        let mut pos = Vec::with_capacity(items.len());
        let mut at = FxHashMap::default();
        for (k, item) in items.iter().enumerate() {
            match item {
                Item::Label(Label::GONE) => {}
                Item::Label(label) => {
                    at.insert(*label, pos.len());
                }
                Item::Line(_) => pos.push(k),
            }
        }
        let mut view = View {
            items,
            pos,
            at,
            leader: Vec::new(),
            edits: Vec::new(),
            insertion: None,
            returns: OnceCell::new(),
            returns_only: OnceCell::new(),
            flow: OnceCell::new(),
            live: OnceCell::new(),
        };
        view.find_leaders();
        view
    }

    fn find_leaders(&mut self) {
        let mut leader = vec![false; self.len()];
        for line in self.lines() {
            for label in line.labels() {
                if let Some(is_leader) = self.at.get(&label).and_then(|n| leader.get_mut(*n)) {
                    *is_leader = true;
                }
            }
        }
        if let Some(first) = leader.first_mut() {
            *first = true;
        }
        self.leader = leader;
    }

    /// How many lines there are.
    pub fn len(&self) -> usize {
        self.pos.len()
    }

    pub fn shared_line(&self, n: usize) -> &Arc<Line> {
        match &self.items[self.pos[n]] {
            Item::Line(line) => line,
            Item::Label(_) => unreachable!("a line"),
        }
    }

    pub fn line(&self, n: usize) -> &Line {
        self.shared_line(n)
    }

    pub fn lines(&self) -> impl DoubleEndedIterator<Item = &Line> + ExactSizeIterator {
        (0..self.len()).map(|n| self.line(n))
    }

    /// Whether the line starts a straight run: the first line, and those that
    /// something jumps to.
    pub fn is_leader(&self, n: usize) -> bool {
        self.leader[n]
    }

    // Changes.

    /// Puts `new` in the place of line `n`, at once.
    pub fn replace(&mut self, n: usize, new: Line) {
        let old = self.line(n);
        let is_same_flow = old.label() == new.label() && old.targets() == new.targets();
        self.items[self.pos[n]] = new.into();
        if !is_same_flow {
            self.find_leaders();
        }
        self.returns.take();
        self.returns_only.take();
        self.flow.take();
        self.live.take();
    }

    /// Puts `item` in the place of line `n`, once the rewrite is done.
    pub fn edit(&mut self, n: usize, item: impl Into<Item>) {
        self.edits.push((self.pos[n], item.into()));
    }

    /// The same for the item with index `k`.
    pub fn edit_item(&mut self, k: usize, item: Item) {
        self.edits.push((k, item));
    }

    /// Takes line `n` out, once the rewrite is done.
    pub fn remove(&mut self, n: usize) {
        self.edits.push((self.pos[n], Item::Label(Label::GONE)));
    }

    /// Puts items before the one with index `k`, once the rewrite is done: one
    /// place a rewrite.
    pub fn insert(&mut self, k: usize, items: Vec<Item>) {
        debug_assert!(self.insertion.is_none());
        self.insertion = Some((k, items));
    }

    /// Makes the changes queued.
    pub fn apply(&mut self) {
        if self.edits.is_empty() && self.insertion.is_none() {
            return;
        }
        let mut items = std::mem::take(&mut self.items);
        for (k, item) in self.edits.drain(..) {
            items[k] = item;
        }
        if let Some((k, new)) = self.insertion.take() {
            items.splice(k..k, new);
        }
        *self = View::new(items);
    }

    // Control flow.

    /// The line `label` stands before: `len()` past the last one.
    pub fn at(&self, label: Label) -> Option<usize> {
        self.at.get(&label).copied()
    }

    /// The line a jump to `label` goes to: past the last one, the first.
    pub fn target(&self, label: Label) -> usize {
        let n = self.at[&label];
        if n < self.len() { n } else { 0 }
    }

    /// Whether every `set @counter x` returns: only if each variable it may
    /// read was set by `SetLabel`, the code generator's return addresses
    /// (`_ret…`) and the table's return variable.
    fn returns_only(&self) -> bool {
        *self.returns_only.get_or_init(|| {
            let mut jumps = (self.lines())
                .filter_map(Line::assignment)
                .filter(|(dest, _)| *dest == "@counter")
                .map(|(_, from)| from)
                .peekable();
            if jumps.peek().is_none() {
                return true;
            }
            let mut labels = FxHashSet::default();
            let mut others = FxHashSet::default();
            for line in self.lines() {
                if line.kind == Kind::SetLabel {
                    labels.extend(line.dest);
                } else {
                    others.extend(line.written());
                }
            }
            jumps.all(|from| labels.contains(&from) && !others.contains(&from))
        })
    }

    /// Whether line `n` returns from a function.
    pub fn is_return(&self, n: usize) -> bool {
        let line = self.line(n);
        line.kind == Kind::PopReturn
            || matches!(line.assignment(), Some((dest, _)) if dest == "@counter")
                && self.returns_only()
    }

    /// Where a return may go: a return address, or the start for a variable
    /// never set.
    fn returns(&self) -> &[usize] {
        self.returns.get_or_init(|| {
            let addresses = self.lines().filter(|line| line.gives_address());
            let addresses = addresses.filter_map(Line::label).map(|l| self.target(l));
            let mut found: Vec<usize> = addresses.chain([0]).collect();
            found.sort_unstable();
            found.dedup();
            found
        })
    }

    fn flow(&self) -> &Flow {
        self.flow.get_or_init(|| {
            let size = self.len();
            let mut flow = Flow {
                start: Vec::with_capacity(size + 1),
                to: Vec::with_capacity(size + size / 4),
                anywhere: vec![false; size],
            };
            for (n, line) in self.lines().enumerate() {
                flow.start.push(flow.to.len());
                if line.jumps_anywhere {
                    if self.is_return(n) {
                        flow.to.extend(self.returns());
                    } else {
                        flow.anywhere[n] = true;
                    }
                    continue;
                }
                if line.gives_address() {
                    // Its label is where the call returns, not where it goes.
                } else if let Some(label) = line.label() {
                    flow.to.push(self.target(label));
                } else if !line.targets().is_empty() {
                    let first = flow.to.len();
                    flow.to
                        .extend(line.targets().iter().map(|l| self.target(*l)));
                    let mut entries = flow.to.split_off(first);
                    entries.sort_unstable();
                    entries.dedup();
                    flow.to.extend(entries);
                } else if line.kind == Kind::End {
                    flow.to.push(0);
                }
                if !line.ends {
                    flow.to.push((n + 1) % size);
                }
            }
            flow.start.push(flow.to.len());
            flow
        })
    }

    /// The lines that may run right after line `n`; one may come twice.
    pub fn successors(&self, n: usize) -> impl Iterator<Item = usize> + '_ {
        let flow = self.flow();
        let every = if flow.anywhere[n] { self.len() } else { 0 };
        let some = &flow.to[flow.start[n]..flow.start[n + 1]];
        (0..every).chain(some.iter().copied())
    }

    /// Whether line `n` may go to any line.
    pub fn goes_anywhere(&self, n: usize) -> bool {
        self.flow().anywhere[n]
    }

    fn liveness(&self) -> &Liveness {
        self.live.get_or_init(|| {
            let size = self.len();
            let mut index = FxHashMap::default();
            let mut number = |name: Name| {
                let next = index.len();
                *index.entry(name).or_insert(next)
            };
            let mut reads = Vec::with_capacity(size * 2);
            let mut start = Vec::with_capacity(size + 1);
            let mut kills = Vec::with_capacity(size);
            for line in self.lines() {
                start.push(reads.len());
                reads.extend(line.variables_read().map(&mut number));
                kills.push(line.generated_dest().map(&mut number));
            }
            start.push(reads.len());
            let words = index.len().div_ceil(64);
            let flow = self.flow();
            let mut before = vec![0_u64; size * words];
            let mut after = vec![0_u64; size * words];
            let mut live = vec![0_u64; words];
            let mut every = vec![0_u64; words];
            let has_anywhere = flow.anywhere.contains(&true);
            let mut changed = words > 0;
            while changed {
                changed = false;
                if has_anywhere {
                    for line in before.chunks_exact(words) {
                        every.iter_mut().zip(line).for_each(|(a, b)| *a |= b);
                    }
                }
                for n in (0..size).rev() {
                    if flow.anywhere[n] {
                        live.copy_from_slice(&every);
                    } else {
                        live.fill(0);
                    }
                    for m in &flow.to[flow.start[n]..flow.start[n + 1]] {
                        let next = &before[m * words..][..words];
                        live.iter_mut().zip(next).for_each(|(a, b)| *a |= b);
                    }
                    after[n * words..][..words].copy_from_slice(&live);
                    if let Some(k) = kills[n] {
                        live[k / 64] &= !(1 << (k % 64));
                    }
                    for k in &reads[start[n]..start[n + 1]] {
                        live[k / 64] |= 1 << (k % 64);
                    }
                    let known = &mut before[n * words..][..words];
                    if known != &live[..] {
                        known.copy_from_slice(&live);
                        changed = true;
                    }
                }
            }
            Liveness {
                index,
                words,
                after,
            }
        })
    }

    /// Whether some path from line `n` on reads the generated variable `name`
    /// before it is written.
    pub fn is_live_after(&self, n: usize, name: Name) -> bool {
        let live = self.liveness();
        live.index
            .get(&name)
            .is_some_and(|k| live.after[n * live.words + k / 64] >> (k % 64) & 1 == 1)
    }
}
