//! What the branches on the way to a block settle (OPTIMIZE.md O9).

use std::cmp::Reverse;

use rustc_hash::FxHashMap;

use super::dominators::Dominators;
use super::ranges::mirrored;
use crate::ir::*;
use crate::mlog::Cmp;

/// The condition of a branch between two different blocks.
#[derive(Clone, Copy)]
pub struct Test {
    pub cmp: Cmp,
    pub left: Operand,
    pub right: Operand,
    /// Where it goes when it holds, and when it doesn't.
    pub targets: [BlockId; 2],
}

/// Equal for two conditions exactly when one says something about the other:
/// the same operands, compared the same way or the opposite way.
type ConditionKey = (Cmp, Operand, Operand);

impl Test {
    pub fn of(terminator: &Terminator) -> Option<Test> {
        match terminator {
            Terminator::Branch {
                cmp,
                left,
                right,
                then,
                otherwise,
            } if then.target != otherwise.target => Some(Test {
                cmp: *cmp,
                left: *left,
                right: *right,
                targets: [then.target, otherwise.target],
            }),
            _ => None,
        }
    }

    fn mirrored(self) -> Test {
        Test {
            cmp: mirrored(self.cmp),
            left: self.right,
            right: self.left,
            ..self
        }
    }

    fn key(self) -> ConditionKey {
        let cmp = self.cmp.min(self.cmp.negate());
        (cmp, self.left, self.right)
    }

    /// What this condition being true says about `other`: true, false, or
    /// nothing. Comparisons in MLOG never see NaN (an invalid number is
    /// `null`), so a negated comparison is the opposite one.
    pub fn implies(self, other: Test) -> Option<bool> {
        [self, self.mirrored()].into_iter().find_map(|t| {
            if (t.left, t.right) != (other.left, other.right) {
                None
            } else if t.cmp == other.cmp {
                Some(true)
            } else {
                (t.cmp.negate() == other.cmp).then_some(false)
            }
        })
    }
}

/// The blocks that end in a branch, found by condition, for the facts that
/// their arms settle. Each list is nearest first: of the blocks that dominate
/// a given one, the deepest in the tree.
pub struct Conditions {
    pub dom: Dominators,
    found: FxHashMap<ConditionKey, Vec<(BlockId, Test)>>,
}

impl Conditions {
    pub fn new(f: &Function) -> Conditions {
        let dom = Dominators::new(f);
        let mut blocks = dom.rpo.clone();
        blocks.sort_by_key(|b| Reverse(dom.number(*b)));
        let mut found: FxHashMap<ConditionKey, Vec<(BlockId, Test)>> = FxHashMap::default();
        for b in blocks {
            let Some(test) = Test::of(&f[b].terminator) else {
                continue;
            };
            let keys = [test.key(), test.mirrored().key()];
            found.entry(keys[0]).or_default().push((b, test));
            if keys[1] != keys[0] {
                found.entry(keys[1]).or_default().push((b, test));
            }
        }
        Conditions { dom, found }
    }

    /// Whether `test` holds in `p`, when `p` is dominated by an arm of a
    /// branch on the same condition (a block reached only from that arm). In
    /// SSA a condition on values defined before the branch holds wherever the
    /// arm dominates. The nearest such branch above `p` in the dominator tree
    /// decides.
    pub fn holds(&self, p: BlockId, test: Test, predecessors: &[Vec<BlockId>]) -> Option<bool> {
        for (d, above) in self.found.get(&test.key())? {
            if *d == p || !self.dom.dominates(*d, p) {
                continue;
            }
            let Some(implied) = above.implies(test) else {
                continue;
            };
            for (arm, holds) in above.targets.into_iter().zip([implied, !implied]) {
                if predecessors[arm.index()] == [*d] && self.dom.dominates(arm, p) {
                    return Some(holds);
                }
            }
        }
        None
    }
}
