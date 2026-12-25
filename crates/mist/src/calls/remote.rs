//! Remote calls: functions moved to helper processors (CALLS.md C7).
//!
//! When `#[parallel(…)]` gives a program helper processors (C8), a function that
//! touches nothing but its arguments can run on a helper: the main program writes
//! the arguments into the helper's variables by name, then the function's number,
//! and waits until the helper sets that number back to 0; the results are then in
//! the helper's variables. The helper's program runs the function whose number it
//! finds.
//!
//! The protocol's variables are ordinary MLOG variables of the helper, read and
//! written by name, as exposed variables are (MINDUSTRY.md W6). Their names don't
//! start with `_`: code generation only treats `_` names as its own (CODEGEN.md
//! §2.2).

use std::cmp::Reverse;

use indexmap::IndexMap;
use rustc_hash::FxHashSet;

use super::inline::size;
use crate::analysis::calls::CallGraph;
use crate::analysis::summary;
use crate::intern::Name;
use crate::ir::lower::mark_effects;
use crate::ir::*;
use crate::mlog::{Cmp, OpKind};
use crate::semantics::catalog::{EXPOSED_READ, EXPOSED_WRITE};

/// The helper's variable holding the number of the function to run, or 0 when it
/// is idle.
pub const CALL: &str = "mistcall";

/// `mindustry remote.wait(p, stops)`: wait until helper `p` sets its `mistcall`
/// back to 0. Code generation writes it as a loop of two lines, `read` and
/// `jump`, and with `stops` a third that stops the program when the helper
/// stopped (CALLS.md C7).
pub const WAIT: &str = "remote.wait";

pub(super) const WRITE: &str = "Building.write_var";
pub(super) const READ: &str = "Building.read_var";

fn argument(k: usize) -> Name {
    Name::new(format!("mista{k}"))
}

fn result(k: usize) -> Name {
    Name::new(format!("mistr{k}"))
}

/// Whether `name` is one of the protocol's variables.
pub(super) fn is_protocol(name: Name) -> bool {
    let is_number = |k: &str| !k.is_empty() && k.bytes().all(|c| c.is_ascii_digit());
    name == CALL
        || (name.strip_prefix("mista").or(name.strip_prefix("mistr"))).is_some_and(is_number)
}

/// Where an offloaded function runs: a helper processor, and the function's
/// number there (from 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Remote {
    pub processor: Name,
    pub number: usize,
}

/// `roots` and every function they call, directly or not.
fn callees(program: &Program, roots: impl IntoIterator<Item = Name>) -> FxHashSet<Name> {
    let mut seen = FxHashSet::default();
    let mut work: Vec<Name> = roots.into_iter().collect();
    while let Some(name) = work.pop() {
        if seen.insert(name) {
            work.extend(called_by(&program.functions[&name]));
        }
    }
    seen
}

fn called_by(f: &Function) -> impl Iterator<Item = Name> + '_ {
    f.instrs().filter_map(|i| match i {
        Instr::Call { function, .. } => Some(*function),
        _ => None,
    })
}

/// Whether `f` could run on another processor: it neither reads nor changes the
/// world, nor names anything that is the processor's own, which differs on a
/// helper: a linked block, the text buffer (`print`), `@time` and the like (all
/// `mindustry` operations), or `@this`, `@thisx`, `@thisy` and `@ipt`.
fn is_self_contained(f: &Function) -> bool {
    let mut names_own = false;
    let mut check = |x: Operand| {
        if let Operand::Symbol(name, _) = x {
            names_own |= ["this", "thisx", "thisy", "ipt"].contains(&name.as_str());
        }
    };
    for (_, block) in f.each_block() {
        block.instrs.iter().for_each(|i| i.for_each_use(&mut check));
        block.terminator.for_each_use(&mut check);
    }
    let touches_world = f.instrs().any(|i| matches!(i, Instr::Mindustry { .. }));
    !f.world_effects && !touches_world && !names_own
}

/// Whether `f` takes and gives scalars only, which the protocol's variables hold.
fn is_scalar(f: &Function) -> bool {
    f.array_params().next().is_none()
        && (f.results.iter()).all(|shape| matches!(shape, Shape::Scalar(_)))
}

/// Whether `name` touches nothing but its scalar arguments, through everything it
/// calls.
pub(super) fn is_pure(program: &Program, name: Name) -> bool {
    is_scalar(&program.functions[&name])
        && (callees(program, [name]).iter()).all(|g| is_self_contained(&program.functions[g]))
}

/// The functions that could run on a helper, with everything they call, largest
/// first (by IR instructions, theirs and their callees'): moving the largest
/// frees the most room. Only functions the program calls count, and none marked
/// `inline`, which asks for it to be inlined.
pub fn offloadable(program: &Program) -> Vec<Name> {
    let called = callees(program, called_by(&program.main));
    let mut found: Vec<(Reverse<usize>, Name)> = (called.iter())
        .filter(|name| !program.functions[*name].inline && is_pure(program, **name))
        .map(|name| {
            let group = callees(program, [*name]);
            let total = group.iter().map(|g| size(&program.functions[g])).sum();
            (Reverse(total), *name)
        })
        .collect();
    found.sort_unstable();
    found.into_iter().map(|(_, name)| name).collect()
}

/// Replaces every call to a function of `remotes` by the protocol, and drops the
/// functions the program no longer calls.
pub fn call_remotely(program: &mut Program, remotes: &IndexMap<Name, Remote>) {
    let stops: IndexMap<Name, bool> = (remotes.keys())
        .map(|name| (*name, may_stop(program, *name)))
        .collect();
    for f in program.each_function_mut() {
        for k in 0..f.order.len() {
            let b = f.order[k];
            let mut out = Vec::new();
            for i in std::mem::take(&mut f[b].instrs) {
                match &i {
                    Instr::Call {
                        dests,
                        function,
                        args,
                        ..
                    } if remotes.contains_key(function) => {
                        let results = scalar_results(f, dests);
                        let new = |value| f.add_value(value);
                        let remote = remotes[function];
                        out.extend(protocol(&results, args, remote, stops[function], new));
                        f.world_effects = true;
                    }
                    _ => out.push(i),
                }
            }
            f[b].instrs = out;
        }
    }
    let keep = callees(program, called_by(&program.main));
    program.functions.retain(|name, _| keep.contains(name));
    for remote in remotes.values() {
        if !program.links.contains(&remote.processor) {
            program.links.push(remote.processor);
        }
    }
    mark_effects(program);
}

/// Whether running `name` may execute `stop`: an index or a whole-array copy not
/// proved in range, or recursion, whose stack may overflow (CALLS.md C6). Looping
/// forever needs no signal: the caller waits forever, as it would have run
/// forever.
pub(super) fn may_stop(program: &Program, name: Name) -> bool {
    let recursive = CallGraph::new(program).recursive;
    callees(program, [name]).iter().any(|g| {
        let f = &program.functions[g];
        recursive.contains(g) || f.instrs().any(|i| summary::may_stop(f, &program.arrays, i))
    })
}

/// The values a remote call gives, with their types.
pub(super) fn scalar_results(f: &Function, dests: &[Dest]) -> Vec<(ValueId, Scalar)> {
    let value = |d: &Dest| match d {
        Dest::Value(v) => (*v, f[*v].ty),
        Dest::Array(_) => unreachable!("an array from a helper"),
    };
    dests.iter().map(value).collect()
}

/// A call, run on its helper: write the arguments, then the function's number;
/// wait for the helper to set it back to 0 (or -1 when it stopped, with `stops`);
/// read the results. `new` makes a value.
pub(super) fn protocol(
    results: &[(ValueId, Scalar)],
    args: &[Arg],
    remote: Remote,
    stops: bool,
    mut new: impl FnMut(Value) -> ValueId,
) -> Vec<Instr> {
    let processor = new(Value {
        ty: Scalar::Building,
        hint: remote.processor,
        range: None,
    });
    let operation = |dests, name: &str, args, effect| Instr::Mindustry {
        dests,
        name: Name::new(name),
        args,
        effect,
    };
    let text = |name| Operand::from(Const::Str(name));
    let write = |name, value| {
        let args = vec![processor.into(), text(name), value];
        operation(vec![], WRITE, args, Effect::Writes)
    };
    let link = vec![text(remote.processor)];
    let mut out = vec![operation(vec![processor], "link", link, Effect::Pure)];
    for (k, a) in args.iter().enumerate() {
        let Arg::Scalar(x) = a else {
            unreachable!("an array passed to a helper");
        };
        out.push(write(argument(k), *x));
    }
    out.push(write(
        Name::new(CALL),
        Operand::number(remote.number as u64),
    ));
    let wait = vec![processor.into(), Const::Bool(stops).into()];
    out.push(operation(vec![], WAIT, wait, Effect::Writes));
    for (k, (d, ty)) in results.iter().enumerate() {
        let from = vec![processor.into(), text(result(k))];
        out.extend(read(*d, *ty, &mut new, |d| {
            operation(vec![d], READ, from, Effect::Reads)
        }));
    }
    out
}

/// Reads one of the protocol's variables into `dest`. A bool is written as 1 or 0
/// (IR.md I2): `!= 0` makes it a bool again.
fn read(
    dest: ValueId,
    ty: Scalar,
    mut new: impl FnMut(Value) -> ValueId,
    from: impl FnOnce(ValueId) -> Instr,
) -> Vec<Instr> {
    if ty != Scalar::Bool {
        return vec![from(dest)];
    }
    let raw = new(Value {
        ty: Scalar::Number,
        hint: Name::default(),
        range: None,
    });
    let test = Instr::Op {
        dest,
        kind: OpKind::NotEqual,
        args: vec![raw.into(), Operand::number(0)],
    };
    vec![from(raw), test]
}

/// Makes the program of a helper processor of a copy of the whole program: the
/// functions it runs, `functions[k]` as number `k + 1`, with what they call, and
/// an entry that runs the one asked for, if any, then starts over.
pub fn helper(mut program: Program, functions: &[Name]) -> Program {
    let keep = callees(&program, functions.iter().copied());
    program.functions.retain(|name, _| keep.contains(name));
    let mut main = Function::new(Name::new("main"));
    main.world_effects = true;
    let idle = main.add_block(Block {
        terminator: Terminator::End,
        ..Block::default()
    });
    let runs: Vec<BlockId> = (functions.iter())
        .map(|name| run(&mut main, &program.functions[name], idle))
        .collect();
    let state = main.new_value(Scalar::Number);
    let test = |number: usize, then, otherwise| Terminator::Branch {
        cmp: Cmp::Equal,
        left: state.into(),
        right: Operand::number(number as u64),
        then: Edge::to(then),
        otherwise: Edge::to(otherwise),
    };
    // Tests for numbers 1 to n - 1; the last function needs none.
    let (last, others) = runs.split_last().expect("a function to run");
    let mut target = *last;
    let mut tests = Vec::new();
    for (k, run) in others.iter().enumerate().rev() {
        target = main.add_block(Block {
            terminator: test(k + 1, *run, target),
            ..Block::default()
        });
        tests.push(target);
    }
    tests.reverse();
    let entry = main.add_block(Block {
        params: Vec::new(),
        instrs: vec![read_own(Name::new(CALL), state)],
        terminator: test(0, idle, target),
    });
    main.order = [vec![entry], tests, runs, vec![idle]].concat();
    Program {
        functions: program.functions,
        arrays: program.arrays,
        enums: program.enums,
        helper: true,
        ..Program::new(main)
    }
}

/// A block of `main` that reads the arguments, calls `f`, writes its results, then
/// 0 to say they are there, and goes to `idle`.
fn run(main: &mut Function, f: &Function, idle: BlockId) -> BlockId {
    let mut instrs = Vec::new();
    let mut args = Vec::new();
    for (k, p) in f.scalar_params().enumerate() {
        let ty = f[p].ty;
        let dest = main.new_value(ty);
        let new = |value| main.add_value(value);
        instrs.extend(read(dest, ty, new, |d| read_own(argument(k), d)));
        args.push(Arg::Scalar(dest.into()));
    }
    let results: Vec<ValueId> = (f.results.iter())
        .map(|shape| match shape {
            Shape::Scalar(ty) => main.new_value(*ty),
            Shape::Array(_) => unreachable!("an array from a helper"),
        })
        .collect();
    instrs.push(Instr::Call {
        dests: results.iter().map(|v| Dest::Value(*v)).collect(),
        function: f.name,
        args,
        tail: false,
    });
    for (k, v) in results.into_iter().enumerate() {
        instrs.push(write_own(result(k), v.into()));
    }
    instrs.push(write_own(Name::new(CALL), Operand::number(0)));
    main.add_block(Block {
        params: Vec::new(),
        instrs,
        terminator: Terminator::Jump(Edge::to(idle)),
    })
}

fn read_own(name: Name, dest: ValueId) -> Instr {
    Instr::Mindustry {
        dests: vec![dest],
        name: Name::new(EXPOSED_READ),
        args: vec![Const::Str(name).into()],
        effect: Effect::Reads,
    }
}

fn write_own(name: Name, value: Operand) -> Instr {
    Instr::Mindustry {
        dests: Vec::new(),
        name: Name::new(EXPOSED_WRITE),
        args: vec![Const::Str(name).into(), value],
        effect: Effect::Writes,
    }
}
