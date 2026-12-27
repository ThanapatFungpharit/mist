//! Functions that call themselves in one place, as two loops (CALLS.md C11).
//!
//! The first loop goes down: it runs the body up to the call, and starts it again with
//! the call's arguments. Where the body returns without a call, the second loop goes up:
//! it runs what follows each call, until it is back at the call from outside. No stack
//! keeps what a call needs after it, so all of that must come from the parameters that
//! the call passes on, unchanged or a constant whole number away: going up undoes each
//! step. A parameter that steps also tells how deep the call is; without one, a counter
//! does.

use rustc_hash::FxHashMap;

use super::plan::is_alone;
use super::steps::{Passed, Whole, passed};
use crate::analysis::calls::CallGraph;
use crate::analysis::dominators::Dominators;
use crate::analysis::liveness::Liveness;
use crate::intern::Name;
use crate::ir::*;
use crate::mlog::{Cmp, OpKind};

/// How many instructions may compute again what a call needs after it, besides two for
/// each value: a push and a pop take two each, and those of the return address go too.
const FREE: usize = 4;

/// Turns each function that calls itself in one place into two loops, where what it needs
/// after the call can be computed again. Returns whether it found one.
pub(super) fn two_loops(program: &mut Program) -> bool {
    let graph = CallGraph::new(program);
    let names: Vec<Name> = program.functions.keys().copied().collect();
    let mut changed = false;
    for name in names {
        if !graph.recursive.contains(&name) || !is_alone(program, &graph, name) {
            continue;
        }
        let whole = Whole::new(program);
        let f = &program.functions[&name];
        if let Some(plan) = Plan::find(f, &whole) {
            plan.apply(&mut program.functions[&name]);
            changed = true;
        }
    }
    changed
}

/// How a function becomes two loops.
struct Plan {
    /// The block with the call, and the call's number there.
    call: (BlockId, usize),
    /// How the call passes on each parameter, by its number.
    passed: Vec<Passed>,
    /// The numbers of the parameters that step and are needed going up, the one that
    /// tells the depth first.
    steps: Vec<usize>,
    /// What computes the other values needed after the call, in order.
    again: Vec<Instr>,
}

impl Plan {
    fn find(f: &Function, whole: &Whole) -> Option<Plan> {
        let mut calls = f.each_block().flat_map(|(b, block)| {
            let own = |i: &Instr| matches!(i, Instr::Call { function, .. } if *function == f.name);
            let found = block.instrs.iter().enumerate().filter(move |(_, i)| own(i));
            found.map(move |(n, i)| ((b, n), i))
        });
        let ((b, n), call) = calls.next()?;
        if calls.next().is_some() {
            return None;
        }
        let Instr::Call { dests, args, .. } = call else {
            unreachable!("a call");
        };
        // Arrays are storage, which every activation would share.
        let params: Vec<ArrayId> = f.array_params().collect();
        let is_shared = |i: &Instr| {
            let mut is_shared = true;
            i.for_each_array(|a| is_shared &= params.contains(&a));
            is_shared
        };
        let keeps_place = f.params.iter().zip(args).all(|(p, a)| match (p, a) {
            (Dest::Array(p), Arg::Array(a)) => p == a,
            _ => true,
        });
        if !keeps_place
            || !f.instrs().all(is_shared)
            || dests.iter().any(|d| matches!(d, Dest::Array(_)))
            || f.results.iter().any(|r| matches!(r, Shape::Array(_)))
            || reaches(f, b, b)
        {
            return None;
        }

        let dom = Dominators::new(f);
        let mut needed = Liveness::new(f, &dom).after_each(f, b)[n].clone();
        call.defs().for_each(|d| {
            needed.remove(d.index());
        });
        let passed = passed(f, args);
        let mut plan = Plan {
            call: (b, n),
            passed,
            steps: Vec::new(),
            again: Vec::new(),
        };
        let budget = 2 * needed.len() + FREE;
        let makers: FxHashMap<ValueId, &Instr> = (f.instrs())
            .flat_map(|i| i.defs().map(move |d| (d, i)))
            .collect();
        let is_unwritten = !f.instrs().any(|i| {
            matches!(i, Instr::Store { .. } | Instr::CopyArray { .. })
                || matches!(i, Instr::Call { function, .. } if *function != f.name)
        });
        let mut found = Again {
            f,
            whole,
            makers,
            is_unwritten,
            budget,
            done: Vec::new(),
        };
        for v in needed.iter() {
            found.value(&mut plan, v.into())?;
        }
        for v in elements_kept(f, (b, n)) {
            found.value(&mut plan, v)?;
        }
        if plan.steps.is_empty() {
            let numbers = 0..f.params.len();
            let step = numbers.into_iter().find(|k| match f.params[*k] {
                Dest::Value(p) => {
                    whole.contains(f, p) && matches!(plan.passed[*k], Passed::Step(_))
                }
                Dest::Array(_) => false,
            });
            plan.steps.extend(step);
        }
        Some(plan)
    }

    fn apply(self, f: &mut Function) {
        let (b, n) = self.call;
        // Split the block after the call.
        let after = f[b].instrs.split_off(n + 1);
        let Some(Instr::Call { dests, args, .. }) = f[b].instrs.pop() else {
            unreachable!("the call");
        };
        let results = dests.iter().filter_map(|d| match d {
            Dest::Value(v) => Some(*v),
            Dest::Array(_) => None,
        });
        let results: Vec<ValueId> = results.collect();
        let end = std::mem::replace(&mut f[b].terminator, Terminator::Unreachable);
        let rest = f.add_block(Block {
            params: results.clone(),
            instrs: after,
            terminator: end,
        });

        // What follows the call is a copy: the way down may share its blocks.
        let mut blocks = vec![rest];
        let mut k = 0;
        while let Some(block) = blocks.get(k).copied() {
            k += 1;
            for s in f[block].successors().collect::<Vec<_>>() {
                if !blocks.contains(&s) {
                    blocks.push(s);
                }
            }
        }
        let copies = f.clone_blocks(&blocks);
        let place: FxHashMap<BlockId, BlockId> =
            blocks.iter().copied().zip(copies.iter().copied()).collect();
        for c in &copies {
            for e in f[*c].terminator.edges_mut() {
                e.target = place[&e.target];
            }
        }

        // Down: the old entry block heads the loop, with the parameters of each call.
        let header = f.entry();
        let given: Vec<ValueId> = f.scalar_params().collect();
        let fresh: Vec<ValueId> = given.iter().map(|p| renewed(f, *p)).collect();
        let down: Substitution = bind(&given, &operands(&fresh));
        let way_down: Vec<BlockId> = f.order.clone();
        for block in &way_down {
            for i in &mut f[*block].instrs {
                i.map_uses(|x| replaced(&down, x));
            }
            f[*block].terminator.map_uses(|x| replaced(&down, x));
        }
        let mut heads = fresh.clone();
        let mut enter = operands(&given);
        let mut again: Vec<Operand> = (args.iter())
            .filter_map(|a| match a {
                Arg::Scalar(x) => Some(replaced(&down, *x)),
                Arg::Array(_) => None,
            })
            .collect();
        // How deep the call is, where no parameter says so.
        let depth = self.steps.is_empty().then(|| f.new_value(Scalar::Number));
        if let Some(depth) = depth {
            heads.push(depth);
            enter.push(Operand::number(0));
            let deeper = f.new_value(Scalar::Number);
            f[b].instrs.push(Instr::Op {
                dest: deeper,
                kind: OpKind::Add,
                args: vec![depth.into(), Operand::number(1)],
            });
            again.push(deeper.into());
        }
        f[header].params = heads;
        f[b].terminator = Terminator::Jump(Edge {
            target: header,
            args: again,
        });

        // Up: the results, and what steps.
        let scalar = |k: usize| {
            let before = f.params[..k].iter();
            before.filter(|p| matches!(p, Dest::Value(_))).count()
        };
        let steps: Vec<(usize, i64)> = (self.steps.iter())
            .map(|k| match self.passed[*k] {
                Passed::Step(c) => (scalar(*k), c),
                _ => unreachable!("a parameter that steps"),
            })
            .collect();
        let back: Vec<ValueId> = results.iter().map(|r| renewed(f, *r)).collect();
        let at: Vec<ValueId> = match depth {
            Some(_) => vec![f.new_value(Scalar::Number)],
            None => steps.iter().map(|(k, _)| renewed(f, given[*k])).collect(),
        };
        let leave = f.add_block(Block {
            terminator: Terminator::Return(operands(&back).into_iter().map(Arg::Scalar).collect()),
            ..Block::default()
        });
        // One call up: its parameters, then what else it needs.
        let mut undone = Substitution::default();
        let mut instrs = Vec::new();
        let mut before = Vec::new();
        let by: Vec<i64> = match depth {
            Some(_) => vec![1],
            None => steps.iter().map(|(_, c)| *c).collect(),
        };
        for (p, c) in at.iter().zip(&by) {
            let dest = f.new_value(Scalar::Number);
            instrs.push(Instr::Op {
                dest,
                kind: OpKind::Sub,
                args: vec![(*p).into(), Operand::number(*c)],
            });
            before.push(Operand::from(dest));
        }
        for ((k, _), x) in steps.iter().zip(&before) {
            undone.insert(given[*k], *x);
        }
        for i in &self.again {
            let mut i = i.clone();
            i.map_uses(|x| replaced(&undone, x));
            i.for_each_def_mut(|d| {
                let new = renewed(f, *d);
                undone.insert(*d, new.into());
                *d = new;
            });
            instrs.push(i);
        }
        let up = f.add_block(Block {
            params: Vec::new(),
            instrs,
            terminator: Terminator::Jump(Edge {
                target: copies[0],
                args: operands(&back),
            }),
        });
        let top = match depth {
            Some(_) => Operand::number(0),
            None => given[steps[0].0].into(),
        };
        let turn = f.add_block(Block {
            params: back.iter().chain(&at).copied().collect(),
            instrs: Vec::new(),
            terminator: Terminator::Branch {
                cmp: Cmp::Equal,
                left: at[0].into(),
                right: top,
                then: Edge::to(leave),
                otherwise: Edge::to(up),
            },
        });
        for c in &copies {
            for i in &mut f[*c].instrs {
                i.map_uses(|x| replaced(&undone, x));
            }
            f[*c].terminator.map_uses(|x| replaced(&undone, x));
        }

        // Each return goes up instead.
        let reached: Vec<Operand> = match depth {
            Some(depth) => vec![depth.into()],
            None => steps.iter().map(|(k, _)| fresh[*k].into()).collect(),
        };
        for (blocks, depth) in [(&way_down, &reached), (&copies, &before)] {
            for block in blocks {
                let Terminator::Return(values) = &f[*block].terminator else {
                    continue;
                };
                let values = values.iter().map(|v| match v {
                    Arg::Scalar(x) => *x,
                    Arg::Array(_) => unreachable!("only scalars are returned"),
                });
                let args = values.chain(depth.iter().copied()).collect();
                f[*block].terminator = Terminator::Jump(Edge { target: turn, args });
            }
        }
        let entry = f.add_block(Block {
            terminator: Terminator::Jump(Edge {
                target: header,
                args: enter,
            }),
            ..Block::default()
        });
        f.order.insert(0, entry);
        f.order.extend(copies);
        f.order.extend([turn, up, leave]);
        f.reorder();
    }
}

/// A new value like `v`, of which no range is known.
fn renewed(f: &mut Function, v: ValueId) -> ValueId {
    let like = f[v];
    f.add_value(Value {
        range: None,
        ..like
    })
}

fn operands(values: &[ValueId]) -> Vec<Operand> {
    values.iter().map(|v| (*v).into()).collect()
}

/// The element references made before the call at `(b, n)` that are used after it. No
/// variable holds one, so liveness has only their indices: a load or a store reads those
/// where it stands, which going up is another call's.
fn elements_kept(f: &Function, (b, n): (BlockId, usize)) -> Vec<ValueId> {
    let later: Vec<BlockId> = (f.order.iter().copied())
        .filter(|c| *c != b && reaches(f, b, *c))
        .collect();
    let blocks = later.iter().flat_map(|c| &f[*c].instrs);
    let after: Vec<&Instr> = f[b].instrs[n + 1..].iter().chain(blocks).collect();
    let mut kept = Vec::new();
    for x in after.iter().flat_map(|i| i.uses()) {
        if let Operand::Value(v) = x
            && f[v].ty == Scalar::ElemRef
            && !kept.contains(&v)
            && !after.iter().any(|i| i.defs().any(|d| d == v))
        {
            kept.push(v);
        }
    }
    kept
}

/// Whether some way out of `from` comes to `to`.
pub(super) fn reaches(f: &Function, from: BlockId, to: BlockId) -> bool {
    let mut seen = vec![false; f.block_count()];
    let mut work: Vec<BlockId> = f[from].successors().collect();
    while let Some(b) = work.pop() {
        if b == to {
            return true;
        }
        if !std::mem::replace(&mut seen[b.index()], true) {
            work.extend(f[b].successors());
        }
    }
    false
}

/// Finds what computes the values needed after the call from the parameters.
struct Again<'a> {
    f: &'a Function,
    whole: &'a Whole,
    makers: FxHashMap<ValueId, &'a Instr>,
    /// Whether nothing in the function writes an array: a load then gives the same later.
    is_unwritten: bool,
    /// How many more instructions it may take.
    budget: usize,
    done: Vec<ValueId>,
}

impl Again<'_> {
    fn value(&mut self, plan: &mut Plan, v: ValueId) -> Option<()> {
        if self.done.contains(&v) {
            return Some(());
        }
        self.done.push(v);
        let param = self.f.params.iter().position(|p| *p == Dest::Value(v));
        if let Some(k) = param {
            return match plan.passed[k] {
                Passed::Same => Some(()),
                Passed::Step(_) if self.whole.contains(self.f, v) => {
                    plan.steps.push(k);
                    Some(())
                }
                _ => None,
            };
        }
        let i = *self.makers.get(&v)?;
        let is_pure = match i {
            Instr::Op { .. }
            | Instr::Copy { .. }
            | Instr::TextRead { .. }
            | Instr::Elem { .. }
            | Instr::Mindustry {
                effect: Effect::Pure,
                ..
            } => true,
            Instr::Load { .. } => self.is_unwritten,
            _ => false,
        };
        self.budget = self.budget.checked_sub(1)?;
        if !is_pure {
            return None;
        }
        for x in i.uses() {
            if let Operand::Value(x) = x {
                self.value(plan, x)?;
            }
        }
        let mut i = i.clone();
        if let Instr::Elem { checked, .. } = &mut i {
            // On the way down, the same index was in range.
            *checked = false;
        }
        plan.again.push(i);
        Some(())
    }
}
