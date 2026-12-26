//! Control-flow simplification (OPTIMIZE.md §6, O9).

use super::Context;
use super::reach::Reach;
use crate::analysis::conditions::{Conditions, Test};
use crate::ir::*;

/// Simplifies the control flow: drops branches that go one way only, sends
/// edges past blocks that decide nothing, and merges blocks that always follow
/// each other.
pub fn simplify(f: &mut Function, _: &Context) -> bool {
    let mut changed = same_edges(f);
    let is_used_elsewhere = params_used_elsewhere(f);
    changed |= thread_jumps(f, &is_used_elsewhere);
    changed |= thread_branches(f, &is_used_elsewhere);
    changed |= skip_tests(f);
    changed |= merge_blocks(f);
    f.reorder() || changed
}

/// A branch whose two edges are identical is a jump.
fn same_edges(f: &mut Function) -> bool {
    let mut changed = false;
    for k in 0..f.order.len() {
        let b = f.order[k];
        let terminator = &mut f[b].terminator;
        if let Terminator::Branch {
            then, otherwise, ..
        } = terminator
            && then == otherwise
        {
            *terminator = Terminator::Jump(then.clone());
            changed = true;
        }
    }
    changed
}

/// The block parameters used anywhere but in their own block's `jump`.
fn params_used_elsewhere(f: &Function) -> Vec<bool> {
    let mut is_used = vec![false; f.value_count()];
    for (_, block) in f.each_block() {
        let mut using = |x: Operand| {
            if let Operand::Value(v) = x {
                is_used[v.index()] = true;
            }
        };
        for i in &block.instrs {
            i.for_each_use(&mut using);
        }
        let only_jumps = block.instrs.is_empty() && matches!(block.terminator, Terminator::Jump(_));
        block.terminator.for_each_use(|x| {
            if !(only_jumps && x.value().is_some_and(|v| block.params.contains(&v))) {
                using(x);
            }
        });
    }
    is_used
}

/// Where an edge into a block goes if it skips the block for `next`, one of
/// the block's own edges.
fn past(params: &[ValueId], args: &[Operand], next: &Edge) -> Edge {
    let sub = bind(params, args);
    Edge {
        target: next.target,
        args: next.args.iter().map(|a| replaced(&sub, *a)).collect(),
    }
}

/// Skips the blocks that only jump on. A skipped block may have parameters if
/// they are used only in its own jump: the edge then passes on what the block
/// would have.
fn thread_jumps(f: &mut Function, is_used_elsewhere: &[bool]) -> bool {
    let mut changed = false;
    for k in 0..f.order.len() {
        let b = f.order[k];
        for n in 0..f[b].terminator.edges().count() {
            let mut seen = Vec::new();
            loop {
                let edge = f.edge((b, n));
                let target = edge.target;
                let skipped = &f[target];
                let Terminator::Jump(next) = &skipped.terminator else {
                    break;
                };
                if target == f.entry()
                    || seen.contains(&target)
                    || !skipped.instrs.is_empty()
                    || next.target == target
                    || skipped.params.iter().any(|p| is_used_elsewhere[p.index()])
                {
                    break;
                }
                seen.push(target);
                // A block that jumps through itself sees its own edge change.
                *f.edge_mut((b, n)) = past(&skipped.params, &edge.args, next);
                changed = true;
            }
        }
    }
    changed
}

/// Sends an edge into a block that only branches, on a condition already
/// settled where the edge leaves, straight to the side the branch would take.
///
/// Predecessors and the reachable blocks are updated as each edge moves;
/// dominators are computed again only when asked for after a change. Most
/// edges are settled by their own branch, and a long `and` or `or` chain moves
/// hundreds of edges in a row.
fn thread_branches(f: &mut Function, is_used_elsewhere: &[bool]) -> bool {
    let mut predecessors = f.predecessors();
    let mut reach = Reach::new(f);
    let mut conditions: Option<Conditions> = None;
    let mut changed = false;
    for k in 0..f.order.len() {
        let b = f.order[k];
        if !reach.contains(b) {
            continue;
        }
        for n in 0..f[b].terminator.edges().count() {
            let edge = f.edge((b, n));
            let skipped = edge.target;
            let block = &f[skipped];
            if skipped == f.entry() || !block.instrs.is_empty() {
                continue;
            }
            let Some(test) = Test::of(&block.terminator) else {
                continue;
            };
            let decides = |p: &ValueId| {
                let p = Operand::Value(*p);
                test.left == p || test.right == p
            };
            if (block.params.iter()).any(|p| is_used_elsewhere[p.index()] || decides(p)) {
                continue;
            }
            // `edge` is an arm of a branch on the same condition, or `b` is
            // dominated by an arm of one.
            let own = Test::of(&f[b].terminator).and_then(|t| t.implies(test));
            let holds = own.map(|implied| implied == (n == 0)).or_else(|| {
                (conditions.get_or_insert_with(|| Conditions::new(f))).holds(b, test, &predecessors)
            });
            let Some(holds) = holds else {
                continue;
            };
            let side = usize::from(!holds);
            let target = test.targets[side];
            if target == skipped {
                continue;
            }
            *f.edge_mut((b, n)) = past(&block.params, &edge.args, f.edge((skipped, side)));
            changed = true;
            // Only an edge from a reachable block moves, to a block reachable
            // from the old target, so no block becomes reachable.
            let entering = &mut predecessors[skipped.index()];
            let gone = entering.iter().position(|p| *p == b).expect("an edge");
            entering.remove(gone);
            predecessors[target.index()].push(b);
            reach.cut(f, &predecessors, b, skipped);
            conditions = None;
        }
    }
    changed
}

/// Drops a test whose one way is where the next test would go too: with
/// `x < 0.25` going to `b`, and the way on to a block that only sends
/// `x >= 0.75` elsewhere and the rest to `b`, the second test does for both.
/// The first way still makes one test, and the other makes one fewer.
fn skip_tests(f: &mut Function) -> bool {
    let mut changed = false;
    for k in 0..f.order.len() {
        let b = f.order[k];
        let Some(test) = Test::of(&f[b].terminator) else {
            continue;
        };
        for n in 0..2 {
            let (on, away) = (f.edge((b, n)), f.edge((b, 1 - n)));
            let next = &f[on.target];
            if on.target == b || on.target == f.entry() || !next.instrs.is_empty() {
                continue;
            }
            let Some(other) = Test::of(&next.terminator) else {
                continue;
            };
            let sub = bind(&next.params, &on.args);
            let other = Test {
                left: replaced(&sub, other.left),
                right: replaced(&sub, other.right),
                ..other
            };
            // Whether the next test holds when this one goes away from it.
            let Some(holds) = test.settles(n == 1, other) else {
                continue;
            };
            let side = f.edge((on.target, usize::from(!holds)));
            if past(&next.params, &on.args, side) == *away {
                f[b].terminator = Terminator::Jump(on.clone());
                changed = true;
                break;
            }
        }
    }
    changed
}

/// Merges each block into its only predecessor when that one only jumps to it.
fn merge_blocks(f: &mut Function) -> bool {
    let predecessors = f.predecessors();
    let mut is_merged = vec![false; f.block_count()];
    let mut sub = Substitution::default();
    for k in 0..f.order.len() {
        let p = f.order[k];
        if is_merged[p.index()] {
            continue;
        }
        while let Terminator::Jump(edge) = &f[p].terminator {
            let c = edge.target;
            if c == p || c == f.entry() || predecessors[c.index()].len() != 1 {
                break;
            }
            let args = edge.args.clone();
            let block = std::mem::take(&mut f[c]);
            sub.extend(bind(&block.params, &args));
            f[p].instrs.extend(block.instrs);
            f[p].terminator = block.terminator;
            is_merged[c.index()] = true;
        }
    }
    f.order.retain(|b| !is_merged[b.index()]);
    f.substitute(&sub);
    is_merged.contains(&true)
}

#[cfg(test)]
#[path = "simplify_tests.rs"]
mod tests;
