//! Placement: which processor runs each function (CALLS.md C8).
//!
//! A program declares processors of up to three speeds (GRAMMAR.md D30). The entry
//! program runs on the main one; any other function that touches nothing but its
//! arguments may run on a helper (C7). Where each goes is chosen by an estimate of
//! the **ticks** one run of the program takes, which models each processor as the
//! game runs it:
//!
//! - each processor has its own instruction pointer and variables, and runs
//!   `Kind::ipt` instructions per tick (2, 8 or 25), all of them every tick;
//! - a helper runs one call at a time: a call to a busy helper starts when the
//!   helper is done with the last;
//! - a remote call starts where the schedule puts it (as early in its block as its
//!   arguments allow) and the program waits where it needs a result, maybe in a
//!   later block (C13); meanwhile both processors run, and a local call to a
//!   function that touches nothing but its arguments moves before the wait;
//! - the program, while it waits, spends its ticks on the wait.
//!
//! Instructions are counted per IR instruction, weighed by the static block
//! frequencies of CODEGEN.md G11, and a function's cost per call is its
//! instructions so weighed, its callees' included. The estimate only has to rank
//! placements; the emulator measures them.

use indexmap::IndexMap;
use rustc_hash::{FxHashMap, FxHashSet};

use super::delay::{Delayed, delay_waits};
use super::extract::decided;
use super::inline::size;
use super::remote::{
    CALL, JOIN, RUN, Remote, Signal, WAIT, WRITE, called_by, callees, expand_calls, is_pure,
};
use super::schedule::{Callees, Links, links, movable, scheduled};
use crate::analysis::calls::CallGraph;
use crate::analysis::dominators::{Dominators, loops};
use crate::analysis::frequency::{BlockFrequencies, LOOP_TRIPS};
use crate::intern::Name;
use crate::ir::*;
use crate::numbers::sum;
use crate::processors::{Helper, Kind};

/// How much a move must cut the estimate to be taken: below it, the estimate's
/// error could make the move a loss.
const IMPROVEMENT: f64 = 0.02;

/// How many times longer than estimated a loop may take, for its move to a slower
/// processor to still pay (CALLS.md C14): the estimate guesses how many laps it makes.
const LONGER: f64 = 4.0;

/// The number of the helper that runs each function placed on one.
pub type Assignment = IndexMap<Name, usize>;

/// Estimates the ticks per run of a program with functions placed on helpers.
pub struct Estimator<'a> {
    program: &'a Program,
    helpers: &'a [Helper],
    /// Instructions the program's own processor runs per tick.
    ipt: f64,
    /// How often each block of each function runs a call, by function.
    runs: IndexMap<Name, Vec<f64>>,
    graph: CallGraph,
    /// Instructions per call of each function, its callees' included.
    costs: FxHashMap<Name, f64>,
    /// Functions whose calls the schedule moves past waits.
    free: FxHashSet<Name>,
    signals: FxHashMap<Name, Signal>,
    /// The calls of each function that the compiler would run itself, by their first
    /// results.
    early: FxHashMap<Name, FxHashSet<ValueId>>,
    /// All that each function calls, directly or not.
    reach: FxHashMap<Name, FxHashSet<Name>>,
}

/// Lines an MLOG instruction takes, about: a copy is mostly coalesced away, a link
/// is its block's name.
fn line(i: &Instr) -> f64 {
    match i {
        Instr::Copy { .. }
        | Instr::Mindustry {
            effect: Effect::Pure,
            ..
        } => 0.0,
        _ => 1.0,
    }
}

/// A branch is a jump; a jump mostly falls through or is duplicated.
fn end(b: &Block) -> f64 {
    match b.terminator {
        Terminator::Branch { .. } | Terminator::Return(_) => 1.0,
        _ => 0.0,
    }
}

/// A call by address: its argument copies, the return address, the jump, the
/// return.
fn call_lines(args: &[Arg]) -> f64 {
    args.len() as f64 + 3.0
}

/// What a helper runs around a call: its idle test, reading the arguments, writing
/// the results and 0.
fn overhead(f: &Function) -> f64 {
    2.0 + f.params.len() as f64 + f.results.len() as f64 + 1.0
}

/// The blocks of `f` in an order where each comes after those it is reached through,
/// and after all that is between a wait that went to it and its call: of a loop and
/// what follows it, a reverse postorder may have either first.
fn timed_after(f: &Function, delayed: &[Delayed]) -> Vec<BlockId> {
    let mut left = f.postorder(|b| f[b].successors().collect());
    left.reverse();
    let mut done: FxHashSet<BlockId> = FxHashSet::default();
    let mut order = Vec::new();
    while !left.is_empty() {
        let is_ready = |b: &BlockId| {
            let mut waits = delayed.iter().filter(|wait| wait.to == *b);
            waits.all(|wait| (wait.between.iter().chain([&wait.from])).all(|x| done.contains(x)))
        };
        let next = left.iter().position(is_ready).expect("no cycle of waits");
        let b = left.remove(next);
        done.insert(b);
        order.push(b);
    }
    order
}

/// The calls in `f` that only calculate, with what is constant once the loops around
/// them are unrolled: where they stay, the compiler runs them itself (OPTIMIZE.md O12,
/// O24). By their first results.
fn run_early(program: &Program, f: &Function) -> FxHashSet<ValueId> {
    let calls = f.instrs().filter_map(|i| match i {
        Instr::Call {
            function,
            dests,
            args,
            ..
        } if is_pure(program, *function) => Some((dests, args)),
        _ => None,
    });
    let calls: Vec<_> = calls.collect();
    if calls.is_empty() {
        return FxHashSet::default();
    }
    let dom = Dominators::new(f);
    let decided = decided(f, &dom, &loops(f, &dom));
    let is_known = |a: &Arg| match a {
        Arg::Scalar(Operand::Const(_)) => true,
        Arg::Scalar(Operand::Value(v)) => decided.contains(v),
        _ => false,
    };
    let known = calls.iter().filter(|(_, args)| args.iter().all(is_known));
    known
        .filter_map(|(dests, _)| match dests.first() {
            Some(Dest::Value(v)) => Some(*v),
            _ => None,
        })
        .collect()
}

/// The time of an instruction, with each function that the program runs itself taking
/// `local[function]` (callees are done first; a call within a recursive cycle counts
/// once, as in `cost`).
fn time_of(i: &Instr, local: &FxHashMap<Name, f64>, early: &FxHashSet<ValueId>) -> f64 {
    match i {
        Instr::Call { dests, .. } if matches!(dests.first(), Some(Dest::Value(v)) if early.contains(v)) => {
            0.0
        }
        Instr::Call { function, args, .. } => {
            call_lines(args) + local.get(function).copied().unwrap_or(0.0)
        }
        _ => line(i),
    }
}

impl<'a> Estimator<'a> {
    pub fn new(program: &'a Program, helpers: &'a [Helper], main: Kind) -> Estimator<'a> {
        let runs = ([(Name::default(), &program.main)].into_iter())
            .chain(program.functions.iter().map(|(name, f)| (*name, f)))
            .map(|(name, f)| (name, BlockFrequencies::new(f).runs))
            .collect();
        let graph = CallGraph::new(program);
        let mut estimator = Estimator {
            program,
            helpers,
            ipt: main.ipt().into(),
            runs,
            costs: FxHashMap::default(),
            free: movable(program),
            signals: (program.functions.keys())
                .map(|name| (*name, Signal::of(program, *name)))
                .collect(),
            reach: (program.functions.iter())
                .map(|(name, f)| (*name, callees(program, called_by(f))))
                .collect(),
            early: ([(Name::default(), &program.main)].into_iter())
                .chain(program.functions.iter().map(|(name, f)| (*name, f)))
                .map(|(name, f)| (name, run_early(program, f)))
                .collect(),
            graph,
        };
        for name in estimator.graph.postorder.clone() {
            let cost = estimator.cost(name);
            estimator.costs.insert(name, cost);
        }
        estimator
    }

    fn function(&self, name: Name) -> &'a Function {
        if name.is_empty() {
            &self.program.main
        } else {
            &self.program.functions[&name]
        }
    }

    /// A recursive function counts as a loop of `LOOP_TRIPS` trips, as G11 takes
    /// it.
    fn trips(&self, name: Name) -> f64 {
        if self.graph.recursive.contains(&name) {
            LOOP_TRIPS
        } else {
            1.0
        }
    }

    fn cost(&self, name: Name) -> f64 {
        let mut total = 0.0;
        for (b, block) in self.function(name).each_block() {
            let weight = self.runs[&name][b.index()];
            let own = block.instrs.iter();
            let own = own.filter(|i| !matches!(i, Instr::Call { .. })).map(line);
            total += weight * (own.sum::<f64>() + end(block));
            for i in &block.instrs {
                if let Instr::Call { function, args, .. } = i {
                    let cost = self.costs.get(function).copied().unwrap_or(0.0);
                    total += weight * (cost + call_lines(args));
                }
            }
        }
        total * self.trips(name)
    }

    /// The estimated ticks of one run with `assignment`.
    pub fn ticks(&self, assignment: &Assignment) -> f64 {
        self.ticks_if(assignment, None)
    }

    /// The same if the function `long` takes [`LONGER`].
    fn ticks_if(&self, assignment: &Assignment, long: Option<Name>) -> f64 {
        let stretch = |name: Name| if long == Some(name) { LONGER } else { 1.0 };
        let mut order: Vec<Name> = assignment.keys().copied().collect();
        order.sort_unstable();
        let remotes = numbered(assignment, self.helpers, &order);
        let is_moved = |name: &Name| remotes.contains_key(name);
        let reach = self.reach.iter();
        let callees = Callees {
            free: self.free.clone(),
            quiet: (reach.filter(|(_, own)| !own.iter().any(is_moved)))
                .map(|(name, _)| *name)
                .collect(),
        };
        let mut local: FxHashMap<Name, f64> = FxHashMap::default();
        for name in self.graph.postorder.iter().chain([&Name::default()]) {
            if is_moved(name) {
                continue;
            }
            let f = self.function(*name);
            let runs = &self.runs[name];
            let early = &self.early[name];
            let time_of = |i: &Instr| time_of(i, &local, early);
            let total = if called_by(f).any(|callee| is_moved(&callee)) {
                self.with_waits(f, runs, &remotes, &callees, &time_of, &stretch)
            } else {
                let mut total = 0.0;
                for (b, block) in f.each_block() {
                    let own = block.instrs.iter().map(&time_of);
                    total += runs[b.index()] * (own.sum::<f64>() + end(block));
                }
                total
            };
            local.insert(*name, total * self.trips(*name) * stretch(*name));
        }
        local[&Name::default()] / self.ipt
    }

    /// The time of one run of `f`, which calls helpers, in the program's instructions:
    /// its blocks, laid out as the schedule will lay them out, with the time spent
    /// waiting.
    fn with_waits(
        &self,
        f: &Function,
        runs: &[f64],
        remotes: &IndexMap<Name, Remote>,
        callees: &Callees,
        time_of: &dyn Fn(&Instr) -> f64,
        stretch: &dyn Fn(Name) -> f64,
    ) -> f64 {
        let mut f = f.clone();
        expand_calls(&mut f, remotes, &self.signals);
        let links = links(f.instrs());
        let delayed = delay_waits(&mut f, callees, &links);
        let mut times = vec![0.0; f.block_count()];
        // What each helper has left to do at the end of each block.
        let mut left: Vec<FxHashMap<Name, f64>> = vec![FxHashMap::default(); f.block_count()];
        let mut total = 0.0;
        for b in &timed_after(&f, &delayed) {
            let weight = runs[b.index()];
            if weight <= 0.0 {
                continue;
            }
            // A wait that came from an earlier block: the program did what is between
            // the two while the helper ran.
            let mut busy = FxHashMap::default();
            for wait in delayed.iter().filter(|wait| wait.to == *b) {
                let before = runs[wait.from.index()];
                let passed = (wait.between.iter()).map(|x| times[x.index()] * runs[x.index()]);
                let started = left[wait.from.index()].get(&wait.helper);
                if before > 0.0
                    && let Some(started) = started
                {
                    let now = f64::max(0.0, started - sum(passed) / before);
                    busy.insert(wait.helper, now);
                }
            }
            let block = std::mem::take(&mut f[*b].instrs);
            let instrs = scheduled(block, callees, &links);
            let time =
                self.block(&instrs, &mut busy, remotes, &links, time_of, stretch) + end(&f[*b]);
            busy.values_mut()
                .for_each(|done| *done = f64::max(0.0, *done - time));
            times[b.index()] = time;
            left[b.index()] = busy;
            total += weight * time;
        }
        total
    }

    /// The time of a block's `instrs`, waits included. `busy` says when each helper is
    /// done, counted from the block's start: before it, and then after it.
    fn block(
        &self,
        instrs: &[Instr],
        busy: &mut FxHashMap<Name, f64>,
        remotes: &IndexMap<Name, Remote>,
        links: &Links,
        time_of: &dyn Fn(&Instr) -> f64,
        stretch: &dyn Fn(Name) -> f64,
    ) -> f64 {
        let helper_of = |x: &Operand| x.value().and_then(|v| links.get(&v)).copied();
        let is_call = |x: &Operand| matches!(x, Operand::Const(Const::Str(v)) if *v == CALL);
        let mut time = 0.0;
        for i in instrs {
            let Instr::Mindustry { name, args, .. } = i else {
                time += time_of(i);
                continue;
            };
            match &args[..] {
                _ if *name == "link" => {}
                [p, _] if *name == WAIT || *name == JOIN => {
                    let helper = helper_of(p).expect("a helper");
                    let done = busy.get(&helper).copied().unwrap_or(0.0);
                    time = f64::max(time, done) + 2.0;
                }
                [p, .., Operand::Const(Const::Number(n))]
                    if (*name == RUN || *name == WRITE && is_call(&args[1]))
                        && let Some(helper) = helper_of(p) =>
                {
                    time += 1.0;
                    let number = n.trunc() as usize;
                    let started = Remote {
                        processor: helper,
                        number,
                    };
                    let done = busy.entry(helper).or_insert(0.0);
                    *done = f64::max(time, *done) + self.work(started, remotes, stretch);
                }
                _ => time += line(i),
            }
        }
        time
    }

    /// How long a helper takes for a call, in the program's instructions.
    fn work(
        &self,
        started: Remote,
        remotes: &IndexMap<Name, Remote>,
        stretch: &dyn Fn(Name) -> f64,
    ) -> f64 {
        let (function, _) = (remotes.iter())
            .find(|(_, remote)| **remote == started)
            .expect("a function placed there");
        let helper = (self.helpers.iter())
            .find(|h| started.processor == *h.name)
            .expect("a helper");
        let work = self.costs[function] * stretch(*function) + overhead(self.function(*function));
        work * self.ipt / f64::from(helper.kind.ipt())
    }

    /// Moves functions to helpers while the estimate improves: each round takes the
    /// single move (an unplaced function to a helper, or a placed one to another)
    /// that cuts the most ticks, if it cuts at least `IMPROVEMENT`. Of moves that
    /// tie, the one to the helper with the least work wins: spread out, later moves
    /// can still overlap. One of `loops` goes to a slower processor only if that also
    /// pays when it takes [`LONGER`].
    pub fn fastest(&self, candidates: &[Name], loops: &[Name]) -> Assignment {
        let mut assignment = Assignment::new();
        let mut current = self.ticks(&assignment);
        loop {
            let mut best: Option<(f64, f64, Name, usize)> = None;
            for name in candidates {
                for helper in 0..self.helpers.len() {
                    if assignment.get(name) == Some(&helper) {
                        continue;
                    }
                    let is_slower = f64::from(self.helpers[helper].kind.ipt()) < self.ipt;
                    if is_slower
                        && loops.contains(name)
                        && !self.pays_if_long(&assignment, *name, helper)
                    {
                        continue;
                    }
                    let ticks = self.ticks_with(&assignment, *name, helper);
                    let placed = assignment.iter().filter(|(_, h)| **h == helper);
                    let work = sum(placed.map(|(n, _)| self.costs[n]));
                    if best.is_none_or(|(t, w, ..)| (ticks, work) < (t, w)) {
                        best = Some((ticks, work, *name, helper));
                    }
                }
            }
            match best {
                Some((ticks, _, name, helper)) if ticks <= current * (1.0 - IMPROVEMENT) => {
                    current = ticks;
                    assignment.insert(name, helper);
                }
                _ => return assignment,
            }
        }
    }

    fn pays_if_long(&self, assignment: &Assignment, name: Name, helper: usize) -> bool {
        let mut moved = assignment.clone();
        moved.insert(name, helper);
        let long = Some(name);
        self.ticks_if(&moved, long) <= self.ticks_if(assignment, long) * (1.0 - IMPROVEMENT)
    }

    fn ticks_with(&self, assignment: &Assignment, name: Name, helper: usize) -> f64 {
        let mut moved = assignment.clone();
        moved.insert(name, helper);
        self.ticks(&moved)
    }

    /// The helper that adds the fewest ticks for `name`, of those that `may_take` it, if
    /// there is one. Of two that tie, the first; or, for a function that acts on a unit
    /// (`is_acting`), the one that runs the least: such calls never overlap, so helpers
    /// of a kind always tie, and what matters is room.
    pub fn cheapest_helper(
        &self,
        assignment: &Assignment,
        name: Name,
        is_acting: bool,
        may_take: impl Fn(usize) -> bool,
    ) -> Option<usize> {
        let rank = |h: usize| {
            let placed = assignment.iter().filter(|(_, to)| **to == h && is_acting);
            let lines = placed.map(|(name, _)| size(self.function(*name))).sum();
            (self.ticks_with(assignment, name, h), lines)
        };
        let ranked = (0..self.helpers.len()).filter(|h| may_take(*h));
        let ranked = ranked.map(|h| (h, rank(h)));
        let best = ranked.min_by(|(_, a): &(usize, (f64, usize)), (_, b)| {
            a.0.total_cmp(&b.0).then(a.1.cmp(&b.1))
        });
        best.map(|(h, _)| h)
    }
}

/// Each function's helper and its number there, numbered in `order`.
pub fn numbered(
    assignment: &Assignment,
    helpers: &[Helper],
    order: &[Name],
) -> IndexMap<Name, Remote> {
    let mut counts = vec![0; helpers.len()];
    let placed = order
        .iter()
        .filter_map(|name| Some((name, assignment.get(name)?)));
    placed
        .map(|(name, helper)| {
            counts[*helper] += 1;
            let remote = Remote {
                processor: Name::new(&*helpers[*helper].name),
                number: counts[*helper],
            };
            (*name, remote)
        })
        .collect()
}
