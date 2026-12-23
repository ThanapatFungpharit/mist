//! Dominators and branch threading on random control-flow graphs.
//!
//! `Dominators` orders a join's predecessors before intersecting them, and
//! branch threading finds the branches that settle a condition through an index
//! rather than a walk up the dominator tree, recomputing reachability and
//! dominators only when asked (OPTIMIZE.md O9). These must give exactly what
//! the definitions give: the dominators by their dataflow definition, and the
//! threading that computes every fact again after each edge it moves.

use super::*;
use crate::analysis::dominators::Dominators;
use crate::bits::BitSet;
use crate::intern::Name;
use crate::mlog::Cmp;
use crate::testing::Random;

const SEEDS: std::ops::Range<u64> = 0..400;

fn branch(
    cmp: Cmp,
    left: Operand,
    right: Operand,
    then: BlockId,
    otherwise: BlockId,
) -> Terminator {
    Terminator::Branch {
        cmp,
        left,
        right,
        then: Edge::to(then),
        otherwise: Edge::to(otherwise),
    }
}

fn empty_blocks(size: usize) -> Function {
    let mut f = Function::new(Name::new("f"));
    f.order = (0..size).map(|_| f.add_block(Block::default())).collect();
    f
}

/// A function of empty blocks ending in jumps, branches and ends. The branches
/// compare a few shared operands, so many settle one another.
fn random_function(seed: u64) -> Function {
    let mut random = Random::new(seed);
    let size = 2 + random.below(39);
    let mut f = empty_blocks(size);
    let operands = [
        f.new_value(Scalar::Number).into(),
        f.new_value(Scalar::Number).into(),
        Operand::number(1),
        Const::Bool(true).into(),
        Operand::null(Scalar::Unit),
    ];
    // A long run of blocks, as an `and` chain makes, now and then.
    let is_chained = random.share() < 0.3;
    let blocks = f.order.clone();
    for (k, b) in blocks.iter().enumerate() {
        let roll = random.share();
        let cmp = random.choose(Cmp::ALL);
        f[*b].terminator = if is_chained && k + 1 < size && roll < 0.8 {
            let (left, right) = (random.choose(&operands[..3]), random.choose(&operands[..3]));
            branch(
                cmp,
                left,
                right,
                blocks[k + 1],
                random.choose(&blocks[k + 1..]),
            )
        } else if roll < 0.15 {
            Terminator::End
        } else if roll < 0.4 {
            Terminator::Jump(Edge::to(random.choose(&blocks)))
        } else {
            let (left, right) = (random.choose(&operands), random.choose(&operands));
            branch(
                cmp,
                left,
                right,
                random.choose(&blocks),
                random.choose(&blocks),
            )
        };
    }
    f
}

/// The blocks reachable from the entry.
fn reachable(f: &Function) -> BitSet {
    let mut seen: BitSet = [f.entry().index()].into_iter().collect();
    let mut work = vec![f.entry()];
    while let Some(b) = work.pop() {
        work.extend(f[b].successors().filter(|s| seen.insert(s.index())));
    }
    seen
}

/// The dominators of each reachable block, by definition.
fn dominators_by_dataflow(f: &Function, reachable: &BitSet) -> Vec<BitSet> {
    let entry = f.entry().index();
    let predecessors = f.predecessors();
    let mut found = vec![reachable.clone(); f.block_count()];
    found[entry] = [entry].into_iter().collect();
    let mut changed = true;
    while changed {
        changed = false;
        for b in reachable.iter().filter(|b| *b != entry) {
            let mut new = reachable.clone();
            for p in predecessors[b]
                .iter()
                .filter(|p| reachable.contains(p.index()))
            {
                new.intersect_with(&found[p.index()]);
            }
            new.insert(b);
            changed |= new != found[b];
            found[b] = new;
        }
    }
    found
}

#[test]
fn dominators_match_their_definition() {
    for seed in SEEDS {
        let f = random_function(seed);
        let reachable = reachable(&f);
        let expected = dominators_by_dataflow(&f, &reachable);
        let dom = Dominators::new(&f);
        let order: BitSet = dom.rpo.iter().map(|b| b.index()).collect();
        assert_eq!(order, reachable);
        for b in reachable.iter() {
            // The immediate dominator is the strict dominator dominated by all
            // the others: the one with the most dominators of its own.
            let strict = expected[b].iter().filter(|d| *d != b);
            let nearest = strict.max_by_key(|d| expected[*d].len()).map(BlockId::from);
            assert_eq!(dom.parent(BlockId::from(b)), nearest, "{seed}");
            for a in reachable.iter() {
                let dominates = dom.dominates(BlockId::from(a), BlockId::from(b));
                assert_eq!(dominates, expected[b].contains(a), "{seed}");
            }
        }
    }
}

/// A long `and` chain: block k branches to k + 1 or to the join. Each block's
/// immediate dominator is the one before it, and the join's is the first.
#[test]
fn dominators_of_a_join_with_many_predecessors() {
    const SIZE: usize = 3000;
    let mut f = empty_blocks(SIZE + 1);
    let x = f.new_value(Scalar::Number).into();
    let blocks = f.order.clone();
    for k in 0..SIZE {
        let c = Operand::number(k as i64);
        f[blocks[k]].terminator = branch(Cmp::Equal, x, c, blocks[k + 1], blocks[SIZE]);
    }
    f[blocks[SIZE]].terminator = Terminator::End;
    let dom = Dominators::new(&f);
    assert!((1..SIZE).all(|k| dom.parent(blocks[k]) == Some(blocks[k - 1])));
    assert_eq!(dom.parent(blocks[SIZE]), Some(blocks[0]));
}

/// `Conditions::holds`, by a walk up the dominator tree.
fn holds_by_walking(
    f: &Function,
    dom: &Dominators,
    predecessors: &[Vec<BlockId>],
    p: BlockId,
    test: Test,
) -> Option<bool> {
    let mut x = p;
    while let Some(d) = dom.parent(x) {
        if let Some(above) = Test::of(&f[d].terminator)
            && let Some(implied) = above.implies(test)
        {
            for (arm, holds) in above.targets.into_iter().zip([implied, !implied]) {
                if predecessors[arm.index()] == [d] && dom.dominates(arm, p) {
                    return Some(holds);
                }
            }
        }
        x = d;
    }
    None
}

#[test]
fn the_condition_index_matches_a_walk_up_the_tree() {
    for seed in SEEDS {
        let f = random_function(seed);
        let predecessors = f.predecessors();
        let conditions = Conditions::new(&f);
        let tests: Vec<Test> = (f.each_block())
            .filter_map(|(_, block)| Test::of(&block.terminator))
            .collect();
        for p in &conditions.dom.rpo {
            for test in &tests {
                assert_eq!(
                    conditions.holds(*p, *test, &predecessors),
                    holds_by_walking(&f, &conditions.dom, &predecessors, *p, *test),
                    "{seed}"
                );
            }
        }
    }
}

/// `thread_branches`, for empty blocks without parameters, with every fact
/// computed again after each edge it moves.
fn thread_by_rebuilding(f: &mut Function) -> bool {
    let mut changed = false;
    for b in f.order.clone() {
        for n in 0..f[b].terminator.edges().count() {
            let dom = Dominators::new(f);
            let skipped = f.edge((b, n)).target;
            let test = Test::of(&f[skipped].terminator);
            let Some(test) = test.filter(|_| dom.is_reachable(b) && skipped != f.entry()) else {
                continue;
            };
            let own = Test::of(&f[b].terminator).and_then(|t| t.implies(test));
            let holds = own
                .map(|implied| implied == (n == 0))
                .or_else(|| holds_by_walking(f, &dom, &f.predecessors(), b, test));
            if let Some(holds) = holds {
                let target = test.targets[usize::from(!holds)];
                if target != skipped {
                    f.edge_mut((b, n)).target = target;
                    changed = true;
                }
            }
        }
    }
    changed
}

fn targets(f: &Function) -> Vec<Vec<BlockId>> {
    let blocks = f.each_block();
    blocks
        .map(|(_, block)| block.successors().collect())
        .collect()
}

#[test]
fn threading_matches_rebuilding_after_each_edge() {
    let mut moved = 0;
    for seed in SEEDS {
        let (mut f, mut g) = (random_function(seed), random_function(seed));
        let is_used_elsewhere = params_used_elsewhere(&g);
        let changed = thread_by_rebuilding(&mut f);
        assert_eq!(
            changed,
            thread_branches(&mut g, &is_used_elsewhere),
            "{seed}"
        );
        assert_eq!(targets(&f), targets(&g), "{seed}");
        moved += usize::from(changed);
    }
    assert!(moved > 100);
}

/// The whole pass, threading included, runs to a fixed point on any graph.
#[test]
fn simplifying_random_graphs_ends() {
    let (arrays, summaries) = Default::default();
    let context = Context {
        arrays: &arrays,
        summaries: &summaries,
    };
    for seed in SEEDS {
        let mut f = random_function(seed);
        let most = f.order.len() + 2;
        let rounds = (0..most).take_while(|_| simplify(&mut f, &context)).count();
        assert!(rounds < most, "{seed}");
    }
}

/// Moves edges as threading does, out of a reachable block to a block past
/// their target, and checks the reachable set after each move.
#[test]
fn reachability_is_kept_as_edges_move() {
    for seed in SEEDS {
        let mut f = random_function(seed);
        let mut random = Random::new(seed);
        let mut predecessors = f.predecessors();
        let mut reach = Reach::new(&f);
        for _ in 0..60 {
            let expected = reachable(&f);
            for b in &f.order {
                assert_eq!(reach.contains(*b), expected.contains(b.index()), "{seed}");
            }
            let mut moves = Vec::new();
            for b in expected.iter().map(BlockId::from) {
                for (n, old) in f[b].successors().enumerate() {
                    let past = f[old].successors().filter(|s| *s != old);
                    moves.extend(past.map(|new| (b, n, old, new)));
                }
            }
            if moves.is_empty() {
                break;
            }
            let (b, n, old, new) = random.choose(&moves);
            f.edge_mut((b, n)).target = new;
            let gone = predecessors[old.index()].iter().position(|p| *p == b);
            predecessors[old.index()].remove(gone.unwrap());
            predecessors[new.index()].push(b);
            reach.cut(&f, &predecessors, b, old);
        }
    }
}
