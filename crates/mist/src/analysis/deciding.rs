//! Which branches decide whether a block runs (OPTIMIZE.md §3), from
//! post-dominators.

use crate::ir::*;

/// The way out of the function, before the places of the blocks.
const OUT: usize = 0;

/// For each block, where its ways meet again and the branches that decide whether it
/// runs. An edge that goes back in a loop counts as a way out, so ways only meet where
/// nothing between can go on forever.
pub struct Deciding {
    /// By block, the first one that all ways on go through.
    meets: Vec<Option<BlockId>>,
    /// By block, the blocks whose branch goes to it one way and may miss it the other.
    by: Vec<Vec<BlockId>>,
    /// By block, whether the function may end there, or go back in a loop.
    is_end: Vec<bool>,
}

impl Deciding {
    pub fn new(f: &Function) -> Deciding {
        let post = f.postorder(|b| f[b].successors().collect());
        let size = f.block_count();
        // A block's place is after those of all it goes on to, but for going back.
        let mut place = vec![usize::MAX; size];
        for (n, b) in post.iter().enumerate() {
            place[b.index()] = n + 1;
        }
        let mut next = vec![OUT; post.len() + 1];
        let mut is_end = vec![false; size];
        let ways = |b: BlockId| {
            let own = place[b.index()];
            let to = f[b].successors().map(|s| place[s.index()]);
            to.map(move |to| if to < own { to } else { OUT })
        };
        for (n, b) in post.iter().enumerate() {
            let meet = ways(*b).reduce(|x, y| meet(&next, x, y));
            next[n + 1] = meet.unwrap_or(OUT);
            is_end[b.index()] = meet.is_none() || ways(*b).any(|to| to == OUT);
        }

        let mut by = vec![Vec::new(); size];
        for (n, b) in post.iter().enumerate() {
            for way in ways(*b) {
                let mut x = way;
                while x != next[n + 1] {
                    by[post[x - 1].index()].push(*b);
                    x = next[x];
                }
            }
        }
        let mut meets = vec![None; size];
        for (n, b) in post.iter().enumerate() {
            meets[b.index()] = next[n + 1].checked_sub(1).map(|k| post[k]);
        }
        Deciding { meets, by, is_end }
    }

    pub fn meets(&self, b: BlockId) -> Option<BlockId> {
        self.meets[b.index()]
    }

    pub fn by(&self, b: BlockId) -> &[BlockId] {
        &self.by[b.index()]
    }

    pub fn is_end(&self, b: BlockId) -> bool {
        self.is_end[b.index()]
    }
}

/// The first place that all ways on from both go through.
fn meet(next: &[usize], mut x: usize, mut y: usize) -> usize {
    while x != y {
        if x > y {
            x = next[x];
        } else {
            y = next[y];
        }
    }
    x
}
