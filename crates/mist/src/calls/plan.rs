//! Call planning (CALLS.md §5, §6; C4–C6, C9, C10).
//!
//! After storage selection, every function is marked `address` or `stack`, tail
//! calls are marked, and each call that can re-enter an active function gets
//! `save` and `restore` around it, for the values live after it and the return
//! address, but not the parameters that every call in the cycle passes on
//! unchanged. The stack goes in a memory block given by `--stack` or in keyed
//! variables.

use indexmap::{IndexMap, IndexSet};
use rustc_hash::{FxHashMap, FxHashSet};

use super::bound::{drop_covered_checks, drop_proven_checks};
use super::frame::arrange;
use super::steps::{Passed, Whole, passed};
use super::tail::ends_with_tail_call;
use super::undo::{step_again, undone_params};
use crate::analysis::arrays::ArrayLiveness;
use crate::analysis::calls::CallGraph;
use crate::analysis::dominators::Dominators;
use crate::analysis::liveness::Liveness;
use crate::analysis::names::color;
use crate::bits::BitSet;
use crate::intern::Name;
use crate::ir::*;
use crate::storage::{StorageError, block_capacity};

/// The instructions of a push and a pop, on a memory stack and on a keyed one
/// (CODEGEN.md §5).
const MEMORY_PAIR: f64 = 4.0;
const KEYED_PAIR: f64 = 8.0;

/// Marks strategies and tail calls, and saves around re-entering calls. Runs
/// after storage selection, and nothing optimizes afterwards. `stack_block`: the
/// memory block for the stack.
pub fn plan_calls(program: &mut Program, stack_block: Option<Name>) -> Result<(), StorageError> {
    assert!(
        program.storage.is_some(),
        "call planning runs after storage selection"
    );
    if let Some(block) = stack_block
        && program.links.contains(&block)
    {
        return Err(StorageError(format!(
            "'{block}' is linked in the program, so it can't also hold the stack \
             (MINDUSTRY.md W1)"
        )));
    }
    let graph = CallGraph::new(program);
    let uses_stack = stack_users(program);
    for (name, f) in &mut program.functions {
        f.strategy = Some(if graph.recursive.contains(name) {
            Strategy::Stack
        } else {
            Strategy::Address
        });
    }
    let pair = if stack_block.is_some() {
        MEMORY_PAIR
    } else {
        KEYED_PAIR
    };
    let whole = Whole::new(program);
    let alone: Vec<Name> = (program.functions.keys().copied())
        .filter(|name| graph.recursive.contains(name) && is_alone(program, &graph, *name))
        .collect();
    for name in &alone {
        step_again(&mut program.functions[name], &whole, pair);
    }
    for (name, k) in kept_params(program, &graph, pair) {
        let f = &mut program.functions[&name];
        let Dest::Value(param) = f.params[k] else {
            unreachable!("a scalar parameter");
        };
        f.kept_params.push(param);
    }
    let mut is_stacked = false;
    let functions = ([(Name::default(), &mut program.main)].into_iter())
        .chain(program.functions.iter_mut().map(|(name, f)| (*name, f)));
    for (name, f) in functions {
        let mut re_enters = false;
        for k in 0..f.order.len() {
            let b = f.order[k];
            let is_tail = ends_with_tail_call(f, b);
            let last = f[b].instrs.len().saturating_sub(1);
            for (n, i) in f[b].instrs.iter_mut().enumerate() {
                if let Instr::Call { function, tail, .. } = i {
                    *tail = is_tail && n == last;
                    re_enters |= !*tail && graph.is_same_cycle(name, *function);
                }
            }
        }
        if re_enters {
            let is_cycle = |callee| graph.is_same_cycle(name, callee);
            // A constant string is never written, and what a call copies is only in use
            // at that call (STORAGE.md §3).
            let params: FxHashSet<ArrayId> = f.array_params().collect();
            let is_saved = |a: ArrayId| {
                let layout = &program.arrays[a].layout;
                !(params.contains(&a) || program.transfers.contains(&a))
                    && !matches!(layout, None | Some(Layout::Text(_)))
            };
            save_around_calls(f, &program.arrays, is_saved, is_cycle);
            arrange(f, &uses_stack);
            is_stacked |= f.instrs().any(|i| matches!(i, Instr::Save { .. }));
        }
    }
    if is_stacked {
        program.stack = Some(place_stack(program, stack_block)?);
        if !drop_proven_checks(program) {
            drop_covered_checks(program);
        }
    }
    Ok(())
}

/// How many calls inside each other a keyed stack surely holds, by the largest `save`, or
/// `None` where that says nothing: without one, in memory, or where the depth is proved
/// to fit.
pub fn room_for_calls(program: &Program) -> Option<u64> {
    let stack = program.stack.as_ref()?;
    let Layout::Keyed { .. } = stack.layout else {
        return None;
    };
    let saves = program.each_function().flat_map(Function::instrs);
    let checked = saves.filter_map(|i| match i {
        Instr::Save {
            saved,
            checked: true,
        } => Some(saved.slots(&program.arrays)),
        _ => None,
    });
    checked.max().map(|slots| stack.capacity / slots)
}

/// The functions that may use the stack: those on a cycle, and those that lead to one.
pub fn stack_users(program: &Program) -> FxHashSet<Name> {
    let graph = CallGraph::new(program);
    // Callees come first, but within a cycle, whose functions are all in it.
    let mut found = graph.recursive.iter().copied().collect::<FxHashSet<Name>>();
    for name in &graph.postorder {
        if graph.edges[name]
            .iter()
            .any(|callee| found.contains(callee))
        {
            found.insert(*name);
        }
    }
    found
}

/// The functions whose return addresses live on the stack (CALLS.md C5): those
/// that use the stack, when it is in a memory block. A call pushes its return
/// line and jumps; the function returns with `read @counter`. The return address
/// then needs no saving around the function's own calls, which saves two
/// instructions a call.
pub fn stacked_returns(program: &Program) -> FxHashSet<Name> {
    match &program.stack {
        Some(Stack {
            layout: Layout::Memory { .. },
            ..
        }) => (program.functions.values())
            .filter(|f| f.strategy == Some(Strategy::Stack))
            .map(|f| f.name)
            .collect(),
        _ => FxHashSet::default(),
    }
}

/// The scalar parameters of `f`, by number, whose slot naming can reserve for
/// them alone at no cost (STORAGE.md M7): no block parameter shares it, so no
/// copy on a jump's edge was merged into it. Other values that share it just move
/// to another slot, which costs no instruction.
fn reservable_params(f: &Function) -> impl Iterator<Item = usize> + use<> {
    let slots = color(f);
    let of_blocks: BitSet = (f.each_block())
        .flat_map(|(_, block)| &block.params)
        .filter_map(|p| slots[p.index()])
        .collect();
    let params: Vec<Option<ValueId>> = (f.params.iter())
        .map(|p| match p {
            Dest::Value(v) => Some(*v),
            Dest::Array(_) => None,
        })
        .collect();
    (params.into_iter().enumerate()).filter_map(move |(k, p)| {
        let slot = slots[p?.index()]?;
        (!of_blocks.contains(slot)).then_some(k)
    })
}

/// A parameter of a function, by number.
type Param = (Name, usize);

/// Which parameters pass their values to each other.
#[derive(Default)]
struct Passing(FxHashMap<Param, Param>);

impl Passing {
    fn root(&self, mut member: Param) -> Param {
        while let Some(next) = self.0.get(&member) {
            member = *next;
        }
        member
    }

    fn join(&mut self, a: Param, b: Param) {
        let (a, b) = (self.root(a), self.root(b));
        if a != b {
            self.0.insert(a, b);
        }
    }
}

/// Whether the function `name` is on no cycle with another.
pub(super) fn is_alone(program: &Program, graph: &CallGraph, name: Name) -> bool {
    !(program.functions.keys()).any(|other| *other != name && graph.is_same_cycle(name, *other))
}

/// The parameters of recursive functions whose variables keep their value or get it
/// back without the stack (CALLS.md C9, C10), in order.
fn kept_params(program: &Program, graph: &CallGraph, pair: f64) -> Vec<Param> {
    let mut found = unchanged_params(program, graph);
    let whole = Whole::new(program);
    for (name, f) in &program.functions {
        if graph.recursive.contains(name) && is_alone(program, graph, *name) {
            let undone = undone_params(f, &whole, pair, ends_with_tail_call);
            let undone = undone.into_iter().map(|k| (*name, k));
            found.extend(undone.collect::<Vec<_>>());
        }
    }
    found.sort_unstable();
    found.dedup();
    found
}

/// The parameters of recursive functions that keep their value across every call
/// into their cycle, so need no save (CALLS.md C9), in order.
///
/// A parameter qualifies when every call in the cycle passes, in its position, a
/// qualifying parameter of the caller, and those parameters form groups with at
/// most one parameter of each function: within one excursion into the cycle every
/// member of a group then holds the value the first call gave it, and a call
/// writes into the callee's variable the value it already holds. Naming reserves
/// each one's slot, so nothing else writes its variable; a parameter whose slot a
/// block parameter shares is left out, since reserving it would cost a copy.
fn unchanged_params(program: &Program, graph: &CallGraph) -> Vec<Param> {
    let recursive: Vec<&Function> = (program.functions.values())
        .filter(|f| graph.recursive.contains(&f.name))
        .collect();
    let mut candidates: IndexSet<Param> = (recursive.iter())
        .flat_map(|f| reservable_params(f).map(|k| (f.name, k)))
        .collect();
    // For each parameter that a call in a cycle gives a value: the caller's
    // parameter it is, if it is one.
    let mut passed: Vec<(Param, Option<Param>)> = Vec::new();
    for f in &recursive {
        for i in f.instrs() {
            let Instr::Call { function, args, .. } = i else {
                continue;
            };
            if !graph.is_same_cycle(f.name, *function) {
                continue;
            }
            for (k, a) in args.iter().enumerate() {
                let source = f.params.iter().position(|p| match (p, a) {
                    (Dest::Value(p), Arg::Scalar(x)) => *x == (*p).into(),
                    _ => false,
                });
                passed.push(((*function, k), source.map(|k| (f.name, k))));
            }
        }
    }
    loop {
        // Each candidate must receive, in every call in the cycle, a candidate
        // of the caller; record which, to group them.
        let mut passing = Passing::default();
        let mut dropped = FxHashSet::default();
        for (param, source) in &passed {
            if !candidates.contains(param) {
                continue;
            }
            match source.filter(|s| candidates.contains(s)) {
                Some(source) => passing.join(*param, source),
                None => {
                    dropped.insert(*param);
                }
            }
        }
        let mut groups: IndexMap<Param, Vec<Param>> = IndexMap::new();
        for member in candidates.iter().filter(|p| !dropped.contains(*p)) {
            let members = groups.entry(passing.root(*member)).or_default();
            members.push(*member);
        }
        for members in groups.values() {
            let functions: FxHashSet<Name> = members.iter().map(|(name, _)| *name).collect();
            if functions.len() < members.len() {
                dropped.extend(members);
            }
        }
        if dropped.is_empty() {
            break;
        }
        candidates.retain(|p| !dropped.contains(p));
    }
    let mut found: Vec<Param> = candidates.into_iter().collect();
    found.sort_unstable();
    found
}

/// Puts `save` and `restore` around each call but a tail call of a function in
/// the same cycle.
fn save_around_calls(
    f: &mut Function,
    arrays: &Arrays,
    is_saved_array: impl Fn(ArrayId) -> bool,
    is_cycle: impl Fn(Name) -> bool,
) {
    let dom = Dominators::new(f);
    let live = Liveness::new(f, &dom);
    let local = ArrayLiveness::new(f, arrays, is_saved_array, &[]);
    // Not saved: a link, which is its block's name in MLOG (MINDUSTRY.md W1),
    // and a parameter whose variable is kept (C9, C10), but where a call passes
    // something it can't be told from.
    let mut constant: BitSet = f.kept_params.iter().map(|p| p.index()).collect();
    // The order the values are defined in, for a stack that doesn't depend on
    // how the compiler came to them.
    let mut defined = vec![0; f.value_count()];
    let mut count = 0;
    let mut number = |v: ValueId| {
        count += 1;
        defined[v.index()] = count;
    };
    f.scalar_params().for_each(&mut number);
    for (_, block) in f.each_block() {
        block.params.iter().copied().for_each(&mut number);
        for i in &block.instrs {
            i.defs().for_each(&mut number);
            if let Instr::Mindustry { name, dests, .. } = i
                && *name == "link"
            {
                constant.insert(dests[0].index());
            }
        }
    }
    for b in &dom.rpo {
        let is_saved = |i: &Instr| matches!(i, Instr::Call { function, tail: false, .. } if is_cycle(*function));
        if !f[*b].instrs.iter().any(is_saved) {
            continue;
        }
        let after_each = live.after_each(f, *b);
        // How each call of `f` itself passes its parameters: asked before the block is
        // taken apart, as the steps may be computed in it.
        let passed_on: Vec<Vec<Passed>> = (f[*b].instrs.iter())
            .map(|i| match i {
                Instr::Call { function, args, .. } if *function == f.name => passed(f, args),
                _ => Vec::new(),
            })
            .collect();
        let mut out = Vec::new();
        for (n, i) in std::mem::take(&mut f[*b].instrs).into_iter().enumerate() {
            if !is_saved(&i) {
                out.push(i);
                continue;
            }
            let mut keep = after_each[n].clone();
            keep.subtract(&constant);
            i.defs().for_each(|d| {
                keep.remove(d.index());
            });
            let mut undone = Vec::new();
            for (p, passed) in f.params.iter().zip(&passed_on[n]) {
                let Dest::Value(p) = p else { continue };
                match passed {
                    _ if !f.kept_params.contains(p) => {}
                    Passed::Same => {}
                    Passed::Step(by) => undone.push((*p, *by)),
                    Passed::Other => {
                        keep.insert(p.index());
                    }
                }
            }
            let mut values: Vec<ValueId> = keep.iter().map(ValueId::from).collect();
            values.sort_by_key(|v| (f[*v].hint, defined[v.index()]));
            let kept = local.after(*b, n).collect();
            let saved = Saved {
                moves: (0..=values.len()).collect(),
                values,
                arrays: kept,
                undone,
            };
            out.push(Instr::Save {
                saved: saved.clone(),
                checked: true,
            });
            out.push(i);
            out.push(Instr::Restore(saved));
        }
        f[*b].instrs = out;
    }
}

/// Where the stack goes (C6): the memory block given, or the largest content category that no array uses.
fn place_stack(program: &mut Program, stack_block: Option<Name>) -> Result<Stack, StorageError> {
    let storage = program.storage.as_mut().expect("storage is selected");
    if let Some(block) = stack_block {
        if storage.memory.contains_key(&block) {
            return Err(StorageError(format!(
                "--stack {block} is also used for arrays (--memory)"
            )));
        }
        return Ok(Stack {
            layout: Layout::Memory { block, base: 0 },
            capacity: block_capacity(block)?,
        });
    }
    let free = (storage.content.iter()).filter(|(c, _)| !storage.categories.contains(*c));
    if let Some((category, names)) = free.min_by_key(|(_, names)| std::cmp::Reverse(names.len())) {
        storage.declared.extend(names);
        return Ok(Stack {
            layout: Layout::Keyed {
                category: *category,
                base: 0,
            },
            capacity: names.len() as u64,
        });
    }
    let mut recursive: Vec<&str> = (program.functions.values())
        .filter(|f| f.strategy == Some(Strategy::Stack))
        .map(|f| f.name.as_str())
        .collect();
    recursive.sort_unstable();
    Err(StorageError(format!(
        "the recursive functions {} need a stack, and none is available: give a memory block \
         with --stack, or leave a content category free of keyed arrays",
        recursive.join(", ")
    )))
}
