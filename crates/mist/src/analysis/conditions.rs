//! What the branches on the way to a block settle (OPTIMIZE.md O9).

use std::cmp::{Ordering, Reverse};

use rustc_hash::FxHashMap;

use super::dominators::Dominators;
use super::fold::number_of;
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

    /// What `self` holding, or not, says about `other`: also of another ordered
    /// comparison of the same operands, or of the same value with another
    /// constant. `x < 0.25` settles `x >= 0.75`. These read `null` as 0, both
    /// alike.
    pub fn settles(self, holds: bool, other: Test) -> Option<bool> {
        if let Some(implied) = self.implies(other) {
            return Some(implied == holds);
        }
        let cmp = if holds { self.cmp } else { self.cmp.negate() };
        let known = Test { cmp, ..self };
        [known, known.mirrored()].into_iter().find_map(|t| {
            [other, other.mirrored()].into_iter().find_map(|o| {
                if t.left != o.left {
                    return None;
                }
                // Where the bound of `t` lies from that of `o`.
                let place = if t.right == o.right {
                    Ordering::Equal
                } else {
                    number_of(t.right)?.partial_cmp(&number_of(o.right)?)?
                };
                let ((is_up, is_closed), (is_other_up, is_other_closed)) =
                    (side(t.cmp)?, side(o.cmp)?);
                // Further along the way `t` goes than the bound of `o`.
                let further = if is_up { place } else { place.reverse() };
                let (is_inside, is_apart) = match further {
                    Ordering::Greater => (true, true),
                    Ordering::Equal => (
                        is_other_closed || !is_closed,
                        !(is_closed && is_other_closed),
                    ),
                    Ordering::Less => (false, false),
                };
                if is_up == is_other_up {
                    is_inside.then_some(true)
                } else {
                    is_apart.then_some(false)
                }
            })
        })
    }
}

/// The numbers on one side of a bound that `x cmp bound` holds for: whether they
/// are above it, and whether it is one of them. `equal` has a tolerance, so it
/// gives no such side.
fn side(cmp: Cmp) -> Option<(bool, bool)> {
    match cmp {
        Cmp::LessThan => Some((false, false)),
        Cmp::LessThanEq => Some((false, true)),
        Cmp::GreaterThan => Some((true, false)),
        Cmp::GreaterThanEq => Some((true, true)),
        Cmp::Equal | Cmp::NotEqual => None,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mlog::Value;

    /// Each answer is what every number, and `null`, gives; and nothing that
    /// ordered comparisons with constants settle is missed.
    #[test]
    fn one_test_settles_another() {
        let mut f = Function::new("f".into());
        let x: Operand = f.new_value(Scalar::Number).into();
        let blocks = [0, 1].map(|_| f.add_block(Block::default()));
        let number = |n: i64| Operand::number(n);
        let samples = [Value::Null, Value::Number(-1.0)]
            .into_iter()
            .chain((0..=8).map(|n| Value::Number(f64::from(n) / 2.0 - 1e-7)))
            .chain((0..=8).map(|n| Value::Number(f64::from(n) / 2.0)));
        let samples: Vec<Value> = samples.collect();
        let test = |cmp, c, is_flipped| Test {
            cmp: if is_flipped { mirrored(cmp) } else { cmp },
            left: if is_flipped { number(c) } else { x },
            right: if is_flipped { x } else { number(c) },
            targets: blocks,
        };
        let evaluate = |test: Test, v: Value| {
            let of = |o: Operand| number_of(o).map_or(v, Value::Number);
            test.cmp.holds(of(test.left), of(test.right))
        };
        for (a, b) in (Cmp::ALL.iter()).flat_map(|a| Cmp::ALL.iter().map(|b| (*a, *b))) {
            for (c, d) in (0..4).flat_map(|c| (0..4).map(move |d| (c, d))) {
                for (flip, holds) in [(false, true), (false, false), (true, true), (true, false)] {
                    let (first, second) = (test(a, c, flip), test(b, d, !flip));
                    let left = samples.iter().filter(|v| evaluate(first, **v) == holds);
                    let mut seen: Vec<bool> = left.map(|v| evaluate(second, *v)).collect();
                    seen.dedup();
                    let settled = first.settles(holds, second);
                    let context = format!("{a:?} {c} is {holds}, {b:?} {d}: {seen:?}");
                    if let Some(settled) = settled {
                        assert!(seen.iter().all(|s| *s == settled), "{context}");
                    } else if side(a).is_some() && side(b).is_some() {
                        assert_ne!(seen.len(), 1, "{context}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_strict_test_settles_one_of_the_same_values() {
        let mut f = Function::new("f".into());
        let [left, right] = [0, 1].map(|_| Operand::from(f.new_value(Scalar::Number)));
        let targets = [0, 1].map(|_| f.add_block(Block::default()));
        let test = |cmp| Test {
            cmp,
            left,
            right,
            targets,
        };
        let less = test(Cmp::LessThan);
        assert_eq!(less.settles(true, test(Cmp::LessThanEq)), Some(true));
        assert_eq!(less.settles(true, test(Cmp::GreaterThan)), Some(false));
        assert_eq!(less.settles(false, test(Cmp::LessThanEq)), None);
        // Close numbers are `equal`, and one may still be less.
        assert_eq!(less.settles(true, test(Cmp::Equal)), None);
    }
}
