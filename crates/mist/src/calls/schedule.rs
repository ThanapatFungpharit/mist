//! The order of a block's instructions, so that helpers run at the same time as
//! each other and as the program (CALLS.md C7, C8).

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use rustc_hash::{FxHashMap, FxHashSet};

use super::remote::{READ, WAIT, WRITE, is_protocol, is_pure, may_stop};
use crate::intern::Name;
use crate::ir::*;

/// In each block, starts every helper as early as the arguments allow and waits
/// for it as late as its results allow. Calls to `free` functions move too: before
/// inlining, so that what is inlined runs while the helpers do.
pub fn schedule(program: &mut Program, free: &FxHashSet<Name>) {
    for f in program.each_function_mut() {
        for k in 0..f.order.len() {
            let b = f.order[k];
            let instrs = &mut f[b].instrs;
            let is_step = |i: &Instr| matches!(role(i, free), Role::Start(_) | Role::Finish(_));
            if instrs.iter().any(is_step) {
                *instrs = scheduled(std::mem::take(instrs), free);
            }
        }
    }
}

/// The functions whose calls [`schedule`] may move past waits and prints: they
/// touch nothing but their scalar arguments (as functions on helpers do, C7),
/// through everything they call, and can't stop, so running one earlier changes
/// nothing anyone sees (C8).
pub fn movable(program: &Program) -> FxHashSet<Name> {
    (program.functions.keys().copied())
        .filter(|name| is_pure(program, *name) && !may_stop(program, *name))
        .collect()
}

/// What an instruction is to the schedule, with the helper it talks to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    /// A step of starting a remote call.
    Start(Operand),
    /// A step of finishing one.
    Finish(Operand),
    /// A call, which may talk to any helper.
    Barrier,
    /// A call to a `free` function.
    Free,
    Other,
}

impl Role {
    /// Of the instructions that may come next, starts go first and finishes last.
    fn rank(self) -> u8 {
        match self {
            Role::Start(_) => 0,
            Role::Barrier | Role::Free | Role::Other => 1,
            Role::Finish(_) => 2,
        }
    }
}

fn role(i: &Instr, free: &FxHashSet<Name>) -> Role {
    match i {
        Instr::Call { function, .. } if free.contains(function) => Role::Free,
        Instr::Call { .. } => Role::Barrier,
        Instr::Mindustry { name, args, .. } => match &args[..] {
            [processor, ..] if *name == WAIT => Role::Finish(*processor),
            [processor, Operand::Const(Const::Str(variable)), ..] if is_protocol(*variable) => {
                if *name == WRITE {
                    Role::Start(*processor)
                } else if *name == READ {
                    Role::Finish(*processor)
                } else {
                    Role::Other
                }
            }
            _ => Role::Other,
        },
        _ => Role::Other,
    }
}

/// Whether `i` only computes its results, so it can go anywhere its operands are.
fn is_pure_instr(i: &Instr) -> bool {
    matches!(
        i,
        Instr::Op { .. }
            | Instr::Copy { .. }
            | Instr::Mindustry {
                effect: Effect::Pure,
                ..
            }
    )
}

/// Whether `i` works on the processor's own text buffer, which nothing sees until
/// `printflush`.
fn is_buffered(i: &Instr) -> bool {
    matches!(i, Instr::Mindustry { name, .. } if *name == "print" || *name == "format")
}

/// Which instructions must come before which.
struct Order {
    after: Vec<Vec<usize>>,
    /// How many instructions each waits for.
    waiting: Vec<usize>,
    /// The last ordered instruction a `free` call may not pass.
    last_hard: Option<usize>,
    /// The `free` calls since then.
    passing: Vec<usize>,
}

impl Order {
    fn edge(&mut self, a: usize, b: usize) {
        self.after[a].push(b);
        self.waiting[b] += 1;
    }

    fn hard(&mut self, k: usize) {
        for j in std::mem::take(&mut self.passing) {
            self.edge(j, k);
        }
        self.last_hard = Some(k);
    }
}

/// `instrs` in an order that keeps each value after its definition, every
/// instruction that touches the world, an array or the stack in its order, and
/// each helper's steps in their order; among the instructions that may come next,
/// starts go first and finishes last.
///
/// A call to a function in `free` ([`movable`]) computes only its results, but may
/// run forever: it stays in order with the world, except for `print` and
/// `format`, which only fill the text buffer, and so it may run while a helper
/// does, before a wait and what prints its result.
pub(super) fn scheduled(instrs: Vec<Instr>, free: &FxHashSet<Name>) -> Vec<Instr> {
    let count = instrs.len();
    let mut order = Order {
        after: vec![Vec::new(); count],
        waiting: vec![0; count],
        last_hard: None,
        passing: Vec::new(),
    };
    let roles: Vec<Role> = instrs.iter().map(|i| role(i, free)).collect();
    let mut defined: FxHashMap<ValueId, usize> = FxHashMap::default();
    let mut last_ordered = None;
    let mut last_on: FxHashMap<Operand, usize> = FxHashMap::default();
    let mut barrier = None;
    for (k, i) in instrs.iter().enumerate() {
        i.for_each_use(|x| {
            if let Some(j) = x.value().and_then(|v| defined.get(&v)) {
                order.edge(*j, k);
            }
        });
        match roles[k] {
            Role::Barrier => {
                let mut before: Vec<usize> = last_on.values().copied().collect();
                before.extend(last_ordered);
                before.sort_unstable();
                before.dedup();
                for j in before {
                    order.edge(j, k);
                }
                last_on.values_mut().for_each(|last| *last = k);
                last_ordered = Some(k);
                barrier = Some(k);
                order.hard(k);
            }
            Role::Start(processor) | Role::Finish(processor) => {
                if let Some(j) = last_on.insert(processor, k).or(barrier) {
                    order.edge(j, k);
                }
            }
            Role::Free => {
                if let Some(j) = order.last_hard {
                    order.edge(j, k);
                }
                order.passing.push(k);
            }
            Role::Other if is_pure_instr(i) => {}
            Role::Other => {
                if let Some(j) = last_ordered {
                    order.edge(j, k);
                }
                last_ordered = Some(k);
                if !is_buffered(i) {
                    order.hard(k);
                }
            }
        }
        defined.extend(i.defs().map(|d| (d, k)));
    }
    let entry = |k: usize| Reverse((roles[k].rank(), k));
    let mut ready: BinaryHeap<_> = (0..count)
        .filter(|k| order.waiting[*k] == 0)
        .map(entry)
        .collect();
    let mut left: Vec<Option<Instr>> = instrs.into_iter().map(Some).collect();
    let mut out = Vec::with_capacity(count);
    while let Some(Reverse((_, k))) = ready.pop() {
        out.extend(left[k].take());
        for j in &order.after[k] {
            order.waiting[*j] -= 1;
            if order.waiting[*j] == 0 {
                ready.push(entry(*j));
            }
        }
    }
    assert_eq!(out.len(), count, "a cycle in a block");
    out
}
