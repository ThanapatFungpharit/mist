//! Sparse conditional constant propagation (OPTIMIZE.md §3).
//!
//! Wegman and Zadeck's algorithm, on SSA with block parameters: a value is
//! unknown (not yet reached), a constant, or varying. Only edges that can be
//! taken carry their arguments into a block parameter, so a constant on one
//! side of an `if` folds even if the other side computes something else.
//! Branches whose condition folds become jumps.

use super::Context;
use crate::analysis::dominators::Loop;
use crate::analysis::fold::{bool_of, fold, is_constant, number_of};
use crate::ir::*;
use crate::mlog::OpKind;

#[derive(Clone, Copy, PartialEq)]
enum Lattice {
    Unknown,
    Constant(Operand),
    Varying,
}

use Lattice::{Constant, Unknown, Varying};

impl Lattice {
    fn meet(self, other: Lattice) -> Lattice {
        match (self, other) {
            (Unknown, x) | (x, Unknown) => x,
            _ if self == other => self,
            _ => Varying,
        }
    }
}

struct Propagation<'a> {
    f: &'a Function,
    /// The loop it stays in, for one lap.
    within: Option<&'a Loop>,
    /// What that lap passes back to the header.
    passed: Vec<Lattice>,
    values: Vec<Lattice>,
    is_reached: Vec<bool>,
    /// Whether each edge of each block can be taken.
    is_taken: Vec<[bool; 2]>,
}

/// Propagates constants and folds branches.
pub fn sccp(f: &mut Function, _: &Context) -> bool {
    let mut found = Propagation {
        f,
        within: None,
        passed: Vec::new(),
        values: vec![Unknown; f.value_count()],
        is_reached: vec![false; f.block_count()],
        is_taken: vec![[false; 2]; f.block_count()],
    };
    found.run();
    let Propagation {
        values,
        is_reached,
        is_taken,
        ..
    } = found;

    // Fold branches with one live edge.
    let mut changed = false;
    for k in 0..f.order.len() {
        let b = f.order[k];
        let terminator = &mut f[b].terminator;
        if let Terminator::Branch {
            then, otherwise, ..
        } = terminator
            && is_reached[b.index()]
        {
            let edge = match is_taken[b.index()] {
                [true, false] => then.clone(),
                [false, true] => otherwise.clone(),
                _ => continue,
            };
            *terminator = Terminator::Jump(edge);
            changed = true;
        }
    }

    // Replace values known to be constant.
    let sub: Substitution = (values.into_iter().enumerate())
        .filter_map(|(v, x)| match x {
            Constant(c) => Some((ValueId::from(v), c)),
            Unknown | Varying => None,
        })
        .collect();
    if !sub.is_empty() {
        f.substitute(&sub);
        // The definitions are now unused; dead-code elimination removes the
        // others.
        for k in 0..f.order.len() {
            let b = f.order[k];
            let block = &mut f[b];
            let before = block.instrs.len();
            block.instrs.retain(|i| match i {
                Instr::Op { dest, .. } | Instr::Copy { dest, .. } => !sub.contains_key(dest),
                _ => true,
            });
            changed |= block.instrs.len() != before;
            changed |= block.params.iter().any(|p| sub.contains_key(p));
        }
    }
    f.reorder() || changed
}

/// What one lap of a loop does with what its header's parameters hold.
pub(super) struct Lap {
    /// What it passes back to each, where that is constant.
    pub next: Vec<Option<Operand>>,
    /// The operations and tests it settles.
    pub settled: usize,
}

/// One lap of `l` whose header's parameters hold `state`: a constant, or anything.
pub(super) fn lap(f: &Function, l: &Loop, state: &[Option<Operand>]) -> Lap {
    let mut found = Propagation {
        f,
        within: Some(l),
        passed: vec![Unknown; state.len()],
        values: vec![Varying; f.value_count()],
        is_reached: vec![false; f.block_count()],
        is_taken: vec![[false; 2]; f.block_count()],
    };
    for b in l.blocks() {
        let defined = f[b].instrs.iter().flat_map(Instr::defs);
        for v in f[b].params.iter().copied().chain(defined) {
            found.values[v.index()] = Unknown;
        }
    }
    for (p, x) in f[l.header].params.iter().zip(state) {
        found.values[p.index()] = x.map_or(Varying, Constant);
    }
    found.is_reached[l.header.index()] = true;
    found.settle();
    let is_constant = |x: Lattice| matches!(x, Constant(_));
    let blocks = l.blocks().filter(|b| found.is_reached[b.index()]);
    let settled = blocks.map(|b| {
        let ops = f[b].instrs.iter().flat_map(Instr::defs);
        let is_branch = matches!(f[b].terminator, Terminator::Branch { .. });
        ops.filter(|v| is_constant(found.values[v.index()])).count()
            + usize::from(is_branch && found.is_taken[b.index()] != [true, true])
    });
    let settled = settled.sum();
    let next = found.passed.iter().map(|x| match x {
        Constant(x) => Some(*x),
        Unknown | Varying => None,
    });
    Lap {
        next: next.collect(),
        settled,
    }
}

/// How a loop that runs on constants ends.
pub(super) struct Ended {
    /// The edge it leaves by.
    pub exit: Edge,
    /// The last value of each of its values that is constant.
    pub values: Substitution,
}

/// Runs `l` from `entry`, the edge into it, for at most `steps` instructions:
/// `None` when it takes more, does something, or a branch isn't settled.
pub(super) fn run_loop(f: &Function, l: &Loop, entry: &Edge, steps: usize) -> Option<Ended> {
    let mut found = Propagation {
        f,
        within: None,
        passed: Vec::new(),
        values: vec![Varying; f.value_count()],
        is_reached: Vec::new(),
        is_taken: Vec::new(),
    };
    let mut edge = entry;
    let mut left = steps;
    while l.contains(edge.target) {
        let block = &f[edge.target];
        left = left.checked_sub(block.instrs.len() + 1)?;
        // All at once: an argument may be another of the block's parameters.
        let args: Vec<Lattice> = edge.args.iter().map(|a| found.get(*a)).collect();
        for (p, x) in block.params.iter().zip(args) {
            found.values[p.index()] = x;
        }
        for i in &block.instrs {
            let only_computes = matches!(
                i,
                Instr::Op { .. }
                    | Instr::Copy { .. }
                    | Instr::TextRead { .. }
                    | Instr::Mindustry {
                        effect: Effect::Pure,
                        ..
                    }
            );
            if !only_computes {
                return None;
            }
            for d in i.defs() {
                found.values[d.index()] = found.result(i, f[d].ty);
            }
        }
        let live = found.live_edges(&block.terminator);
        let mut taken = (block.terminator.edges().zip(live)).filter(|(_, is_live)| *is_live);
        edge = taken.next()?.0;
        if taken.next().is_some() {
            return None;
        }
    }
    let values = (found.values.iter().enumerate())
        .filter_map(|(v, x)| match x {
            Constant(c) => Some((ValueId::from(v), *c)),
            Unknown | Varying => None,
        })
        .collect();
    Some(Ended {
        exit: edge.clone(),
        values,
    })
}

impl Propagation<'_> {
    fn run(&mut self) {
        let f = self.f;
        self.is_reached[f.entry().index()] = true;
        for p in f.scalar_params() {
            self.values[p.index()] = Varying;
        }
        self.settle();
    }

    fn settle(&mut self) {
        let mut changed = true;
        while changed {
            changed = false;
            for (b, block) in self.f.each_block() {
                if self.is_reached[b.index()] {
                    changed |= self.visit(b, block);
                }
            }
        }
    }

    fn get(&self, x: Operand) -> Lattice {
        match x {
            Operand::Const(_) | Operand::Symbol(..) => Constant(x),
            Operand::Undef(_) => Unknown,
            Operand::Value(v) => self.values[v.index()],
        }
    }

    /// Takes what is known of `v` down to `new` too.
    fn lower(&mut self, v: ValueId, new: Lattice) -> bool {
        let old = self.values[v.index()];
        self.values[v.index()] = old.meet(new);
        self.values[v.index()] != old
    }

    fn visit(&mut self, b: BlockId, block: &Block) -> bool {
        let mut changed = false;
        for i in &block.instrs {
            for d in i.defs() {
                changed |= self.lower(d, self.result(i, self.f[d].ty));
            }
        }
        let live = self.live_edges(&block.terminator);
        for (n, e) in block.terminator.edges().enumerate() {
            if !live[n] {
                continue;
            }
            if let Some(l) = self.within
                && (e.target == l.header || !l.contains(e.target))
            {
                changed |= !std::mem::replace(&mut self.is_taken[b.index()][n], true);
                if e.target == l.header {
                    for (k, a) in e.args.iter().enumerate() {
                        let met = self.passed[k].meet(self.get(*a));
                        changed |= std::mem::replace(&mut self.passed[k], met) != met;
                    }
                }
                continue;
            }
            if !std::mem::replace(&mut self.is_taken[b.index()][n], true) {
                self.is_reached[e.target.index()] = true;
                changed = true;
            }
            for (p, a) in self.f[e.target].params.iter().zip(&e.args) {
                changed |= self.lower(*p, self.get(*a));
            }
        }
        changed
    }

    fn result(&self, i: &Instr, ty: Scalar) -> Lattice {
        match i {
            Instr::Copy { src, .. } => self.get(*src),
            Instr::Op { kind, args, .. } => match self.op(*kind, args) {
                // `and 1` into a bool (STORAGE.md §5.5).
                Constant(c) if ty == Scalar::Bool => match number_of(c) {
                    Some(x) if x == 0.0 || x == 1.0 => {
                        Constant(Operand::Const(Const::Bool(x == 1.0)))
                    }
                    _ => Constant(c),
                },
                x => x,
            },
            Instr::TextRead { codes, index, .. } => self.character(codes, *index, ty),
            _ => Varying,
        }
    }

    fn op(&self, kind: OpKind, args: &[Operand]) -> Lattice {
        let values: Vec<Lattice> = args.iter().map(|a| self.get(*a)).collect();
        let zero = Constant(Operand::number(0));
        // O4 identities that hold for every number, null included: null reads
        // as 0, and MLOG has no infinity or NaN.
        if kind == OpKind::Sub && args[0].value().is_some() && args[0] == args[1] {
            return zero;
        }
        let is_zero = |x: &Lattice| matches!(x, Constant(c) if number_of(*c) == Some(0.0));
        if kind == OpKind::Mul && values.iter().any(is_zero) {
            return zero;
        }
        if values.contains(&Varying) {
            return Varying;
        }
        let constants: Vec<Operand> = (values.iter())
            .filter_map(|x| match x {
                Constant(c) => Some(*c),
                Unknown | Varying => None,
            })
            .collect();
        if constants.len() != values.len() {
            return Unknown;
        }
        fold(kind, &constants).map_or(Varying, |c| Constant(c.into()))
    }

    /// A character of a constant string at a constant index.
    fn character(&self, codes: &[u16], index: Operand, ty: Scalar) -> Lattice {
        let at = match self.get(index) {
            Unknown => return Unknown,
            Constant(Operand::Const(Const::Number(n))) => n.trunc(),
            Constant(_) | Varying => return Varying,
        };
        let code = usize::try_from(at).ok().and_then(|k| codes.get(k));
        match (code, ty) {
            (Some(code), Scalar::Number) => Constant(Operand::number(*code)),
            (Some(code), Scalar::Bool) => Constant(Operand::Const(Const::Bool(*code != 0))),
            // null, or an enum, whose variants aren't known here.
            _ => Varying,
        }
    }

    /// Which edges can be taken.
    fn live_edges(&self, terminator: &Terminator) -> [bool; 2] {
        let Terminator::Branch {
            cmp, left, right, ..
        } = terminator
        else {
            return [true; 2];
        };
        match (self.get(*left), self.get(*right)) {
            (Unknown, _) | (_, Unknown) => [false; 2],
            (Constant(a), Constant(b)) => {
                debug_assert!(is_constant(a) && is_constant(b));
                match fold(cmp.op(), &[a, b]).and_then(|c| bool_of(c.into())) {
                    Some(holds) => [holds, !holds],
                    None => [true; 2],
                }
            }
            _ => [true; 2],
        }
    }
}
