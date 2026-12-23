//! How many times each block is expected to run, as storage selection weighs
//! accesses: the product of its loops' trips (STORAGE.md M6). Unlike the
//! frequencies of code generation (CODEGEN.md G11), branches don't count.

use rustc_hash::FxHashMap;

use super::dominators::{Dominators, Loop, loops};
use crate::ir::*;
use crate::mlog::OpKind;

/// The trips assumed of a loop whose counter's range isn't known.
const DEFAULT_TRIPS: f64 = 10.0;
const MAX_WEIGHT: f64 = 1e9;

/// Each block's weight, by block.
pub fn block_weights(f: &Function) -> Vec<f64> {
    let mut weights = vec![1.0; f.block_count()];
    let dom = Dominators::new(f);
    let loops = loops(f, &dom);
    if loops.is_empty() {
        return weights;
    }
    let mut sums = FxHashMap::default();
    for (b, block) in f.each_block() {
        for i in &block.instrs {
            if let Instr::Op {
                dest,
                kind: OpKind::Add,
                args,
            } = i
                && let [a, c] = args[..]
            {
                sums.insert(*dest, (b, [a, c]));
            }
        }
    }
    let trips = Trips { f, dom, sums };
    for l in &loops {
        let n = trips.of(l);
        for b in l.blocks() {
            let weight = &mut weights[b.index()];
            *weight = MAX_WEIGHT.min(*weight * n);
        }
    }
    weights
}

struct Trips<'a> {
    f: &'a Function,
    dom: Dominators,
    /// The block and the terms of each sum.
    sums: FxHashMap<ValueId, (BlockId, [Operand; 2])>,
}

impl Trips<'_> {
    /// How many times `l` is expected to run: the span of a counter's range,
    /// divided by its step, or `DEFAULT_TRIPS`. Only the counter the header
    /// tests is used: another parameter's range says little about when the loop
    /// stops (`while p * p <= n` with `p` up to `n`).
    fn of(&self, l: &Loop) -> f64 {
        let header = &self.f[l.header];
        let Terminator::Branch { left, right, .. } = header.terminator else {
            return DEFAULT_TRIPS;
        };
        for (x, bound) in [(left, right), (right, left)] {
            let Some(k) = x
                .value()
                .and_then(|v| header.params.iter().position(|p| *p == v))
            else {
                continue;
            };
            let counter = header.params[k];
            let Some(span) = self.span(l, counter, k, bound) else {
                continue;
            };
            let steps: Option<Vec<f64>> = (l.latches.iter())
                .filter_map(|b| match &self.f[*b].terminator {
                    Terminator::Jump(back) if back.target == l.header => Some(back.args[k]),
                    _ => None,
                })
                .map(|next| self.step(l, counter, next))
                .collect();
            if let Some(least) = steps.and_then(|s| s.into_iter().reduce(f64::min)) {
                return (span / least).max(1.0);
            }
        }
        DEFAULT_TRIPS
    }

    /// How far counter `x` (header parameter `k`) can move: its range, or, with
    /// none (as for a counter strength reduction made), from its constant start
    /// to the constant it is compared with.
    fn span(&self, l: &Loop, x: ValueId, k: usize, bound: Operand) -> Option<f64> {
        if let Some(r) = self.f[x].range
            && (r.hi - r.lo).is_finite()
        {
            return Some(r.hi - r.lo);
        }
        let edge = l.entry(self.f, &self.dom)?;
        let start = literal(self.f.edge(edge).args[k])?;
        let span = (literal(bound)? - start).abs();
        span.is_finite().then_some(span)
    }

    /// The least `c` of `next = x + c`, when it is positive: a constant, or a
    /// value whose range is known.
    fn step(&self, l: &Loop, x: ValueId, next: Operand) -> Option<f64> {
        let (b, [a, c]) = self.sums.get(&next.value()?)?;
        let x = Operand::Value(x);
        if !l.contains(*b) || (*a != x && *c != x) {
            return None;
        }
        let c = if *a == x { *c } else { *a };
        let least = match c {
            Operand::Value(v) => self.f[v].range?.lo,
            _ => literal(c)?,
        };
        (least > 0.0).then_some(least)
    }
}

/// The number `x` is, if it is a constant one.
fn literal(x: Operand) -> Option<f64> {
    match x {
        Operand::Const(Const::Number(n)) => Some(n.to_f64()),
        _ => None,
    }
}
