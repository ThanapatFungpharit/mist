//! MLOG variable names for IR values (STORAGE.md §7, M7; DOCS §5.1).
//!
//! Source names are never emitted. Each SSA value gets a generated name
//! `_v<slot>`, and within a function two values share a slot when they are
//! never live at the same time. Values are named in a preorder walk of the
//! dominator tree, each taking the lowest slot not held by a value live just
//! after its definition. On SSA this colors the interference graph with as few
//! slots as the most values live at once.
//!
//! A block parameter prefers the slot of an argument passed to it, and an
//! argument the slot of its parameter, so the copy that leaving SSA puts on
//! that edge disappears.
//!
//! No content name, no MLOG built-in (they start with `@`) and no number
//! starts with an underscore.

use indexmap::IndexMap;

use super::calls::CallGraph;
use super::dominators::Dominators;
use super::frequency::BlockFrequencies;
use super::liveness::{Liveness, is_named};
use crate::bits::BitSet;
use crate::intern::Name;
use crate::ir::*;
use crate::semantics::catalog;

/// Copies on edges between values: the other value, and what sharing a slot
/// with it saves: how often the edge is estimated to be taken (CODEGEN.md G11), in
/// millionths, which add up exactly.
type Copies = Vec<Vec<(ValueId, u64)>>;

struct Coloring<'a> {
    f: &'a Function,
    slots: Vec<Option<usize>>,
    /// Each argument of a parameter, by parameter.
    incoming: Copies,
    /// Each parameter an argument is passed to, by argument.
    outgoing: Copies,
    /// For each argument, the other parameters of the edges it is passed on:
    /// holding one of their slots would make the edge's copies a cycle.
    siblings: Vec<Vec<ValueId>>,
}

/// Adds to the weight of `slot`, in the order the slots were first seen.
fn weigh(weights: &mut Vec<(usize, u64)>, slot: usize, weight: u64) {
    match weights.iter_mut().find(|(s, _)| *s == slot) {
        Some((_, total)) => *total = total.saturating_add(weight),
        None => weights.push((slot, weight)),
    }
}

fn lowest(taken: &BitSet) -> usize {
    (0..)
        .find(|n| !taken.contains(*n))
        .expect("a number not taken")
}

impl<'a> Coloring<'a> {
    fn new(f: &'a Function, dom: &Dominators) -> Coloring<'a> {
        let frequencies = BlockFrequencies::new(f);
        let count = f.value_count();
        let mut coloring = Coloring {
            f,
            slots: vec![None; count],
            incoming: vec![Vec::new(); count],
            outgoing: vec![Vec::new(); count],
            siblings: vec![Vec::new(); count],
        };
        for b in &dom.rpo {
            let runs = frequencies.runs[b.index()];
            let sides = frequencies.sides[b.index()];
            for (e, chance) in f[*b].terminator.edges().zip(sides) {
                let weight = (runs * chance * 1e6).round() as u64;
                let params = &f[e.target].params;
                for (p, a) in params.iter().zip(&e.args) {
                    let Some(a) = a.value() else {
                        continue;
                    };
                    coloring.incoming[p.index()].push((a, weight));
                    coloring.outgoing[a.index()].push((*p, weight));
                    coloring.siblings[a.index()].extend(params.iter().filter(|q| *q != p));
                }
            }
        }
        coloring
    }

    fn slot(&self, v: ValueId) -> Option<usize> {
        self.slots[v.index()]
    }

    /// The slots that would save copies into or out of `v`, the most saved
    /// first: in `if x > best then { best = x; }` in a loop, the value after the
    /// `if` takes `best`'s slot, not `x`'s, which would be copied back on every
    /// pass. A parameter without a slot yet will prefer those of its other
    /// arguments, so they count too, after the known ones: `if c then
    /// { x = f(); }` writes `x`'s own name.
    fn preferred(&self, v: ValueId) -> impl Iterator<Item = usize> + use<> {
        let mut known = Vec::new();
        let mut likely = Vec::new();
        for (a, weight) in &self.incoming[v.index()] {
            if let Some(slot) = self.slot(*a) {
                weigh(&mut known, slot, *weight);
            }
        }
        for (p, weight) in &self.outgoing[v.index()] {
            if let Some(slot) = self.slot(*p) {
                weigh(&mut known, slot, *weight);
                continue;
            }
            for (a, w) in &self.incoming[p.index()] {
                if let Some(slot) = self.slot(*a) {
                    weigh(&mut likely, slot, *weight.min(w));
                }
            }
        }
        known.sort_by_key(|(_, weight)| std::cmp::Reverse(*weight));
        likely.sort_by_key(|(_, weight)| std::cmp::Reverse(*weight));
        known.into_iter().chain(likely).map(|(slot, _)| slot)
    }

    fn take(&mut self, v: ValueId, slot: usize, taken: &mut BitSet) {
        self.slots[v.index()] = Some(slot);
        taken.insert(slot);
    }

    /// Gives `v` a slot it prefers, if one is free.
    fn take_preferred(&mut self, v: ValueId, taken: &mut BitSet) -> bool {
        let free = self.preferred(v).find(|slot| !taken.contains(*slot));
        if let Some(slot) = free {
            self.take(v, slot, taken);
        }
        free.is_some()
    }

    fn slots_of(&self, live: &BitSet) -> impl Iterator<Item = usize> + '_ {
        let live: Vec<usize> = live.iter().collect();
        live.into_iter().filter_map(|v| self.slots[v])
    }

    fn color(&mut self, dom: &Dominators) {
        let f = self.f;
        let live = Liveness::new(f, dom);
        // Function parameters are all defined on entry.
        let mut entering = BitSet::new();
        for p in f.scalar_params().filter(|p| is_named(f, *p)) {
            let slot = lowest(&entering);
            self.take(p, slot, &mut entering);
        }
        // A parameter that keeps its value across recursion has no save, so no
        // other value may take its slot (CALLS.md C9).
        let kept = f.unchanged_params.iter();
        let reserved: BitSet = kept.filter_map(|p| self.slot(*p)).collect();
        for b in dom.preorder() {
            let mut taken = reserved.clone();
            taken.extend(self.slots_of(&live.live_in[b.index()]));
            if b == f.entry() {
                taken.union_with(&entering);
            }
            // Parameters whose preferred slot is free take it first, so that
            // one with no free preference doesn't take a sibling's.
            let named = f[b].params.iter().copied().filter(|p| is_named(f, *p));
            let left: Vec<ValueId> = named
                .filter(|p| !self.take_preferred(*p, &mut taken))
                .collect();
            for p in left {
                let slot = lowest(&taken);
                self.take(p, slot, &mut taken);
            }
            for (i, after) in f[b].instrs.iter().zip(live.after_each(f, b)) {
                self.color_results(i, after, &reserved);
            }
        }
    }

    /// Gives the values `i` defines a slot, with `after` live after it.
    fn color_results(&mut self, i: &Instr, mut after: BitSet, reserved: &BitSet) {
        let f = self.f;
        let defs: Vec<ValueId> = i.defs().filter(|d| is_named(f, *d)).collect();
        if defs.is_empty() {
            return;
        }
        let starts = match i {
            // Written as the block's name (MINDUSTRY.md W1).
            Instr::Mindustry { name, .. } if *name == "link" => return,
            Instr::Mindustry { name, .. } => catalog::operation(name).is_some_and(|o| o.starts),
            _ => false,
        };
        for d in &defs {
            after.remove(d.index());
        }
        let mut held = reserved.clone();
        held.extend(self.slots_of(&after));
        if starts {
            // Its result is set before the operands are read (MINDUSTRY.md
            // §5.4): it can't share a name with one.
            held.extend(i.uses().iter().filter_map(|x| self.slot(x.value()?)));
        }
        // Results whose preferred slot is free take it first, as for
        // parameters: the others then can't take it.
        let left: Vec<ValueId> = (defs.into_iter())
            .filter(|d| !self.take_preferred(*d, &mut held))
            .collect();
        for d in left {
            // Its parameter's slot is busy: don't take a slot that another
            // parameter of the same edge receives into, or the copies would
            // form a cycle (`t = x % y; (x, y) = (y, t)` would swap through a
            // temporary).
            let mut avoid = held.clone();
            let siblings = self.siblings[d.index()].iter();
            avoid.extend(siblings.filter_map(|q| self.slot(*q)));
            self.take(d, lowest(&avoid), &mut held);
        }
    }
}

/// A slot for every named value of `f`, by value; values live at the same time
/// get different slots.
pub fn color(f: &Function) -> Vec<Option<usize>> {
    let dom = Dominators::new(f);
    let mut coloring = Coloring::new(f, &dom);
    coloring.color(&dom);
    coloring.slots
}

/// The names of each function's values, by value, by function: the entry
/// function's first, under an empty name.
pub type ValueNames = IndexMap<Name, Vec<Option<Name>>>;

/// For each function of the graph, by number, those that can be active while it
/// runs: the ones it can be reached from.
fn active_with(graph: &CallGraph) -> Vec<BitSet> {
    let mut active = vec![BitSet::new(); graph.edges.len()];
    for root in 0..graph.edges.len() {
        let mut work = vec![root];
        while let Some(caller) = work.pop() {
            for called in &graph.edges[caller] {
                let g = graph.edges.get_index_of(called).expect("a function");
                if active[g].insert(root) {
                    work.push(g);
                }
            }
        }
    }
    for (g, others) in active.iter_mut().enumerate() {
        others.remove(g);
    }
    active
}

/// A generated MLOG name `_v<k>` for every named value of `program`.
///
/// Across functions, two functions share slots when neither can be active while
/// the other runs, because neither can be reached from the other in the call
/// graph (M7). Each function gets a base above every function that can be
/// active with it; callers are placed before callees, and a recursive
/// function's cycle is placed one function after another, since each can be
/// active with the others.
pub fn name_values(program: &Program) -> ValueNames {
    let graph = CallGraph::new(program);
    let slots: Vec<Vec<Option<usize>>> = ([&program.main].into_iter())
        .chain(program.functions.values())
        .map(color)
        .collect();
    let count = |k: usize| slots[k].iter().flatten().max().map_or(0, |most| most + 1);
    let active = active_with(&graph);
    let mut bases: Vec<Option<usize>> = vec![None; slots.len()];
    for name in [Name::default()].iter().chain(graph.postorder.iter().rev()) {
        let k = graph.edges.get_index_of(name).expect("a function");
        let above = active[k].iter().filter_map(|a| Some(bases[a]? + count(a)));
        bases[k] = Some(above.max().unwrap_or(0));
    }
    (graph.edges.keys().zip(&slots).zip(bases))
        .map(|((name, slots), base)| {
            let base = base.expect("a base for each function");
            let name_of = |slot| Name::new(format!("_v{}", base + slot));
            (*name, slots.iter().map(|s| s.map(name_of)).collect())
        })
        .collect()
}
