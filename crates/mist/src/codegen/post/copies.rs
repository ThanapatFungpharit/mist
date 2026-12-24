//! Rewrites that read through copies of values and take out what nothing reads
//! (CODEGEN.md G10).

use rustc_hash::{FxHashMap, FxHashSet};

use super::view::View;
use crate::bits::BitSet;
use crate::codegen::line::{
    Code, Kind, Line, Test, is_constant, is_generated, is_number, is_shared, is_temporary, outputs,
};
use crate::intern::Name;

/// How far ahead fusion looks for the `set` that copies a result.
const FUSE_WINDOW: usize = 8;

/// `line` with each token it reads replaced by what `f` gives for it, or `None`
/// when that changes nothing.
pub fn substituted(line: &Line, f: impl Fn(Name) -> Option<Name>) -> Option<Line> {
    if !line.uses.iter().any(|u| f(*u).is_some()) {
        return None;
    }
    match &line.code {
        Code::Jump {
            label,
            test: Some(test),
        } => {
            // A jump can't hold every value, such as `null`.
            let holds = |t: &Name| {
                is_number(t)
                    || is_generated(t)
                    || is_shared(t)
                    || t.starts_with('@') && *t != "@counter"
            };
            let read = |x: Name| f(x).filter(holds).unwrap_or(x);
            let new = Test {
                x: read(test.x),
                y: read(test.y),
                ..*test
            };
            (new != *test).then(|| Line::jump(*label, Some(new)))
        }
        Code::Plain(tokens) => {
            let results = outputs(tokens);
            if !line.maybe.is_empty() && results.is_none() {
                return None;
            }
            let results = results.unwrap_or(&[]);
            let first = if line.kind == Kind::Op { 3 } else { 1 };
            let mut new = tokens.clone();
            for (n, token) in new.iter_mut().enumerate().skip(first) {
                if !results.contains(&n) && line.kind.dest() != Some(n) {
                    *token = f(*token).unwrap_or(*token);
                }
            }
            (new != *tokens).then(|| Line::plain(new).with_longest(line.longest))
        }
        _ => None,
    }
}

/// What a `set` of a generated variable to a constant or another one copies.
fn copy(line: &Line) -> Option<(Name, Name)> {
    line.assignment()
        .filter(|(dest, from)| is_generated(dest) && (is_constant(from) || is_generated(from)))
}

/// A copy into a temporary.
pub fn temporary_copy(line: &Line) -> Option<(Name, Name)> {
    copy(line).filter(|(dest, from)| is_temporary(dest) && from != dest)
}

/// What some variables are known to hold: a constant or another variable.
#[derive(Default)]
struct Held(FxHashMap<Name, Name>);

impl Held {
    /// Forgets what was known of the variables `line` writes.
    fn forget(&mut self, line: &Line) {
        if !self.0.is_empty() {
            for w in line.written() {
                self.0.remove(&w);
                self.0.retain(|_, v| *v != w);
            }
        }
    }
}

/// `set X @b` then a line reading `X` once, after which `X` is dead: that line
/// reads `@b` itself. A built-in may change between any two lines, so only the
/// very next line takes it, as one read: it then observes `@b` one line later,
/// which the program can't tell apart. An exported variable, which another
/// processor may write between any two lines, is taken the same way
/// (MINDUSTRY.md W6).
pub fn read_builtins(view: &mut View) -> bool {
    let mut changed = false;
    let mut n = 0;
    while n + 1 < view.len() {
        let next = n + 1;
        n += 1;
        let Some((x, from)) = view.line(next - 1).assignment() else {
            continue;
        };
        let is_read = from.starts_with('@') && from != "@counter" || is_shared(&from);
        if !is_generated(&x) || !is_read || view.is_leader(next) {
            continue;
        }
        let line = view.line(next);
        if line.uses.iter().filter(|u| **u == x).count() != 1
            || line.dest != Some(x) && view.is_live_after(next, x)
        {
            continue;
        }
        if let Some(new) = substituted(line, |u| (u == x).then_some(from)) {
            view.remove(next - 1);
            view.edit(next, new);
            n += 1;
            changed = true;
        }
    }
    changed
}

/// In a straight run of lines: after `set t x`, a read of `t` reads `x` while
/// neither changes. `x` is a constant or a generated variable: a built-in such
/// as `@tick` may change between lines.
pub fn propagate_copies(view: &mut View) -> bool {
    let mut changed = false;
    let mut held = Held::default();
    for n in 0..view.len() {
        if view.is_leader(n) {
            held.0.clear();
        }
        if !held.0.is_empty()
            && let Some(new) = substituted(view.line(n), |u| held.0.get(&u).copied())
        {
            view.replace(n, new);
            changed = true;
        }
        let line = view.line(n);
        held.forget(line);
        held.0.extend(temporary_copy(line));
        if line.ends {
            held.0.clear();
        }
    }
    changed
}

/// The lines reached from `starts` without going through one of `stop`.
fn reach(view: &View, starts: impl IntoIterator<Item = usize>, stop: &BitSet) -> BitSet {
    let mut seen = BitSet::with_capacity(view.len());
    let mut work: Vec<usize> = starts.into_iter().filter(|s| !stop.contains(*s)).collect();
    while let Some(n) = work.pop() {
        if seen.insert(n) {
            work.extend(
                view.successors(n)
                    .filter(|s| !stop.contains(*s) && !seen.contains(*s)),
            );
        }
    }
    seen
}

/// Copy propagation past jumps: where every line that writes `t`, a temporary,
/// is the same `set t x`, a read of `t` reads `x` when every path to it runs
/// one of them and none writes `x` after it and before the read. Tail
/// duplication makes several of a `set`. One variable at a time: the reads it
/// changes are another's to check again.
pub fn propagate_across_jumps(view: &mut View) -> bool {
    let mut writers: indexmap::IndexMap<Name, Vec<usize>, rustc_hash::FxBuildHasher> =
        indexmap::IndexMap::default();
    let mut reads: FxHashMap<Name, Vec<usize>> = FxHashMap::default();
    for (n, line) in view.lines().enumerate() {
        for w in line.written() {
            writers.entry(w).or_default().push(n);
        }
        for u in line.variables_read() {
            reads.entry(u).or_default().push(n);
        }
    }
    for (t, defs) in &writers {
        let Some(used) = reads.get(t).filter(|_| is_temporary(t)) else {
            continue;
        };
        let first = view.line(defs[0]).assignment();
        let Some((_, x)) = temporary_copy(view.line(defs[0])) else {
            continue;
        };
        if defs.iter().any(|n| view.line(*n).assignment() != first) {
            continue;
        }
        let stop: BitSet = defs.iter().copied().collect();
        let used: BitSet = used.iter().copied().collect();
        if !used.is_disjoint(&reach(view, [0], &stop)) {
            continue; // a read no `set` comes before
        }
        let after = |lines: &mut dyn Iterator<Item = usize>| {
            let next: Vec<usize> = lines.flat_map(|n| view.successors(n)).collect();
            reach(view, next, &stop)
        };
        if is_generated(&x) {
            let copied = after(&mut defs.iter().copied());
            let mut spoilt = copied
                .iter()
                .filter(|m| view.line(*m).written().any(|w| w == x));
            if !used.is_disjoint(&after(&mut spoilt)) {
                continue;
            }
        }
        let new: Vec<(usize, Line)> = (used.iter())
            .filter_map(|n| {
                let new = substituted(view.line(n), |u| (u == *t).then_some(x))?;
                Some((n, new))
            })
            .collect();
        if !new.is_empty() {
            for (n, line) in new {
                view.replace(n, line);
            }
            return true;
        }
    }
    false
}

/// Takes out a line that only writes a generated variable which no path reads
/// before it is written again, and a `set` of a variable to itself.
pub fn remove_dead(view: &mut View) -> bool {
    let mut changed = false;
    for n in 0..view.len() {
        let line = view.line(n);
        let is_dead = line.kind.is_pure()
            && !line.jumps_anywhere
            && (line.generated_dest()).is_some_and(|dest| !view.is_live_after(n, dest));
        if is_dead || line.assignment().is_some_and(|(dest, from)| dest == from) {
            view.remove(n);
            changed = true;
        }
    }
    changed
}

/// `A = …` then, later in the same straight run, `set X A`, with nothing in
/// between touching `A` or `X`, and `A` dead after the copy: the line writes `X`
/// itself, and the copy goes. An exported variable is fused only from the very
/// next line, so its write moves by no more than a line.
pub fn fuse(view: &mut View) -> bool {
    let mut changed = false;
    let mut n = 0;
    while n < view.len() {
        let line = view.line(n);
        let first = n;
        let after = first + 1;
        n = after;
        let (Some(a), Some(at)) = (line.generated_dest(), line.kind.dest()) else {
            continue;
        };
        if line.ends {
            continue;
        }
        for m in after..view.len().min(after + FUSE_WINDOW) {
            if view.is_leader(m) {
                break;
            }
            let next = view.line(m);
            if let Some((x, from)) = next.assignment()
                && from == a
                && x != a
                && (is_generated(&x) || m == after && is_shared(&x))
                && !view.is_live_after(m, a)
                && (after..m).all(|k| {
                    let between = view.line(k);
                    !between.uses.contains(&x) && between.written().all(|w| w != x)
                })
            {
                let mut tokens = line.tokens().to_vec();
                tokens[at] = x;
                view.edit(first, Line::plain(tokens));
                view.remove(m);
                n = m + 1;
                changed = true;
                break;
            }
            // A line in between may not read or write A, nor leave the run.
            if next.ends
                || !next.targets().is_empty()
                || next.is_jump()
                || next.uses.contains(&a)
                || next.written().any(|w| w == a)
            {
                break;
            }
        }
    }
    changed
}

/// An operation on constants and generated variables that a line before it in the
/// same straight run made already, with nothing it reads written since: it goes
/// when its variable still holds the result, and copies the variable that does
/// otherwise. A loop's test copied in front of it leaves such pairs, as does the
/// first test of a `while` inside an `if` on the same condition.
pub fn reuse_operations(view: &mut View) -> bool {
    let mut changed = false;
    // The operations made, without where their results go, and where those are.
    let mut made: Vec<(Vec<Name>, Name)> = Vec::new();
    for n in 0..view.len() {
        if view.is_leader(n) {
            made.clear();
        }
        let line = view.line(n);
        let operation = line.generated_dest().filter(|_| {
            matches!(line.kind, Kind::Op | Kind::Lookup)
                && line.tokens()[1] != "rand"
                && (line.uses.iter())
                    .all(|u| is_constant(u) || is_generated(u) || *u == line.tokens()[1])
        });
        let operation = operation.map(|dest| {
            let mut tokens = line.tokens().to_vec();
            tokens[line.kind.dest().expect("an operation")] = Name::default();
            (tokens, dest)
        });
        let known = operation.as_ref().and_then(|(tokens, _)| {
            let found = made.iter().find(|(other, _)| other == tokens);
            found.map(|(_, holder)| *holder)
        });
        if let (Some((_, dest)), Some(holder)) = (&operation, known) {
            changed = true;
            if holder == *dest {
                view.remove(n);
                continue;
            }
            view.edit(n, Line::set(*dest, holder));
        }
        let line = view.line(n);
        for w in line.written() {
            made.retain(|(tokens, holder)| *holder != w && !tokens.contains(&w));
        }
        if let Some((tokens, dest)) = operation
            && known.is_none()
            && !tokens.contains(&dest)
        {
            made.push((tokens, dest));
        }
        if line.ends {
            made.clear();
        }
    }
    changed
}

/// `set X v` where `X`, a generated variable, already holds `v`, a constant or
/// a generated variable: it goes. What each variable holds is known along a
/// straight run of lines and, with `across_calls`, across a call that returns
/// to the line after its jump, where nothing but that return enters: what the
/// called function writes, and every function it calls, is forgotten there, the
/// rest kept. So a parameter set to the same constant for two calls in a row is
/// set once, when the function doesn't write it.
///
/// Across calls only once tail duplication is done: the second `set` is what
/// copy propagation, which stops at the return address, takes the value from
/// into a copy of the function made after the call.
pub fn remove_repeated_sets(view: &mut View, across_calls: bool) -> bool {
    let after_call = if across_calls {
        call_returns(view)
    } else {
        FxHashMap::default()
    };
    let mut held = Held::default();
    let mut carried: Option<Held> = None;
    let mut written_by: FxHashMap<usize, FxHashSet<Name>> = FxHashMap::default();
    let mut changed = false;
    for n in 0..view.len() {
        let kept = carried.take();
        if view.is_leader(n) {
            held = kept.unwrap_or_default();
        }
        let line = view.line(n);
        let copied = copy(line);
        if let Some((dest, value)) = copied
            && held.0.get(&dest) == Some(&value)
        {
            view.remove(n);
            changed = true;
            continue;
        }
        held.forget(line);
        held.0.extend(copied.filter(|(dest, value)| dest != value));
        if let Some(entry) = after_call.get(&n)
            && !held.0.is_empty()
        {
            let writes = written_by.entry(*entry);
            let writes = writes.or_insert_with(|| called_writes(view, *entry));
            let mut kept = std::mem::take(&mut held);
            (kept.0).retain(|k, v| !writes.contains(k) && !writes.contains(v));
            carried = Some(kept);
        }
        if line.ends {
            held.0.clear();
        }
    }
    changed
}

/// The calls whose return address is the line right after their jump, which
/// nothing else enters (no jump, no table, no other return address, and the
/// jump doesn't fall through): what the function each one calls is entered at,
/// by the line of the call's jump. Empty when some line may jump anywhere
/// through `@counter` other than to a return address.
fn call_returns(view: &View) -> FxHashMap<usize, usize> {
    let size = view.len();
    let mut found = FxHashMap::default();
    if (0..size).any(|n| view.line(n).jumps_anywhere && !view.is_return(n)) {
        return found;
    }
    // How many lines name each line as a place to go, and the lines that set
    // each as a return address.
    let mut entered = vec![0; size];
    let mut addressed: Vec<Vec<usize>> = vec![Vec::new(); size];
    for (n, line) in view.lines().enumerate() {
        for label in line.labels() {
            let t = view.target(label);
            entered[t] += 1;
            if line.gives_address() {
                addressed[t].push(n);
            }
        }
    }
    for (back, setters) in addressed.iter().enumerate().skip(1) {
        let jump = back - 1;
        let ([setter], Some(label)) = (&setters[..], view.line(jump).always()) else {
            continue;
        };
        let is_straight = *setter < jump && !(setter + 1..=jump).any(|m| view.is_leader(m));
        let entry = view.target(label);
        if entered[back] == 1 && is_straight && entry != 0 {
            found.insert(jump, entry);
        }
    }
    found
}

/// The variables a function entered at `entry` may write, and every function it
/// calls: the lines it reaches, a call going on to its return address and a
/// return going nowhere further.
fn called_writes(view: &View, entry: usize) -> FxHashSet<Name> {
    let mut seen = BitSet::with_capacity(view.len());
    let mut writes = FxHashSet::default();
    let mut work = vec![entry];
    while let Some(n) = work.pop() {
        if !seen.insert(n) {
            continue;
        }
        let line = view.line(n);
        writes.extend(line.written());
        if view.is_return(n) {
            continue;
        }
        work.extend(view.successors(n));
        if line.gives_address() {
            work.extend(line.label().map(|l| view.target(l)));
        }
    }
    writes
}
