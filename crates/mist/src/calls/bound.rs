//! Proving a recursion's depth bounded, to drop overflow checks (CALLS.md §6;
//! DOCS §7.3, "Overflow").
//!
//! The proof covers one shape. A self-recursive function `f`, the only one that
//! saves, has a `number` parameter `p` such that:
//!
//! - every call of `f` from outside passes at most `M` for `p` (a constant or a
//!   value whose range says so);
//! - every call of `f` from inside passes `p - c` with a constant `c ≥ 1`;
//! - every call of `f` that saves is reached only through branches showing
//!   `p ≥ L`.
//!
//! `p` then can't be `null` (each argument is a number), an activation at depth
//! `d` has `p ≤ M - c·d`, and one that saves has `p ≥ L`. So at most
//! `⌊(M - L) / c⌋ + 1` saves are active at once, and when that many of the
//! largest fit the stack, no push can overflow.

use super::plan::stacked_returns;
use crate::analysis::calls::CallGraph;
use crate::analysis::dominators::Dominators;
use crate::analysis::ranges::mirrored;
use crate::ir::*;
use crate::mlog::{Cmp, OpKind};

fn number(x: Operand) -> Option<f64> {
    match x {
        Operand::Const(Const::Number(n)) => Some(n.to_f64()),
        _ => None,
    }
}

/// A lower bound on `p` when `left cmp right` holds.
fn lower_bound(cmp: Cmp, left: Operand, right: Operand, p: ValueId) -> Option<f64> {
    let (cmp, bound) = if left == p.into() {
        (cmp, right)
    } else if right == p.into() {
        (mirrored(cmp), left)
    } else {
        return None;
    };
    // Not `equal`: MLOG's has a tolerance, so `p == k` allows p just below k.
    matches!(cmp, Cmp::GreaterThan | Cmp::GreaterThanEq)
        .then(|| number(bound))
        .flatten()
}

/// The largest lower bound on `p` that the branches dominating `b` show, taking
/// each branch edge whose target has it as its only way in.
fn guard(f: &Function, dom: &Dominators, b: BlockId, p: ValueId) -> Option<f64> {
    let mut best = None;
    for d in &dom.rpo {
        let Terminator::Branch {
            cmp,
            left,
            right,
            then,
            otherwise,
        } = &f[*d].terminator
        else {
            continue;
        };
        if then.target == otherwise.target {
            continue;
        }
        for (target, cmp) in [(then.target, *cmp), (otherwise.target, cmp.negate())] {
            if dom.predecessors[target.index()] == [*d]
                && dom.dominates(target, b)
                && let Some(bound) = lower_bound(cmp, *left, *right, p)
            {
                best = Some(best.map_or(bound, |best: f64| best.max(bound)));
            }
        }
    }
    best
}

/// `c` when `arg` is `p - c` (or `p + -c`) with `c ≥ 1`.
fn step(f: &Function, arg: Operand, p: ValueId) -> Option<f64> {
    let (kind, args) = f.instrs().find_map(|i| match i {
        Instr::Op { dest, kind, args } if arg == (*dest).into() => Some((*kind, args)),
        _ => None,
    })?;
    let c = match (kind, &args[..]) {
        (OpKind::Sub, [x, c]) if *x == p.into() => number(*c)?,
        (OpKind::Add, [x, c]) if *x == p.into() => -number(*c)?,
        _ => return None,
    };
    (c >= 1.0).then_some(c)
}

/// The arguments of each call of `f` in `caller`.
fn args_of<'a>(caller: &'a Function, f: &'a Function) -> impl Iterator<Item = &'a [Arg]> {
    caller.instrs().filter_map(|i| match i {
        Instr::Call { function, args, .. } if *function == f.name => Some(&args[..]),
        _ => None,
    })
}

fn scalar(a: Arg) -> Operand {
    match a {
        Arg::Scalar(x) => x,
        Arg::Array(_) => unreachable!("an array passed to a scalar parameter"),
    }
}

/// The most that a call of `f` from outside passes for parameter `n`.
fn outside_max(program: &Program, f: &Function, n: usize) -> Option<f64> {
    let mut most = None;
    for caller in program.each_function().filter(|g| !std::ptr::eq(*g, f)) {
        for args in args_of(caller, f) {
            let arg = scalar(args[n]);
            let hi = match arg {
                Operand::Value(v) => caller[v].range.map(|r| r.hi),
                _ => number(arg),
            };
            let hi = hi.filter(|x| x.is_finite())?;
            most = Some(most.map_or(hi, |most: f64| most.max(hi)));
        }
    }
    most
}

/// The most `save`s of `f` active at once, if the proof applies.
fn depth_bound(program: &Program, f: &Function) -> Option<f64> {
    let dom = Dominators::new(f);
    let saving: Vec<BlockId> = (f.each_block())
        .flat_map(|(b, block)| {
            let pairs = block.instrs.windows(2);
            let saves = pairs.filter(|pair| {
                matches!(pair, [Instr::Save { .. }, Instr::Call { function, .. }]
                    if *function == f.name)
            });
            saves.map(move |_| b)
        })
        .collect();
    let params = f.params.iter().enumerate();
    let mut scalars = params.filter_map(|(n, p)| match p {
        Dest::Value(p) => Some((n, *p)),
        Dest::Array(_) => None,
    });
    scalars.find_map(|(n, p)| {
        let steps: Option<Vec<f64>> = (args_of(f, f))
            .map(|args| step(f, scalar(args[n]), p))
            .collect();
        let step = steps?.into_iter().reduce(f64::min)?;
        let top = outside_max(program, f, n)?;
        let guards: Option<Vec<f64>> = saving.iter().map(|b| guard(f, &dom, *b, p)).collect();
        let low = guards?.into_iter().reduce(f64::min)?;
        Some(if top < low {
            0.0
        } else {
            ((top - low) / step).floor() + 1.0
        })
    })
}

/// The slots of each `save` in `f`.
fn save_slots<'a>(f: &'a Function, arrays: &'a Arrays) -> impl Iterator<Item = u64> + 'a {
    f.instrs().filter_map(|i| match i {
        Instr::Save { saved, .. } => Some(saved.slots(arrays)),
        _ => None,
    })
}

/// Drops the overflow check of every `save` when the proof shows the stack can't
/// overflow. Returns whether it did.
pub(super) fn drop_proven_checks(program: &mut Program) -> bool {
    let Some(stack) = &program.stack else {
        return false;
    };
    let mut saving = (program.functions.values())
        .filter(|f| f.instrs().any(|i| matches!(i, Instr::Save { .. })));
    let (Some(f), None) = (saving.next(), saving.next()) else {
        return false;
    };
    let graph = CallGraph::new(program);
    if (program.functions.keys()).any(|g| *g != f.name && graph.is_same_cycle(f.name, *g)) {
        return false;
    }
    let Some(bound) = depth_bound(program, f) else {
        return false;
    };
    let most = save_slots(f, &program.arrays).max().expect("a save");
    // With returns on the stack, the outermost call pushes one more.
    let outermost = u32::from(!stacked_returns(program).is_empty());
    if bound * most as f64 + f64::from(outermost) > stack.capacity as f64 {
        return false;
    }
    if let Layout::Keyed { category, .. } = stack.layout {
        // Declare only the names the proved depth can reach: each is a line of
        // declarations' worth of code (CODEGEN.md §8).
        let need = (bound as u64 * most).max(1);
        let storage = program.storage.as_mut().expect("storage is selected");
        for name in &storage.content[&category][need as usize..] {
            storage.declared.remove(name);
        }
        program.stack = Some(Stack {
            layout: stack.layout.clone(),
            capacity: need,
            objects: false,
        });
    }
    let name = f.name;
    for b in program.functions[&name].order.clone() {
        for i in &mut program.functions[&name][b].instrs {
            if let Instr::Save { checked, .. } = i {
                *checked = false;
            }
        }
    }
    true
}

/// Drops the overflow check of a `save` that a checked `save` of at least as many
/// slots dominates, in the same function. Saves and restores pair up around each
/// call, so the stack pointer is the same at both: the first check already showed
/// room.
pub(super) fn drop_covered_checks(program: &mut Program) {
    let arrays = &program.arrays;
    for f in program.functions.values_mut() {
        let dom = Dominators::new(f);
        // The block and the slots of each check so far.
        let mut kept: Vec<(BlockId, u64)> = Vec::new();
        for b in dom.preorder() {
            for i in &mut f[b].instrs {
                let Instr::Save { saved, checked } = i else {
                    continue;
                };
                if !*checked {
                    continue;
                }
                let slots = saved.slots(arrays);
                if (kept.iter()).any(|(c, room)| *room >= slots && dom.dominates(*c, b)) {
                    *checked = false;
                } else {
                    kept.push((b, slots));
                }
            }
        }
    }
}
