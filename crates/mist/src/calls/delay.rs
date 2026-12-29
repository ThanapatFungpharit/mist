//! Waits across blocks (CALLS.md C13): the wait for a helper moves past loops,
//! branches and calls, to the last block where every way on from the call still goes
//! through it before anything needs the helper or its results.

use std::cmp::Reverse;

use rustc_hash::{FxHashMap, FxHashSet};

use super::remote::WAIT;
use super::schedule::{Callees, Links, Role, is_pure_instr, role};
use crate::analysis::dominators::{Dominators, loops};
use crate::intern::Name;
use crate::ir::*;

/// A wait that moved, with what follows from it.
pub(super) struct Delayed {
    pub helper: Name,
    pub from: BlockId,
    pub to: BlockId,
    /// The blocks that may run between the two.
    pub between: Vec<BlockId>,
}

/// Moves each wait for a helper that can't stop to a later block, where there is one
/// that every way on goes through, in the same loops. What moves stays in order.
pub(super) fn delay_waits(f: &mut Function, callees: &Callees, links: &Links) -> Vec<Delayed> {
    let mut moved = Vec::new();
    if !f.instrs().any(is_wait) {
        return moved;
    }
    let ways = Ways::new(f);
    if ways.has_two_entries(f) {
        return moved;
    }
    for b in ways.dom.rpo.clone() {
        // Those that leave this block, with where they go and how many blocks they pass.
        let mut leaving: Vec<(BlockId, usize, Vec<usize>)> = Vec::new();
        for k in 0..f[b].instrs.len() {
            let Some(group) = Group::at(&f[b], k, callees, links) else {
                continue;
            };
            if let Some((to, between)) = ways.last(f, b, &group, callees, links) {
                leaving.push((to, between.len(), group.members));
                moved.push(Delayed {
                    helper: group.helper,
                    from: b,
                    to,
                    between,
                });
            }
        }
        // What calculates with the results of several goes with the wait that is last: all
        // ways go through the blocks of the others before.
        let mut owners: FxHashMap<usize, usize> = FxHashMap::default();
        for (n, (_, passed, members)) in leaving.iter().enumerate() {
            for k in members {
                let owner = owners.entry(*k).or_insert(n);
                if leaving[*owner].1 <= *passed {
                    *owner = n;
                }
            }
        }
        // The last first, as each goes to the front of its block.
        for (n, (to, _, members)) in leaving.iter().enumerate().rev() {
            let own = members.iter().filter(|k| owners[*k] == n);
            let group: Vec<Instr> = own.map(|k| f[b].instrs[*k].clone()).collect();
            f[*to].instrs.splice(0..0, group);
        }
        let mut k = 0;
        f[b].instrs.retain(|_| {
            k += 1;
            !owners.contains_key(&(k - 1))
        });
    }
    moved
}

fn is_wait(i: &Instr) -> bool {
    matches!(i, Instr::Mindustry { name, .. } if *name == WAIT)
}

/// A wait, the reads of its results, and what only calculates with those.
struct Group {
    helper: Name,
    /// Their places in the block.
    members: Vec<usize>,
    values: FxHashSet<ValueId>,
}

impl Group {
    /// The one of the wait at `k`, if it can leave the block: nothing else there needs
    /// it done.
    fn at(block: &Block, k: usize, callees: &Callees, links: &Links) -> Option<Group> {
        let Role::Finish {
            helper,
            stops: false,
        } = role(&block.instrs[k], callees, links)
        else {
            return None;
        };
        if !is_wait(&block.instrs[k]) {
            return None;
        }
        let mut group = Group {
            helper,
            members: vec![k],
            values: FxHashSet::default(),
        };
        for (j, i) in block.instrs.iter().enumerate().skip(k + 1) {
            let is_read =
                matches!(role(i, callees, links), Role::Finish { helper: h, .. } if h == helper);
            if is_read || is_pure_instr(i) && group.is_used_by(i) {
                group.members.push(j);
                group.values.extend(i.defs());
            } else if group.is_needed_by(i, callees, links) {
                return None;
            }
        }
        (!group.is_used_at_end(&block.terminator)).then_some(group)
    }

    fn holds(&self, x: Operand) -> bool {
        x.value().is_some_and(|v| self.values.contains(&v))
    }

    fn is_used_by(&self, i: &Instr) -> bool {
        let mut is_used = false;
        i.for_each_use(|x| is_used |= self.holds(x));
        is_used
    }

    fn is_used_at_end(&self, t: &Terminator) -> bool {
        let mut is_used = false;
        t.for_each_use(|x| is_used |= self.holds(x));
        is_used
    }

    /// Whether the wait must come before `i`.
    fn is_needed_by(&self, i: &Instr, callees: &Callees, links: &Links) -> bool {
        match role(i, callees, links) {
            Role::Barrier => true,
            Role::Start(h) | Role::Finish { helper: h, .. } if h == self.helper => true,
            _ => self.is_used_by(i),
        }
    }
}

/// The ways through a function.
struct Ways {
    dom: Dominators,
    /// By block, its place in the reverse postorder.
    place: Vec<usize>,
    /// By block, the loops that it is in, by number.
    nests: Vec<Vec<usize>>,
}

impl Ways {
    fn new(f: &Function) -> Ways {
        let dom = Dominators::new(f);
        let mut place = vec![usize::MAX; f.block_count()];
        for (n, b) in dom.rpo.iter().enumerate() {
            place[b.index()] = n;
        }
        let mut nests = vec![Vec::new(); f.block_count()];
        for (n, l) in loops(f, &dom).iter().enumerate() {
            for b in l.blocks() {
                nests[b.index()].push(n);
            }
        }
        Ways { dom, place, nests }
    }

    /// Whether some loop can be entered at two blocks, as threading a branch may leave it
    /// (OPTIMIZE.md O9). It isn't among the loops found, so a block would look as if it ran
    /// once.
    fn has_two_entries(&self, f: &Function) -> bool {
        self.dom.rpo.iter().any(|b| {
            let goes_back = |s: BlockId| self.place[s.index()] <= self.place[b.index()];
            let mut to = f[*b].successors();
            to.any(|s| goes_back(s) && !self.dom.dominates(s, *b))
        })
    }

    /// The last block that `group` can go to from `b`, with the blocks between them.
    ///
    /// Goes on from `b`, one block at a time. Whenever one block is open, all ways on
    /// go through it, but for those that stop or never end.
    fn last(
        &self,
        f: &Function,
        b: BlockId,
        group: &Group,
        callees: &Callees,
        links: &Links,
    ) -> Option<(BlockId, Vec<BlockId>)> {
        let mut seen: FxHashSet<BlockId> = FxHashSet::default();
        let mut open: Vec<BlockId> = f[b].successors().filter(|s| seen.insert(*s)).collect();
        // What stops the program leads nowhere, and loops are finished before what follows
        // them.
        let rank = |x: &BlockId| {
            let goes_on = !matches!(f[*x].terminator, Terminator::Unreachable);
            let nest = Reverse(self.nests[x.index()].len());
            (goes_on, nest, self.place[x.index()])
        };
        let is_before = |s: BlockId| self.place[s.index()] <= self.place[b.index()];
        if open.iter().any(|s| is_before(*s)) {
            return None;
        }
        let mut passed = Vec::new();
        let mut best = None;
        loop {
            open.sort_unstable_by_key(rank);
            let Some(x) = open.first().copied() else {
                return best;
            };
            let is_same_loop = self.nests[x.index()] == self.nests[b.index()];
            if open.len() == 1 && is_same_loop && self.dom.dominates(b, x) {
                best = Some((x, passed.clone()));
            }
            let block = &f[x];
            let is_end = matches!(block.terminator, Terminator::Return(_) | Terminator::End);
            let is_needed = |i| group.is_needed_by(i, callees, links);
            if is_end
                || block.instrs.iter().any(is_needed)
                || group.is_used_at_end(&block.terminator)
                || block.successors().any(is_before)
            {
                return best;
            }
            open.remove(0);
            passed.push(x);
            open.extend(block.successors().filter(|s| seen.insert(*s)));
        }
    }
}
