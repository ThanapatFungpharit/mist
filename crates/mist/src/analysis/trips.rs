//! How many times a loop runs, where that is constant.

use super::dominators::{Dominators, Loop};
use super::fold::{bool_of, fold, number_of};
use crate::ir::*;
use crate::mlog::OpKind;

/// The most iterations counted.
pub const MAX_TRIPS: usize = 256;

/// The number of times the loop's body runs, when the header's test is on a
/// counter that enters as a constant and steps by a constant on every back
/// edge. `None` when it isn't known or exceeds `MAX_TRIPS`.
pub fn trip_count(f: &Function, dom: &Dominators, l: &Loop) -> Option<usize> {
    let header = &f[l.header];
    let Terminator::Branch {
        cmp,
        left,
        right,
        then,
        otherwise,
    } = &header.terminator
    else {
        return None;
    };
    let stays = l.contains(then.target);
    if !header.instrs.is_empty() || stays == l.contains(otherwise.target) {
        return None;
    }
    let is_number = |x: Operand| number_of(x).is_some();
    let place = |x: Operand| header.params.iter().position(|p| x == Operand::Value(*p));
    let (k, bound, is_swapped) = match (place(*left), place(*right)) {
        (Some(k), _) if is_number(*right) => (k, *right, false),
        (_, Some(k)) if is_number(*left) => (k, *left, true),
        _ => return None,
    };
    let counter = Operand::Value(header.params[k]);
    let start = f.edge(l.entry(f, dom)?).args[k];
    if !is_number(start) {
        return None;
    }

    let mut step: Option<(OpKind, Operand)> = None;
    for latch in &l.latches {
        for e in f[*latch].terminator.edges() {
            if e.target != l.header {
                continue;
            }
            let next = e.args[k].value()?;
            let this = l.blocks().flat_map(|b| &f[b].instrs).find_map(|i| match i {
                Instr::Op { dest, kind, args } if *dest == next => Some((*kind, &args[..])),
                _ => None,
            });
            let Some((kind @ (OpKind::Add | OpKind::Sub), [x, by])) = this else {
                return None;
            };
            if *x != counter || !is_number(*by) || step.is_some_and(|s| s != (kind, *by)) {
                return None;
            }
            step = Some((kind, *by));
        }
    }
    let (kind, by) = step?;

    let mut value = start;
    for n in 0..=MAX_TRIPS {
        let args = if is_swapped {
            [bound, value]
        } else {
            [value, bound]
        };
        if bool_of(fold(cmp.op(), &args)?.into())? != stays {
            return Some(n);
        }
        value = fold(kind, &[value, by])?.into();
    }
    None
}
