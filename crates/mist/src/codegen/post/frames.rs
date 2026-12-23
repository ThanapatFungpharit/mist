//! Hoisting call-frame setup out of loops (CODEGEN.md G14).

use std::collections::{BTreeMap, VecDeque};

use rustc_hash::{FxHashMap, FxHashSet};

use super::view::View;
use super::weigh;
use crate::bits::BitSet;
use crate::codegen::line::{Code, Item, Kind, Line, Weights, is_constant, is_generated};
use crate::graph;
use crate::intern::Name;
use crate::numbers::sum;

/// A safeguard on the loops hoisted out of, one a round.
const ROUNDS: usize = 1_000;
/// How far after setting a return address its call's jump may come.
const CALL_LINES: usize = 4;

/// The control flow hoisting follows: the view's, but a call's jump also goes
/// on to the address it returns to, as a line of its caller would fall through.
/// A return (`set @counter _ret…`, or a pop of the stack) goes nowhere, so the
/// flow of a function never leaves through its returns into some other caller; a
/// return address leads to its line as well as on. Edges to line 0 (`end`, the
/// last line, a jump past the end) are left out: what runs after them starts
/// over, through the preheader again.
struct Frames<'a> {
    view: &'a View,
    /// The line each return address leads to, by the line that sets it.
    addresses: BTreeMap<usize, usize>,
    /// The line each call's jump returns to, by the line of the jump.
    returning: FxHashMap<usize, usize>,
    /// The lines that set the return address of a call found.
    calls: BitSet,
    /// The lines each return may go back to, by the line of the return.
    back_to: BTreeMap<usize, BitSet>,
    /// Whether a line may go to line 0, which starts the run over.
    restarts: Vec<bool>,
    successors: Vec<Vec<usize>>,
    predecessors: Vec<Vec<usize>>,
}

/// A loop with a single entry.
struct Loop {
    lines: BitSet,
    header: usize,
}

impl<'a> Frames<'a> {
    /// `None` when some jump through `@counter` isn't a return whose addresses
    /// are known: any line may then be entered from anywhere.
    fn new(view: &'a View) -> Option<Frames<'a>> {
        let size = view.len();
        let mut frames = Frames {
            back_to: returns(view)?,
            view,
            addresses: BTreeMap::new(),
            returning: FxHashMap::default(),
            calls: BitSet::new(),
            restarts: vec![false; size],
            successors: vec![Vec::new(); size],
            predecessors: vec![Vec::new(); size],
        };
        for (n, line) in view.lines().enumerate() {
            if line.jumps_anywhere {
                continue;
            }
            let out = &mut frames.successors[n];
            out.extend(view.successors(n));
            frames.restarts[n] = out.contains(&0);
            if let Some(label) = line.label().filter(|_| line.gives_address()) {
                let back = view.target(label);
                out.push(back);
                frames.addresses.insert(n, back);
            }
            out.retain(|m| *m != 0);
            out.sort_unstable();
            out.dedup();
        }
        for (n, back) in &frames.addresses {
            if let Some(jump) = call_jump(view, *n) {
                frames.calls.insert(*n);
                frames.returning.insert(jump, *back);
                let out = &mut frames.successors[jump];
                if let Err(at) = out.binary_search(back) {
                    out.insert(at, *back);
                }
            }
        }
        for (n, out) in frames.successors.iter().enumerate() {
            for m in out {
                frames.predecessors[*m].push(n);
            }
        }
        Some(frames)
    }

    /// The strongly connected components of the flow among `nodes` that hold a
    /// cycle, in order of their first line.
    fn components(&self, nodes: &[usize]) -> Vec<BitSet> {
        const OUTSIDE: usize = usize::MAX;
        let mut place = vec![OUTSIDE; self.successors.len()];
        for (k, n) in nodes.iter().enumerate() {
            place[*n] = k;
        }
        let successors: Vec<Vec<usize>> = (nodes.iter())
            .map(|n| {
                let places = self.successors[*n].iter().map(|m| place[*m]);
                places.filter(|k| *k != OUTSIDE).collect()
            })
            .collect();
        let mut found: Vec<BitSet> = (graph::components(&successors).into_iter())
            .filter(|c| c.len() > 1 || successors[c[0]].contains(&c[0]))
            .map(|c| c.into_iter().map(|k| nodes[k]).collect())
            .collect();
        found.sort_by_key(|c| c.iter().next());
        found
    }

    /// Each loop with a single entry, outer loops before the loops within them:
    /// a component of the flow entered at one line, then the components left
    /// without that line, and so on.
    fn loops(&self) -> Vec<Loop> {
        let mut found = Vec::new();
        let mut work = VecDeque::from([(0..self.successors.len()).collect::<Vec<_>>()]);
        while let Some(nodes) = work.pop_front() {
            for lines in self.components(&nodes) {
                let is_entry =
                    |n: &usize| self.predecessors[*n].iter().any(|p| !lines.contains(*p));
                let (entries, rest): (Vec<usize>, Vec<usize>) = lines.iter().partition(is_entry);
                if let [header] = entries[..] {
                    found.push(Loop { lines, header });
                }
                if !entries.is_empty() {
                    work.push_back(rest);
                }
            }
        }
        found
    }

    fn reached(&self, starts: &[usize]) -> BitSet {
        let mut seen: BitSet = starts.iter().copied().collect();
        let mut work = starts.to_vec();
        while let Some(n) = work.pop() {
            for m in &self.successors[n] {
                if seen.insert(*m) {
                    work.push(*m);
                }
            }
        }
        seen
    }

    /// Whether a function entered at `entry` may end the run without returning:
    /// some line it reaches goes nowhere and isn't a return.
    fn may_not_return(&self, entry: usize) -> bool {
        self.reached(&[entry]).iter().any(|m| {
            self.restarts[m] || self.successors[m].is_empty() && !self.back_to.contains_key(&m)
        })
    }

    /// Whether every pass through the loop from its header runs `line` before
    /// it comes back to the header, leaves the loop or ends the run. A call
    /// returns to its loop, unless the function may end the run: `comes_back`
    /// are the lines functions that don't are entered at.
    fn always_passes(&self, l: &Loop, line: usize, comes_back: &[usize]) -> bool {
        if line == l.header {
            return true;
        }
        let mut seen = BitSet::new();
        let mut work = vec![l.header];
        while let Some(n) = work.pop() {
            let out = &self.successors[n];
            if out.is_empty() || self.restarts[n] {
                return false; // ends the run, or returns from the function
            }
            for m in out.iter().copied().filter(|m| *m != line) {
                if m == l.header {
                    return false;
                }
                if !l.lines.contains(m) {
                    if self.returning.contains_key(&n) && comes_back.contains(&m) {
                        continue; // into a function that comes back
                    }
                    return false;
                }
                if seen.insert(m) {
                    work.push(m);
                }
            }
        }
        true
    }

    /// The lines of a loop that can run once before it instead: `set D V` with
    /// `D` a generated variable that nothing else the loop runs writes (its own
    /// lines and every function it calls, all the way down), not live when the
    /// loop is entered, `V` a constant, a return address or a generated variable
    /// that nothing the loop runs writes, on every path through the loop (so
    /// that no path runs more lines).
    fn invariant_sets(&self, l: &Loop) -> Vec<usize> {
        let view = self.view;
        for n in l.lines.iter() {
            if let Some(back) = self.addresses.get(&n)
                && !(l.lines.contains(*back) && self.calls.contains(n))
            {
                return Vec::new(); // a return address out of the loop, or no call
            }
        }
        // The functions the loop calls: what each call's jump goes to.
        let mut entries: Vec<usize> = (l.lines.iter())
            .filter(|n| (self.returning.get(n)).is_some_and(|back| l.lines.contains(*back)))
            .flat_map(|n| view.successors(n))
            .filter(|m| !l.lines.contains(*m) && *m != 0)
            .collect();
        entries.sort_unstable();
        entries.dedup();
        let mut runs = self.reached(&entries);
        runs.union_with(&l.lines);
        // A return into the loop from a line the loop doesn't run.
        if (self.back_to.iter()).any(|(n, back)| !runs.contains(*n) && !back.is_disjoint(&l.lines))
        {
            return Vec::new();
        }
        let mut writes: FxHashMap<Name, usize> = FxHashMap::default();
        for w in runs.iter().flat_map(|n| view.line(n).written()) {
            *writes.entry(w).or_default() += 1;
        }
        let first = view.line(l.header);
        let is_live_on_entry = |x: Name| {
            first.uses.contains(&x) || first.dest != Some(x) && view.is_live_after(l.header, x)
        };
        let is_invariant = |line: &Line| {
            let value = match (line.kind, line.assignment()) {
                (Kind::SetLabel, _) => None,
                (_, Some((_, value))) => Some(value),
                _ => return false,
            };
            line.generated_dest()
                .is_some_and(|dest| writes[&dest] == 1 && !is_live_on_entry(dest))
                && value
                    .is_none_or(|v| is_constant(&v) || is_generated(&v) && !writes.contains_key(&v))
        };
        let candidates: Vec<usize> = (l.lines.iter())
            .filter(|n| is_invariant(view.line(*n)))
            .collect();
        if candidates.is_empty() {
            return candidates;
        }
        entries.retain(|e| !self.may_not_return(*e));
        (candidates.into_iter())
            .filter(|n| self.always_passes(l, *n, &entries))
            .collect()
    }

    /// The jumps into a loop from outside, if a preheader right after the line
    /// before the header can take them: `None` when the loop is entered other
    /// than by jumps and by falling through from the line before.
    fn jumps_into(&self, l: &Loop) -> Option<Vec<usize>> {
        let (view, header) = (self.view, l.header);
        let before = header.checked_sub(1)?;
        let mut jumps = Vec::new();
        for p in &self.predecessors[header] {
            let line = view.line(*p);
            if l.lines.contains(*p) {
            } else if line.is_jump() && line.label().map(|x| view.target(x)) == Some(header) {
                jumps.push(*p);
            } else if *p != before {
                return None;
            }
        }
        if !view.line(before).ends && l.lines.contains(before) {
            return None; // the loop falls into its own header
        }
        // A table entry at the header, or a return address set outside the
        // loop: entered by `@counter`. A call in the loop may return to it.
        let by_table = (view.lines())
            .flat_map(Line::targets)
            .any(|x| view.target(*x) == header);
        let by_return =
            (self.addresses.iter()).any(|(n, back)| *back == header && !l.lines.contains(*n));
        (!by_table && !by_return).then_some(jumps)
    }
}

/// The jump that makes the call whose return address line `n` sets: the first
/// in the straight run after it, within the few lines a call takes (CODEGEN.md
/// §4.1: a pushed address then moves the stack pointer).
fn call_jump(view: &View, n: usize) -> Option<usize> {
    for m in n + 1..view.len().min(n + CALL_LINES) {
        let line = view.line(m);
        if view.is_leader(m) {
            return None;
        }
        if line.always().is_some() {
            return Some(m);
        }
        if line.ends || line.is_jump() || !line.targets().is_empty() {
            return None;
        }
    }
    None
}

/// The lines each return may go back to, by its line. `None` unless every `set
/// @counter x` returns to an address set by a `SetLabel` into `x` (or copied into
/// it from another such variable, a tail call), and no other line jumps through
/// `@counter`. A pop of the stack returns to some pushed address.
fn returns(view: &View) -> Option<BTreeMap<usize, BitSet>> {
    let mut found = BTreeMap::new();
    let mut writers: FxHashMap<Name, Vec<&Line>> = FxHashMap::default();
    let mut pushed = BitSet::new();
    for line in view.lines() {
        for w in line.written() {
            writers.entry(w).or_default().push(line);
        }
        if let Code::PushLabel { label, .. } = line.code {
            pushed.insert(view.target(label));
        }
    }
    for (n, line) in view.lines().enumerate().filter(|(_, l)| l.jumps_anywhere) {
        if line.kind == Kind::PopReturn {
            found.insert(n, pushed.clone());
            continue;
        }
        let (_, from) = line.assignment().filter(|(dest, _)| *dest == "@counter")?;
        let mut back = BitSet::new();
        let mut seen = FxHashSet::default();
        let mut work = vec![from];
        while let Some(x) = work.pop() {
            if !seen.insert(x) {
                continue;
            }
            if !is_generated(&x) {
                return None;
            }
            for w in writers.get(&x).into_iter().flatten() {
                if let Code::SetLabel { label, .. } = w.code {
                    back.insert(view.target(label));
                } else {
                    work.push(w.assignment()?.1);
                }
            }
        }
        found.insert(n, back);
    }
    Some(found)
}

/// Moves invariant `set` lines out of loops, into a preheader that runs once
/// each time the loop is entered: above all the arguments and return address of
/// a call (`set <param> <arg>`, `set _ret<n> <line>`), which the code generator
/// emits on every pass of the loop. Loops are hoisted out of one at a time, outer
/// loops first, until none has a line to move. Returns whether anything moved.
pub fn hoist(view: &mut View, weights: &mut Weights) -> bool {
    let mut changed = false;
    for _ in 0..ROUNDS {
        if !hoist_one(view, weights) {
            break;
        }
        view.apply();
        changed = true;
    }
    changed
}

fn hoist_one(view: &mut View, weights: &mut Weights) -> bool {
    let Some(frames) = Frames::new(view) else {
        return false;
    };
    let found = frames.loops().into_iter().find_map(|l| {
        let moved = frames.invariant_sets(&l);
        let jumps = frames.jumps_into(&l).filter(|_| !moved.is_empty())?;
        Some((l, moved, jumps))
    });
    let Some((l, moved, jumps)) = found else {
        return false;
    };
    // The preheader weighs what enters the loop; the header keeps its weight
    // (CODEGEN.md G11).
    let weight_of = weigh(view, weights);
    let outside = frames.predecessors[l.header]
        .iter()
        .filter(|p| !l.lines.contains(**p));
    let entering = sum(outside.map(|p| weight_of[*p]));
    let preheader = weights.weighed(entering.min(weight_of[l.header]));
    let past = weights.weighed(weight_of[l.header]);
    let mut block = vec![Item::Label(preheader)];
    block.extend(moved.iter().map(|n| view.items[view.pos[*n]].clone()));
    block.push(Item::Label(past));
    for n in moved {
        view.remove(n);
    }
    for p in jumps {
        if let Code::Jump { test, .. } = view.line(p).code {
            view.edit(p, Line::jump(preheader, test));
        }
    }
    view.insert(view.pos[l.header - 1] + 1, block);
    true
}
