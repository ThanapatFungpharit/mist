//! The blocks reachable from a function's entry, kept exact as edges are cut.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};

use crate::ir::*;

/// Each reachable block but the entry hangs from a predecessor at a lower
/// level, so following them always leads back to the entry. Cutting an edge
/// can only lose the blocks that hung from it: each looks for another
/// predecessor at a lower level, lowest level first, so every block below it
/// is already settled. A block with no reachable predecessor is lost, and so
/// are those that hung from it unless they find another. When a block has
/// reachable predecessors but none lower, the set is computed again.
pub struct Reach {
    levels: Vec<Option<u32>>,
    parents: Vec<Option<BlockId>>,
    children: Vec<Vec<BlockId>>,
}

impl Reach {
    pub fn new(f: &Function) -> Reach {
        let size = f.block_count();
        let mut reach = Reach {
            levels: vec![None; size],
            parents: vec![None; size],
            children: vec![Vec::new(); size],
        };
        reach.levels[f.entry().index()] = Some(0);
        let mut queue = VecDeque::from([(f.entry(), 0)]);
        while let Some((b, level)) = queue.pop_front() {
            for s in f[b].successors() {
                if reach.levels[s.index()].is_none() {
                    reach.levels[s.index()] = Some(level + 1);
                    reach.parents[s.index()] = Some(b);
                    reach.children[b.index()].push(s);
                    queue.push_back((s, level + 1));
                }
            }
        }
        reach
    }

    pub fn contains(&self, b: BlockId) -> bool {
        self.levels[b.index()].is_some()
    }

    /// An edge from `b` to `old` is gone, and `predecessors` are those of
    /// `f` as it is now.
    pub fn cut(&mut self, f: &Function, predecessors: &[Vec<BlockId>], b: BlockId, old: BlockId) {
        let j = old.index();
        if self.parents[j] != Some(b) || predecessors[j].contains(&b) {
            return;
        }
        self.parents[j] = None;
        self.children[b.index()].retain(|c| *c != old);
        // The blocks that hang from nothing yet, lowest level first.
        let mut loose = BinaryHeap::from([Reverse((self.levels[j], old))]);
        let mut is_loose = vec![false; self.levels.len()];
        is_loose[j] = true;
        while let Some(Reverse((level, x))) = loose.pop() {
            is_loose[x.index()] = false;
            let is_reached = |p: &&BlockId| self.contains(**p);
            let mut reached = predecessors[x.index()].iter().filter(is_reached).peekable();
            let has_any = reached.peek().is_some();
            let support = reached
                .copied()
                .find(|p| !is_loose[p.index()] && self.levels[p.index()] < level);
            if let Some(p) = support {
                self.parents[x.index()] = Some(p);
                self.children[p.index()].push(x);
            } else if has_any {
                *self = Reach::new(f);
                return;
            } else {
                self.levels[x.index()] = None;
                for c in std::mem::take(&mut self.children[x.index()]) {
                    self.parents[c.index()] = None;
                    is_loose[c.index()] = true;
                    loose.push(Reverse((self.levels[c.index()], c)));
                }
            }
        }
    }
}
