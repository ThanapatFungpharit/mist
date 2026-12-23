//! Recursive tail calls as loops (CALLS.md §4, C3).
//!
//! A call of a function to itself, followed directly by a `return` of the
//! call's results in order, becomes a jump back to the start of the body. The
//! old entry block becomes a loop header whose parameters stand for the
//! function's parameters, and a new entry block jumps to it.

use crate::ir::*;

/// What leaving `b` returns, if it returns right away: a `return`, or a jump to a
/// block that only returns, seen through its parameters.
fn returned(f: &Function, b: BlockId) -> Option<Vec<Arg>> {
    match &f[b].terminator {
        Terminator::Return(values) => Some(values.clone()),
        Terminator::Jump(edge) => {
            let target = &f[edge.target];
            let Terminator::Return(values) = &target.terminator else {
                return None;
            };
            let passed = bind(&target.params, &edge.args);
            let through = |v: &Arg| match v {
                Arg::Scalar(x) => Arg::Scalar(replaced(&passed, *x)),
                Arg::Array(_) => *v,
            };
            (target.instrs.is_empty()).then(|| values.iter().map(through).collect())
        }
        _ => None,
    }
}

/// Whether `b` ends with a tail call: a call is its last instruction, and leaving
/// the block returns exactly its results.
pub(super) fn ends_with_tail_call(f: &Function, b: BlockId) -> bool {
    let Some(Instr::Call { dests, .. }) = f[b].instrs.last() else {
        return false;
    };
    let is_result = |(v, d): (&Arg, &Dest)| match (v, d) {
        (Arg::Scalar(Operand::Value(v)), Dest::Value(d)) => v == d,
        (Arg::Array(a), Dest::Array(b)) => a == b,
        _ => false,
    };
    returned(f, b).is_some_and(|values| {
        values.len() == dests.len() && values.iter().zip(dests).all(is_result)
    })
}

/// The scalars that `b` passes to the function itself, if it ends with such a
/// tail call. Arrays can't be rebound: each must be passed on in place.
fn self_tail_call(f: &Function, b: BlockId) -> Option<Vec<Operand>> {
    let Some(Instr::Call { function, args, .. }) = f[b].instrs.last() else {
        return None;
    };
    if *function != f.name || !ends_with_tail_call(f, b) {
        return None;
    }
    let mut scalars = Vec::new();
    for (a, p) in args.iter().zip(&f.params) {
        match (a, p) {
            (Arg::Scalar(x), Dest::Value(_)) => scalars.push(*x),
            (Arg::Array(a), Dest::Array(p)) if a == p => {}
            _ => return None,
        }
    }
    Some(scalars)
}

/// Turns `f`'s tail calls to itself into a loop. Returns whether `f` changed.
pub(super) fn tail_loops(f: &mut Function) -> bool {
    let calls: Vec<BlockId> = (f.order.iter().copied())
        .filter(|b| self_tail_call(f, *b).is_some())
        .collect();
    if calls.is_empty() {
        return false;
    }
    let header = f.entry();
    let params: Vec<ValueId> = f.scalar_params().collect();
    let fresh: Vec<ValueId> = params.iter().map(|p| f.add_value(f[*p])).collect();
    let operands = |values: &[ValueId]| values.iter().map(|v| (*v).into()).collect::<Vec<_>>();
    f.substitute(&bind(&params, &operands(&fresh)));
    f[header].params = fresh;
    for b in calls {
        let args = self_tail_call(f, b).expect("a tail call");
        f[b].instrs.pop();
        f[b].terminator = Terminator::Jump(Edge {
            target: header,
            args,
        });
    }
    let entry = f.add_block(Block {
        terminator: Terminator::Jump(Edge {
            target: header,
            args: operands(&params),
        }),
        ..Block::default()
    });
    f.order.insert(0, entry);
    true
}
