//! Loops outside functions become functions (CALLS.md C14), so that they can run on a
//! helper, or before a wait, as functions that only calculate do.

use indexmap::IndexMap;
use rustc_hash::{FxHashMap, FxHashSet};

use super::remote::{is_own_name, is_pure};
use crate::analysis::dominators::{Dominators, Loop, loops};
use crate::analysis::trips::trip_count;
use crate::intern::Name;
use crate::ir::*;

/// Makes a function of each loop that touches nothing but scalars, in the program and
/// in the functions that do more than that: one that doesn't can move as a whole.
/// Gives their names, `<function>.loop<n>`, which no name in a source can be. A function
/// called `main`, as the program itself is here, shares its numbers.
pub fn extract_loops(program: &mut Program) -> Vec<Name> {
    let pure: FxHashSet<Name> = (program.functions.keys().copied())
        .filter(|name| is_pure(program, *name))
        .collect();
    let mut made: IndexMap<Name, Function> = IndexMap::new();
    for f in program.each_function_mut() {
        if !pure.contains(&f.name) {
            extract_from(f, &pure, &mut made);
        }
    }
    let names = made.keys().copied().collect();
    program.functions.extend(made);
    names
}

fn extract_from(f: &mut Function, pure: &FxHashSet<Name>, made: &mut IndexMap<Name, Function>) {
    let dom = Dominators::new(f);
    let found = loops(f, &dom);
    let decided = decided(f, &dom, &found);
    // One that the compiler would run itself, once it has unrolled those around it
    // (OPTIMIZE.md O12, O24), would only take time on a helper.
    let runs_early =
        |part: &Part| !part.params.is_empty() && part.params.iter().all(|v| decided.contains(v));
    let mut taken: Vec<Loop> = Vec::new();
    let mut left: Vec<Loop> = Vec::new();
    // The largest first: a loop goes, or stays, with those in it.
    for l in found.into_iter().rev() {
        if (taken.iter().chain(&left)).any(|outer| outer.contains(l.header)) {
            continue;
        }
        match Part::new(f, &dom, &l, pure) {
            Some(part) if runs_early(&part) => left.push(l),
            Some(_) => taken.push(l),
            None => {}
        }
    }
    let place: FxHashMap<BlockId, usize> =
        (f.order.iter().enumerate()).map(|(n, b)| (*b, n)).collect();
    taken.sort_by_key(|l| place[&l.header]);
    let own = f.name;
    let mut names = (1..).map(|n| Name::new(format!("{own}.loop{n}")));
    for l in taken {
        // The loops before it are calls now.
        let dom = Dominators::new(f);
        let name = names
            .find(|name| !made.contains_key(name))
            .expect("a number");
        let part = Part::new(f, &dom, &l, pure).expect("as before");
        made.insert(name, part.function(f, name));
        part.call(f, &dom, name);
    }
}

/// The values that are constants once the loops with a constant number of laps are
/// unrolled: what is calculated from constants and from those loops' own variables.
pub(super) fn decided(f: &Function, dom: &Dominators, loops: &[Loop]) -> FxHashSet<ValueId> {
    // What each value comes from. All are taken for decided, until one that isn't is
    // found among those.
    let mut sources: Vec<(ValueId, Vec<Operand>)> = Vec::new();
    for i in f.instrs() {
        if let Instr::Op { dest, args, .. } = i {
            sources.push((*dest, args.clone()));
        }
    }
    let incoming = f.incoming();
    for l in loops.iter().filter(|l| trip_count(f, dom, l).is_some()) {
        for (k, p) in f[l.header].params.iter().enumerate() {
            let edges = incoming[l.header.index()].iter();
            sources.push((*p, edges.map(|e| f.edge(*e).args[k]).collect()));
        }
    }
    let mut decided: FxHashSet<ValueId> = sources.iter().map(|(v, _)| *v).collect();
    loop {
        let before = decided.len();
        for (v, from) in &sources {
            let is_known = |x: &Operand| match x {
                Operand::Const(_) => true,
                Operand::Value(v) => decided.contains(v),
                Operand::Symbol(..) | Operand::Undef(_) => false,
            };
            if !from.iter().all(is_known) {
                decided.remove(v);
            }
        }
        if decided.len() == before {
            return decided;
        }
    }
}

/// A loop that can be a function.
struct Part {
    /// Its blocks, in reverse postorder.
    blocks: Vec<BlockId>,
    header: BlockId,
    /// The edge into it.
    entry: (BlockId, usize),
    /// The block that it goes on to.
    exit: BlockId,
    /// The values from outside that it uses.
    params: Vec<ValueId>,
    /// What each parameter of the exit takes, if every way out gives it the same value
    /// from outside the loop: it needs no result.
    passed: Vec<Option<Operand>>,
    /// Its values that are used outside.
    results: Vec<ValueId>,
}

impl Part {
    fn new(f: &Function, dom: &Dominators, l: &Loop, pure: &FxHashSet<Name>) -> Option<Part> {
        let blocks: Vec<BlockId> = (dom.rpo.iter().copied())
            .filter(|b| l.contains(*b))
            .collect();
        let instrs = || blocks.iter().flat_map(|b| &f[*b].instrs);
        if !instrs().all(|i| only_calculates(i, pure)) {
            return None;
        }
        let entry = l.entry(f, dom)?;
        let mut exits =
            (blocks.iter().flat_map(|b| f[*b].successors())).filter(|s| !l.contains(*s));
        let exit = exits.next()?;
        if exits.any(|other| other != exit) {
            return None;
        }
        let mut own: FxHashSet<ValueId> = instrs().flat_map(Instr::defs).collect();
        own.extend(blocks.iter().flat_map(|b| &f[*b].params));

        let ways_out = || {
            let edges = blocks.iter().flat_map(|b| f[*b].terminator.edges());
            edges.filter(|e| e.target == exit)
        };
        let passed: Vec<Option<Operand>> = (0..f[exit].params.len())
            .map(|k| {
                let first = ways_out().next()?.args[k];
                let is_outside = first.value().is_none_or(|v| !own.contains(&v));
                (is_outside && ways_out().all(|e| e.args[k] == first)).then_some(first)
            })
            .collect();

        let mut params = Vec::new();
        let mut names_processor = false;
        let mut take = |x: Operand| match x {
            Operand::Value(v) if !own.contains(&v) && !params.contains(&v) => params.push(v),
            _ => names_processor |= is_own_name(x),
        };
        f.edge(entry).args.iter().copied().for_each(&mut take);
        for b in &blocks {
            f[*b].instrs.iter().for_each(|i| i.for_each_use(&mut take));
            if let Terminator::Branch { left, right, .. } = f[*b].terminator {
                take(left);
                take(right);
            }
            for edge in f[*b].terminator.edges() {
                for (k, x) in edge.args.iter().enumerate() {
                    if edge.target != exit || passed[k].is_none() {
                        take(*x);
                    }
                }
            }
        }
        if names_processor {
            return None;
        }
        let mut results = Vec::new();
        for b in f.order.iter().filter(|b| !l.contains(**b)) {
            for_each_use(&f[*b], |x| {
                if let Some(v) = x.value()
                    && own.contains(&v)
                    && !results.contains(&v)
                {
                    results.push(v);
                }
            });
        }
        Some(Part {
            blocks,
            header: l.header,
            entry,
            exit,
            params,
            passed,
            results,
        })
    }

    /// The parameters of the exit that take results.
    fn taking(&self, f: &Function) -> Vec<ValueId> {
        let params = f[self.exit].params.iter().zip(&self.passed);
        params
            .filter(|(_, x)| x.is_none())
            .map(|(p, _)| *p)
            .collect()
    }

    /// The function of the loop: the same blocks and values, between one that enters
    /// it and one that gives the results.
    fn function(&self, f: &Function, name: Name) -> Function {
        let mut out = f.clone();
        out.name = name;
        out.world_effects = false;
        out.inline = false;
        out.params = self.params.iter().map(|v| Dest::Value(*v)).collect();
        let given = [self.taking(f), self.results.clone()].concat();
        out.results = given.iter().map(|v| Shape::Scalar(f[*v].ty)).collect();
        let given: Vec<ValueId> = given.iter().map(|v| out.add_value(f[*v])).collect();
        let enter = out.add_block(Block {
            terminator: Terminator::Jump(Edge {
                target: self.header,
                args: f.edge(self.entry).args.clone(),
            }),
            ..Block::default()
        });
        let leave = out.add_block(Block {
            terminator: Terminator::Return(
                given.iter().map(|v| Arg::Scalar((*v).into())).collect(),
            ),
            params: given,
            instrs: Vec::new(),
        });
        for b in &self.blocks {
            for edge in out[*b].terminator.edges_mut() {
                if edge.target == self.exit {
                    edge.target = leave;
                    let mut passed = self.passed.iter();
                    (edge.args).retain(|_| passed.next().expect("a parameter").is_none());
                    edge.args
                        .extend(self.results.iter().map(|v| Operand::from(*v)));
                }
            }
        }
        out.order = [vec![enter], self.blocks.clone(), vec![leave]].concat();
        out
    }

    /// Puts a call of `name` where the loop is, in one block with what comes before and
    /// after it if nothing else does: calls move within a block (C8).
    fn call(&self, f: &mut Function, dom: &Dominators, name: Name) {
        let (before, _) = self.entry;
        let is_only = |b: &BlockId| self.blocks.contains(b);
        let goes_on = dom.predecessors[self.exit.index()].iter().all(is_only);
        // The results that the exit's parameters take, or those parameters themselves.
        let taking = self.taking(f);
        let given: Vec<ValueId> = if goes_on {
            taking
        } else {
            taking.iter().map(|p| f.add_value(f[*p])).collect()
        };
        let dests = given.iter().chain(&self.results);
        let call = Instr::Call {
            dests: dests.map(|v| Dest::Value(*v)).collect(),
            function: name,
            args: (self.params.iter())
                .map(|v| Arg::Scalar((*v).into()))
                .collect(),
            tail: false,
        };
        let mut replaced = Substitution::default();
        let after = if goes_on {
            f.order.retain(|b| *b != self.exit);
            let after = std::mem::take(&mut f[self.exit]);
            let passed = after.params.iter().zip(&self.passed);
            replaced = passed.filter_map(|(p, x)| Some((*p, (*x)?))).collect();
            after
        } else {
            let mut given = given.into_iter().map(Operand::from);
            let args = self.passed.iter();
            let args = args.map(|x| x.or_else(|| given.next()).expect("a result"));
            Block {
                terminator: Terminator::Jump(Edge {
                    target: self.exit,
                    args: args.collect(),
                }),
                ..Block::default()
            }
        };
        let own = if matches!(f[before].terminator, Terminator::Jump(_)) {
            before
        } else {
            let block = f.add_block(Block::default());
            *f.edge_mut(self.entry) = Edge::to(block);
            let place = f.order.iter().position(|b| *b == self.header);
            f.order
                .insert(place.expect("a block of the function"), block);
            block
        };
        f[own].instrs.push(call);
        f[own].instrs.extend(after.instrs);
        f[own].terminator = after.terminator;
        f.substitute(&replaced);
        f.order.retain(|b| !self.blocks.contains(b));
    }
}

/// Whether `i` calculates with scalars alone.
fn only_calculates(i: &Instr, pure: &FxHashSet<Name>) -> bool {
    match i {
        Instr::Op { .. } | Instr::Copy { .. } => true,
        Instr::Call { function, .. } => pure.contains(function),
        _ => false,
    }
}

fn for_each_use(block: &Block, mut f: impl FnMut(Operand)) {
    for i in &block.instrs {
        i.for_each_use(&mut f);
    }
    block.terminator.for_each_use(f);
}
