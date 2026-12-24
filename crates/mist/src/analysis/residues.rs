//! What whole numbers leave when divided (OPTIMIZE.md O22).
//!
//! A value has a *residue* `(m, r)` when it is always `r` plus a multiple of `m`:
//! `(0, r)` is the constant `r`, and `(1, 0)` any whole number. A counter from 0
//! in steps of 4 is `(4, 0)`, so one more than it leaves 1 when divided by 4 or
//! by 2. Only values whose range keeps them whole and exact have one.

use crate::analysis::fold::integer_of;
use crate::ir::*;
use crate::mlog::OpKind;
use crate::numbers::EXACT_INT;

/// `r` plus a multiple of `m`, with `r` in `0..m` unless `m` is 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Residue {
    pub m: i128,
    pub r: i128,
}

const ANY: Residue = Residue { m: 1, r: 0 };

/// Past this, a product says nothing.
const LARGEST: i128 = 1 << 60;

pub fn gcd(a: i128, b: i128) -> i128 {
    let (mut a, mut b) = (a.abs(), b.abs());
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

impl Residue {
    fn new(m: i128, r: i128) -> Residue {
        if m > LARGEST || r.abs() > LARGEST {
            ANY
        } else if m == 0 {
            Residue { m, r }
        } else {
            Residue {
                m,
                r: r.rem_euclid(m),
            }
        }
    }

    fn join(self, other: Residue) -> Residue {
        Residue::new(gcd(gcd(self.m, other.m), self.r - other.r), self.r)
    }

    /// What it leaves when divided by `d`, if always the same.
    pub fn modulo(self, d: i128) -> Option<i128> {
        (d > 0 && self.m % d == 0).then(|| self.r.rem_euclid(d))
    }

    /// Whether no number is both.
    pub fn is_apart(self, other: Residue) -> bool {
        let g = gcd(self.m, other.m);
        if g == 0 {
            self.r != other.r
        } else {
            (self.r - other.r) % g != 0
        }
    }
}

/// The residues of a function's values.
pub struct Residues {
    /// `None` for a value not reached; `Some(None)` for one without any.
    known: Vec<Option<Option<Residue>>>,
}

impl Residues {
    /// From the ranges on the values of `f`.
    pub fn new(f: &Function) -> Residues {
        let is_exact = |v: ValueId| {
            let range = f[v].range;
            range.is_some_and(|r| r.integer && r.magnitude() <= EXACT_INT)
        };
        let mut found = Residues {
            known: vec![None; f.value_count()],
        };
        for p in f.scalar_params() {
            found.known[p.index()] = Some(is_exact(p).then_some(ANY));
        }
        // Each step only takes a residue to one that says less, by a divisor.
        let mut changed = true;
        while changed {
            changed = false;
            for (_, block) in f.each_block() {
                for i in &block.instrs {
                    for v in i.defs() {
                        let new = if is_exact(v) {
                            found.result(i)
                        } else {
                            Some(None)
                        };
                        changed |= found.lower(v, new);
                    }
                }
                for e in block.terminator.edges() {
                    for (p, a) in f[e.target].params.iter().zip(&e.args) {
                        let new = if is_exact(*p) {
                            found.get(*a)
                        } else {
                            Some(None)
                        };
                        changed |= found.lower(*p, new);
                    }
                }
            }
        }
        found
    }

    fn get(&self, x: Operand) -> Option<Option<Residue>> {
        match x {
            Operand::Value(v) => self.known[v.index()],
            Operand::Undef(_) => None, // never read
            _ => Some(integer_of(x).map(|n| Residue::new(0, n.into()))),
        }
    }

    pub fn of(&self, x: Operand) -> Option<Residue> {
        self.get(x).flatten()
    }

    fn lower(&mut self, v: ValueId, new: Option<Option<Residue>>) -> bool {
        let old = self.known[v.index()];
        let met = match (old, new) {
            (None, x) | (x, None) => x,
            (Some(a), Some(b)) => Some(a.zip(b).map(|(a, b)| a.join(b))),
        };
        self.known[v.index()] = met;
        met != old
    }

    fn result(&self, i: &Instr) -> Option<Option<Residue>> {
        match i {
            Instr::Copy { src, .. } => self.get(*src),
            Instr::Op { kind, args, .. } => {
                let [a, b] = args[..] else {
                    return Some(Some(ANY));
                };
                let (a, b) = (self.get(a)?, self.get(b)?);
                let (Some(a), Some(b)) = (a, b) else {
                    return Some(Some(ANY));
                };
                Some(Some(match kind {
                    OpKind::Add => Residue::new(gcd(a.m, b.m), a.r + b.r),
                    OpKind::Sub => Residue::new(gcd(a.m, b.m), a.r - b.r),
                    // (a.r + a.m·x)(b.r + b.m·y)
                    OpKind::Mul if [a.m, a.r, b.m, b.r].iter().all(|x| x.abs() < 1 << 31) => {
                        let m = gcd(gcd(a.m * b.m, a.m * b.r), a.r * b.m);
                        Residue::new(m, a.r * b.r)
                    }
                    _ => ANY,
                }))
            }
            _ => Some(Some(ANY)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn residues_join_to_what_both_leave() {
        let of = Residue::new;
        assert_eq!(of(0, 3).join(of(0, 7)), of(4, 3));
        assert_eq!(of(4, 0).join(of(0, 6)), of(2, 0));
        assert_eq!(of(0, -1).join(of(0, -1)), of(0, -1));
        assert_eq!(of(4, 3).modulo(2), Some(1));
        assert_eq!(of(4, 3).modulo(8), None);
        assert_eq!(of(0, 7).modulo(5), Some(2));
        assert!(of(4, 3).is_apart(of(6, 0)));
        assert!(!of(4, 3).is_apart(of(3, 0)));
        assert!(of(0, 3).is_apart(of(0, 7)));
    }
}
