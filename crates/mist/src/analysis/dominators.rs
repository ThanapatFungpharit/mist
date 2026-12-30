//! Dominators and natural loops (OPTIMIZE.md §5).
//!
//! The dominator tree is computed with the iterative algorithm of Cooper,
//! Harvey and Kennedy ("A Simple, Fast Dominance Algorithm"), over the blocks
//! reachable from the entry.

use crate::bits::BitSet;
use crate::ir::*;

/// The dominator tree of a function's reachable blocks.
pub struct Dominators {
    /// The reachable blocks in reverse postorder.
    pub rpo: Vec<BlockId>,
    /// The reachable predecessors of each block, by block.
    pub predecessors: Vec<Vec<BlockId>>,
    parents: Vec<Option<BlockId>>,
    children: Vec<Vec<BlockId>>,
    /// When a walk of the tree enters and leaves each block, for O(1)
    /// dominance tests; 0 for an unreachable one.
    entered: Vec<u32>,
    left: Vec<u32>,
}

impl Dominators {
    pub fn new(f: &Function) -> Dominators {
        let post = f.postorder(|b| f[b].successors().collect());
        let size = f.block_count();
        let mut place = vec![usize::MAX; size];
        for (n, b) in post.iter().enumerate() {
            place[b.index()] = n;
        }
        let rpo: Vec<BlockId> = post.iter().rev().copied().collect();
        let mut predecessors = vec![Vec::new(); size];
        for b in &rpo {
            for s in f[*b].successors() {
                predecessors[s.index()].push(*b);
            }
        }

        // By place in the postorder. The nearest common ancestor of the
        // predecessors doesn't depend on their order. Deepest first, it climbs
        // from each to the next rather than from each to the top: a join of a
        // long `and` chain has hundreds of predecessors in a row.
        let sorted: Vec<Vec<usize>> = (post.iter())
            .map(|b| {
                let preds = predecessors[b.index()].iter();
                let mut places: Vec<usize> = preds.map(|p| place[p.index()]).collect();
                places.sort_unstable();
                places.dedup();
                places
            })
            .collect();
        let nearest = nearest(&sorted);

        let mut parents = vec![None; size];
        let mut children = vec![Vec::new(); size];
        for b in rpo.iter().skip(1) {
            let parent = nearest[place[b.index()]].expect("a reachable block");
            parents[b.index()] = Some(post[parent]);
            children[post[parent].index()].push(*b);
        }
        let mut dom = Dominators {
            rpo,
            predecessors,
            parents,
            children,
            entered: vec![0; size],
            left: vec![0; size],
        };
        dom.number_tree(f.entry());
        dom
    }

    fn number_tree(&mut self, entry: BlockId) {
        let mut count = 0;
        let mut stack = vec![(entry, false)];
        while let Some((b, is_leaving)) = stack.pop() {
            count += 1;
            if is_leaving {
                self.left[b.index()] = count;
                continue;
            }
            self.entered[b.index()] = count;
            stack.push((b, true));
            let children = self.children[b.index()].iter().rev();
            stack.extend(children.map(|c| (*c, false)));
        }
    }

    pub fn is_reachable(&self, b: BlockId) -> bool {
        self.entered[b.index()] != 0
    }

    /// The nearest block that dominates `b` but isn't `b`.
    pub fn parent(&self, b: BlockId) -> Option<BlockId> {
        self.parents[b.index()]
    }

    /// `b`'s number in a preorder walk of the tree: of the blocks that
    /// dominate another, the nearest has the highest number.
    pub fn number(&self, b: BlockId) -> u32 {
        self.entered[b.index()]
    }

    /// Whether `a` dominates `b` (every block dominates itself).
    pub fn dominates(&self, a: BlockId, b: BlockId) -> bool {
        self.is_reachable(a)
            && self.is_reachable(b)
            && self.entered[a.index()] <= self.entered[b.index()]
            && self.left[b.index()] <= self.left[a.index()]
    }

    /// The blocks in a preorder walk of the dominator tree.
    pub fn preorder(&self) -> Vec<BlockId> {
        let mut order = Vec::with_capacity(self.rpo.len());
        let mut stack = vec![self.rpo[0]];
        while let Some(b) = stack.pop() {
            order.push(b);
            stack.extend(self.children[b.index()].iter().rev());
        }
        order
    }
}

fn intersect(nearest: &[Option<usize>], mut a: usize, mut b: usize) -> usize {
    let climb = |x: usize| nearest[x].expect("a block already placed");
    while a != b {
        while a < b {
            a = climb(a);
        }
        while b < a {
            b = climb(b);
        }
    }
    a
}

/// The parent of each node in the dominator tree, from the predecessors of each. Nodes
/// are numbered in postorder, so that the entry, its own parent here, is the last.
fn nearest(predecessors: &[Vec<usize>]) -> Vec<Option<usize>> {
    let entry = predecessors.len() - 1;
    let mut nearest: Vec<Option<usize>> = vec![None; predecessors.len()];
    nearest[entry] = Some(entry);
    let mut changed = true;
    while changed {
        changed = false;
        for b in (0..entry).rev() {
            let done = (predecessors[b].iter().copied()).filter(|p| nearest[*p].is_some());
            let new = done.reduce(|a, b| intersect(&nearest, a, b));
            if nearest[b] != new {
                nearest[b] = new;
                changed = true;
            }
        }
    }
    nearest
}

/// For each block, the first that every way from it to the end of the function comes
/// through, if there is one: where the ways of a branch meet. Ways that stop the program
/// don't count, nor do those that never end.
pub fn joins(f: &Function) -> Vec<Option<BlockId>> {
    let goes_on = |b: &BlockId| !matches!(f[*b].terminator, Terminator::Unreachable);
    let next = |b: BlockId| f[b].successors().filter(goes_on);
    let size = f.block_count();
    // The same as dominators on the edges turned round, from one end after all blocks.
    let mut before = vec![Vec::new(); size + 1];
    for b in f
        .postorder(|b| next(b).collect())
        .into_iter()
        .filter(goes_on)
    {
        for s in next(b) {
            before[s.index()].push(b.index());
        }
        if matches!(f[b].terminator, Terminator::Return(_) | Terminator::End) {
            before[size].push(b.index());
        }
    }
    let mut place = vec![usize::MAX; size + 1];
    let mut post = Vec::new();
    let mut seen = vec![false; size + 1];
    seen[size] = true;
    let mut path = vec![(size, 0)];
    while let Some((b, at)) = path.last_mut() {
        if let Some(p) = before[*b].get(*at) {
            *at += 1;
            if !std::mem::replace(&mut seen[*p], true) {
                path.push((*p, 0));
            }
        } else {
            place[*b] = post.len();
            post.push(*b);
            path.pop();
        }
    }
    let after = post.iter().map(|b| {
        if *b == size {
            return Vec::new();
        }
        let block = BlockId::from(*b);
        let mut after: Vec<usize> = next(block).map(|s| place[s.index()]).collect();
        if matches!(f[block].terminator, Terminator::Return(_) | Terminator::End) {
            after.push(place[size]);
        }
        after.retain(|p| *p != usize::MAX);
        after
    });
    let nearest = nearest(&after.collect::<Vec<_>>());
    let join = |b: usize| {
        let parent = post[nearest[*place.get(b).filter(|p| **p != usize::MAX)?]?];
        (parent != size).then(|| BlockId::from(parent))
    };
    (0..size).map(join).collect()
}

/// A natural loop: the blocks of every back edge to `header`.
#[derive(Clone, Debug)]
pub struct Loop {
    pub header: BlockId,
    /// The numbers of its blocks.
    blocks: BitSet,
    /// The sources of the back edges, once for each.
    pub latches: Vec<BlockId>,
}

impl Loop {
    pub fn contains(&self, b: BlockId) -> bool {
        self.blocks.contains(b.index())
    }

    /// The numbers of its blocks.
    pub fn numbers(&self) -> &BitSet {
        &self.blocks
    }

    /// How many blocks it has.
    pub fn len(&self) -> usize {
        self.blocks.len()
    }

    /// A loop has a header at least.
    pub fn is_empty(&self) -> bool {
        false
    }

    /// Whether it is a part of `outer`, and not all of it.
    pub fn is_inside(&self, outer: &Loop) -> bool {
        self.len() < outer.len() && self.blocks.is_subset(&outer.blocks)
    }

    /// Its blocks, in no particular order.
    pub fn blocks(&self) -> impl Iterator<Item = BlockId> + '_ {
        self.blocks.iter().map(BlockId::from)
    }

    /// The edge into the header from outside the loop, if there is only one.
    pub fn entry(&self, f: &Function, dom: &Dominators) -> Option<(BlockId, usize)> {
        let outside =
            (dom.predecessors[self.header.index()].iter()).filter(|p| !self.contains(**p));
        let [p] = outside.collect::<Vec<_>>()[..] else {
            return None;
        };
        let n = f[*p].successors().position(|s| s == self.header)?;
        Some((*p, n))
    }

    /// The block that goes to the header from outside the loop, if it is the
    /// only one and always does.
    pub fn preheader(&self, f: &Function, dom: &Dominators) -> Option<BlockId> {
        let mut outside =
            (dom.predecessors[self.header.index()].iter()).filter(|p| !self.contains(**p));
        let pre = *outside.next()?;
        let is_preheader =
            outside.next().is_none() && matches!(f[pre].terminator, Terminator::Jump(_));
        is_preheader.then_some(pre)
    }
}

/// The natural loops, innermost first. Back edges to the same header form one
/// loop.
pub fn loops(f: &Function, dom: &Dominators) -> Vec<Loop> {
    let mut found: Vec<Loop> = Vec::new();
    for b in &dom.rpo {
        for header in f[*b].successors() {
            if !dom.dominates(header, *b) {
                continue;
            }
            let k = found.iter().position(|l| l.header == header);
            let k = k.unwrap_or_else(|| {
                found.push(Loop {
                    header,
                    blocks: [header.index()].into_iter().collect(),
                    latches: Vec::new(),
                });
                found.len() - 1
            });
            let found = &mut found[k];
            found.latches.push(*b);
            let mut work = vec![*b];
            while let Some(x) = work.pop() {
                if found.blocks.insert(x.index()) {
                    work.extend(&dom.predecessors[x.index()]);
                }
            }
        }
    }
    found.sort_by_key(Loop::len);
    found
}
