//! Inlining (CALLS.md §3, C2).
//!
//! A non-recursive function is inlined at every call site when
//! `k·B ≤ B + 1 + k·(p + 2)` (DOCS §7.3), or when the compiler marked it `inline`,
//! callees first. An inlined function that is no longer called is removed.

use rustc_hash::{FxHashMap, FxHashSet};

use crate::analysis::calls::CallGraph;
use crate::ir::*;

/// `B`: the IR instructions and terminators of `f`'s body, an estimate of its
/// MLOG size.
pub(super) fn size(f: &Function) -> usize {
    f.each_block().map(|(_, b)| b.instrs.len() + 1).sum()
}

/// Whether to inline a function of `b` instructions at its `sites` call sites,
/// which copy `p` arguments at most (C2). With `inline_all`, every call is worth
/// inlining: a call executes its argument copies, a jump and a return that the
/// inlined body doesn't, and constant arguments fold into the copy (DOCS §8.1).
/// The compiler falls back to the size rule when the program wouldn't fit.
fn is_worth_inlining(f: &Function, b: usize, sites: usize, p: usize, inline_all: bool) -> bool {
    inline_all || f.inline || sites * b <= b + 1 + sites * (p + 2)
}

/// Whether `f` uses an array that isn't one of its parameters.
fn has_local_arrays(f: &Function) -> bool {
    let params: FxHashSet<ArrayId> = f.array_params().collect();
    let mut found = false;
    for i in f.instrs() {
        i.for_each_array(|a| found |= !params.contains(&a));
    }
    found
}

/// How many argument copies each call of `name` in `f` makes: arrays are passed
/// by layout.
fn copies_at_sites(f: &Function, name: crate::intern::Name) -> impl Iterator<Item = usize> + '_ {
    f.instrs().filter_map(move |i| match i {
        Instr::Call { function, args, .. } if *function == name => {
            let scalars = args.iter().filter(|a| matches!(a, Arg::Scalar(_)));
            Some(scalars.count())
        }
        _ => None,
    })
}

/// Inlines what C2 says to, callees first.
pub(super) fn inline_calls(program: &mut Program, inline_all: bool) {
    let graph = CallGraph::new(program);
    for name in &graph.postorder {
        if graph.recursive.contains(name) {
            continue;
        }
        let callee = &program.functions[name];
        let copies: Vec<usize> = (program.each_function())
            .flat_map(|f| copies_at_sites(f, *name))
            .collect();
        let Some(most) = copies.iter().max() else {
            continue;
        };
        let body = size(callee);
        if !is_worth_inlining(callee, body, copies.len(), *most, inline_all) {
            continue;
        }
        let position = program.functions.get_index_of(name).expect("a function");
        let callee = (program.functions.shift_remove(name)).expect("a function");
        // Local arrays would become the recursive caller's, which need a stack
        // to hold whole arrays (CALLS.md §6): keep those calls.
        let is_local = has_local_arrays(&callee);
        let mut inlined = 0;
        for (caller, f) in &mut program.functions {
            if !(is_local && graph.recursive.contains(caller)) {
                inlined += inline_into(f, &callee, &mut program.arrays);
            }
        }
        inlined += inline_into(&mut program.main, &callee, &mut program.arrays);
        if inlined > 0 {
            program.inlined.insert(*name, (inlined, body));
        }
        if inlined < copies.len() {
            program.functions.shift_insert(position, *name, callee);
        }
    }
}

/// Inlines every call of `callee` in `f`. Returns how many there were.
fn inline_into(f: &mut Function, callee: &Function, arrays: &mut Arrays) -> usize {
    let mut count = 0;
    let mut k = 0;
    while let Some(b) = f.order.get(k).copied() {
        k += 1;
        let is_site =
            |i: &Instr| matches!(i, Instr::Call { function, .. } if *function == callee.name);
        let Some(n) = f[b].instrs.iter().position(is_site) else {
            continue;
        };
        let after = f[b].instrs.split_off(n + 1);
        let Some(Instr::Call { dests, args, .. }) = f[b].instrs.pop() else {
            unreachable!("the call");
        };
        let results = dests.iter().filter_map(|d| match d {
            Dest::Value(v) => Some(*v),
            Dest::Array(_) => None,
        });
        let end = std::mem::replace(&mut f[b].terminator, Terminator::Unreachable);
        let rest = f.add_block(Block {
            params: results.collect(),
            instrs: after,
            terminator: end,
        });
        let body = Copy::new(f, callee, &args, arrays).run(&dests, rest);
        f[b].terminator = Terminator::Jump(Edge::to(body[0]));
        // On at the rest, which may have more calls.
        let next = k + body.len();
        f.order.splice(k..k, body.into_iter().chain([rest]));
        k = next;
        count += 1;
    }
    if count > 0 {
        f.world_effects |= callee.world_effects;
    }
    count
}

/// A copy of a callee's body for one call site.
struct Copy<'a> {
    f: &'a mut Function,
    callee: &'a Function,
    arrays: &'a mut Arrays,
    /// What stands for the callee's values and arrays.
    values: Substitution,
    array_of: FxHashMap<ArrayId, ArrayId>,
}

impl<'a> Copy<'a> {
    fn new(
        f: &'a mut Function,
        callee: &'a Function,
        args: &[Arg],
        arrays: &'a mut Arrays,
    ) -> Copy<'a> {
        let mut values = Substitution::default();
        let mut array_of = FxHashMap::default();
        for (p, a) in callee.params.iter().zip(args) {
            match (p, a) {
                (Dest::Value(p), Arg::Scalar(a)) => {
                    values.insert(*p, *a);
                }
                (Dest::Array(p), Arg::Array(a)) => {
                    array_of.insert(*p, *a);
                }
                _ => unreachable!("an argument of the parameter's kind"),
            }
        }
        Copy {
            f,
            callee,
            arrays,
            values,
            array_of,
        }
    }

    fn array(&mut self, a: ArrayId) -> ArrayId {
        *self.array_of.entry(a).or_insert_with(|| {
            let copy = self.arrays[a].clone();
            self.arrays.add(copy)
        })
    }

    /// The new value for `v`, which the callee defines.
    fn renew(&mut self, v: ValueId) -> ValueId {
        let new = self.f.add_value(self.callee[v]);
        self.values.insert(v, new.into());
        new
    }

    /// The copy's blocks, the entry first. It returns to `rest`, with the
    /// results in `dests`.
    fn run(mut self, dests: &[Dest], rest: BlockId) -> Vec<BlockId> {
        // Map every definition first: a use may come before its definition in
        // block order.
        let callee = self.callee;
        let mut blocks: Vec<Block> = callee.each_block().map(|(_, b)| b.clone()).collect();
        for block in &mut blocks {
            for p in &mut block.params {
                *p = self.renew(*p);
            }
            for i in &mut block.instrs {
                i.for_each_def_mut(|d| *d = self.renew(*d));
            }
        }
        let ids: Vec<BlockId> = (blocks.iter())
            .map(|_| self.f.add_block(Block::default()))
            .collect();
        let block_of: FxHashMap<BlockId, BlockId> =
            (callee.order.iter().copied().zip(ids.iter().copied())).collect();
        for (id, mut block) in ids.iter().zip(blocks) {
            for i in &mut block.instrs {
                i.map_uses(|x| replaced(&self.values, x));
                i.for_each_array_mut(|a| *a = self.array(*a));
            }
            if let Terminator::Return(values) = block.terminator {
                let mut args = Vec::new();
                for (v, d) in values.into_iter().zip(dests) {
                    match (v, d) {
                        (Arg::Scalar(x), _) => args.push(replaced(&self.values, x)),
                        (Arg::Array(a), Dest::Array(d)) => block.instrs.push(Instr::CopyArray {
                            dest: *d,
                            dest_indices: Vec::new(),
                            src: self.array(a),
                            src_indices: Vec::new(),
                            is_unsafe: false,
                        }),
                        (Arg::Array(_), Dest::Value(_)) => {
                            unreachable!("a result of the same kind")
                        }
                    }
                }
                block.terminator = Terminator::Jump(Edge { target: rest, args });
            } else {
                block.terminator.map_uses(|x| replaced(&self.values, x));
                for e in block.terminator.edges_mut() {
                    e.target = block_of[&e.target];
                }
            }
            self.f[*id] = block;
        }
        ids
    }
}
