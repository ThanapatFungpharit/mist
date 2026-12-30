//! Repeating the bodies of counted loops, so that one test does for several
//! passes (OPTIMIZE.md O21).

use super::unroll::{Copies, close, cycle, period, size};
use crate::analysis::dominators::{Dominators, Loop, loops};
use crate::analysis::fold::{fold, integer_of, number_of};
use crate::analysis::frequency::{BlockFrequencies, LOOP_TRIPS};
use crate::analysis::ranges::{MAX_STEP, mirrored};
use crate::analysis::residues::gcd;
use crate::ir::*;
use crate::mlog::{Cmp, OpKind};
use crate::numbers::EXACT_INT;

/// The most passes one test does for.
const MAX_FACTOR: usize = 16;
/// The most IR instructions the copies of one loop may take.
const MAX_COPIES: usize = 200;
/// How far from 0 a counter may start: the ranges of counters end there (O10).
const FARTHEST: f64 = EXACT_INT / 2.0;

/// A loop that runs while a counter hasn't passed a bound that stays the same.
struct Counted {
    /// Which parameter of the header the counter is.
    k: usize,
    step: i64,
    /// The loop goes on while `counter cmp bound`.
    cmp: Cmp,
    bound: Operand,
    /// Which side of the header's branch stays in the loop.
    stays: usize,
    /// The only edge into the loop.
    entry: (BlockId, usize),
    /// Its laps, if constant.
    laps: Option<usize>,
}

/// The instruction that defines `v`.
fn made(f: &Function, v: ValueId) -> Option<&Instr> {
    f.instrs().find(|i| i.defs().any(|d| d == v))
}

/// `x` and the constant integer added to it, if `y` is `x + c`.
fn stepped(f: &Function, y: Operand) -> Option<(Operand, i64)> {
    let Instr::Op { kind, args, .. } = made(f, y.value()?)? else {
        return None;
    };
    match (kind, &args[..]) {
        (OpKind::Add, [x, c]) if integer_of(*c).is_some() => Some((*x, integer_of(*c)?)),
        (OpKind::Add, [c, x]) => Some((*x, integer_of(*c)?)),
        (OpKind::Sub, [x, c]) => Some((*x, -integer_of(*c)?)),
        _ => None,
    }
}

/// Whether `x` is a whole number that small steps don't take out of the exact
/// ones (O10).
fn is_countable(f: &Function, x: Operand) -> bool {
    let is_near = |r: Range| r.integer && r.magnitude() <= FARTHEST;
    match x {
        Operand::Value(v) => f[v].range.is_some_and(is_near),
        _ => integer_of(x).is_some_and(|n| n.abs() as f64 <= FARTHEST),
    }
}

impl Counted {
    fn find(f: &Function, dom: &Dominators, l: &Loop) -> Option<Counted> {
        let header = &f[l.header];
        let Terminator::Branch {
            cmp,
            left,
            right,
            then,
            otherwise,
        } = &header.terminator
        else {
            return None;
        };
        let stays = l.contains(then.target);
        if !header.instrs.is_empty() || stays == l.contains(otherwise.target) {
            return None;
        }
        let cmp = if stays { *cmp } else { cmp.negate() };
        let place = |x: Operand| header.params.iter().position(|p| x == Operand::Value(*p));
        let (k, cmp, bound) = match (place(*left), place(*right)) {
            (Some(k), None) => (k, cmp, *right),
            (None, Some(k)) => (k, mirrored(cmp), *left),
            _ => return None,
        };
        let is_inside = |v: ValueId| {
            l.blocks().any(|b| {
                f[b].params.contains(&v) || f[b].instrs.iter().flat_map(Instr::defs).any(|d| d == v)
            })
        };
        if bound.value().is_some_and(is_inside) {
            return None;
        }
        let counter = Operand::Value(header.params[k]);
        let mut step = None;
        for latch in &l.latches {
            for e in f[*latch].terminator.edges() {
                if e.target != l.header {
                    continue;
                }
                let (x, c) = stepped(f, e.args[k])?;
                if x != counter || step.is_some_and(|s| s != c) {
                    return None;
                }
                step = Some(c);
            }
        }
        let step = step?;
        let is_towards = match cmp {
            Cmp::LessThan | Cmp::LessThanEq => step > 0,
            Cmp::GreaterThan | Cmp::GreaterThanEq => step < 0,
            _ => false,
        };
        let entry = l.entry(f, dom)?;
        let start = f.edge(entry).args[k];
        if !is_towards || step.abs() as f64 > MAX_STEP || !is_countable(f, start) {
            return None;
        }
        let laps = laps(start, step, cmp, bound);
        Some(Counted {
            k,
            step,
            cmp,
            bound,
            stays: usize::from(!stays),
            entry,
            laps,
        })
    }
}

/// How often a loop runs, from constants.
fn laps(start: Operand, step: i64, cmp: Cmp, bound: Operand) -> Option<usize> {
    let (from, to) = (integer_of(start)?, number_of(bound)?);
    let far = (to - from as f64) / step as f64;
    let is_strict = matches!(cmp, Cmp::LessThan | Cmp::GreaterThan);
    let n = if is_strict {
        far.ceil()
    } else {
        far.floor() + 1.0
    };
    let n = n.max(0.0);
    if n > FARTHEST {
        return None;
    }
    // The last pass is one, and the next one isn't.
    let goes_on = |lap: f64| {
        let at = Operand::number(from + (lap as i64) * step);
        fold(cmp.op(), &[at, bound])
    };
    let is_right = goes_on(n) == Some(Const::Bool(false))
        && (n == 0.0 || goes_on(n - 1.0) == Some(Const::Bool(true)));
    is_right.then_some(n as usize)
}

/// What a number of copies saves on each lap besides tests.
struct Saving {
    /// The copies must be a multiple of this many.
    of: usize,
    saved: f64,
}

/// What repeating the body of `l` settles: copies of values handed on (O19),
/// values that cycle, and the remainders of its counter.
fn savings(f: &Function, l: &Loop, counted: &Counted) -> Vec<Saving> {
    let mut found = Vec::new();
    let mut add = |of: usize, saved: f64| {
        if (2..=MAX_FACTOR).contains(&of) {
            found.push(Saving { of, saved });
        }
    };
    add(period(f, l), 1.0);
    if let Some(cycle) = cycle(f, l, counted.entry) {
        add(cycle.laps, cycle.saved);
    }
    if integer_of(f.edge(counted.entry).args[counted.k]).is_none() {
        return found;
    }
    let counter = f[l.header].params[counted.k].into();
    let counts = |x: Operand| x == counter || stepped(f, x).is_some_and(|(y, _)| y == counter);
    for i in l.blocks().flat_map(|b| &f[b].instrs) {
        let Instr::Op { kind, args, .. } = i else {
            continue;
        };
        let by = match (kind, &args[..]) {
            (OpKind::Mod, [x, d]) if counts(*x) => integer_of(*d),
            (OpKind::BitAnd, [x, mask] | [mask, x]) if counts(*x) => {
                let next = integer_of(*mask).map(|n| n + 1);
                next.filter(|n| u64::try_from(*n).is_ok_and(u64::is_power_of_two))
            }
            _ => None,
        };
        if let Some(by) = by.filter(|by| *by > 1) {
            // It, and a test or another operation on it.
            let laps = i128::from(by) / gcd(by.into(), counted.step.into());
            add(usize::try_from(laps).unwrap_or(usize::MAX), 2.0);
        }
    }
    found
}

/// How many copies of a loop of `size` IR instructions, which runs `laps` times,
/// one test should do for: as many as run the fewest instructions.
fn factor(counted: &Counted, laps: f64, size: usize, savings: &[Saving], room: usize) -> usize {
    let room = room.min(MAX_COPIES);
    let steps = |n: usize| {
        let copies = n as f64;
        let tests = match counted.laps {
            // The passes left over have no tests: they are unrolled.
            Some(laps) => (laps / n) as f64 + 1.0,
            // The bound of the copies, their tests, and those of the passes left
            // over, half a round on average.
            None => 1.0 + laps / copies + 1.0 + (copies - 1.0) / 2.0 + 1.0,
        };
        let settled = savings.iter().filter(|s| n.is_multiple_of(s.of));
        let settled: f64 = settled.map(|s| s.saved).sum();
        let repeated = match counted.laps {
            Some(laps) => laps as f64,
            None => (laps - (copies - 1.0) / 2.0).max(0.0),
        };
        tests - settled * repeated
    };
    let lines = |n: usize| (n + counted.laps.map_or(0, |laps| laps % n)) * size;
    let mut best = (laps + 1.0, 1);
    for n in 2..=MAX_FACTOR {
        if lines(n) <= room && counted.laps.is_none_or(|laps| laps >= n) && steps(n) < best.0 {
            best = (steps(n), n);
        }
    }
    best.1
}

/// Repeats the body of each innermost counted loop, with one test for all the
/// copies (O21). Returns the IR instructions added. `f` has no unreachable
/// blocks.
pub fn repeat_counted(f: &mut Function, budget: usize) -> usize {
    let mut total = 0;
    let mut dom = Dominators::new(f);
    let found = loops(f, &dom);
    if found.is_empty() {
        return 0;
    }
    let frequencies = BlockFrequencies::new(f);
    let mut chosen: Vec<(f64, &Loop, Counted, usize)> = Vec::new();
    for l in &found {
        if (found.iter()).any(|other| other.header != l.header && l.contains(other.header)) {
            continue;
        }
        let Some(counted) = Counted::find(f, &dom, l) else {
            continue;
        };
        let runs = frequencies.runs[l.header.index()];
        let enters = {
            let chances = &frequencies.chances[counted.entry.0.index()];
            let chance = chances.iter().find(|(b, _)| *b == l.header);
            frequencies.runs[counted.entry.0.index()] * chance.map_or(0.0, |(_, p)| *p)
        };
        let laps = match counted.laps {
            Some(laps) => laps as f64,
            None if enters > 0.0 => (runs / enters - 1.0).max(0.0),
            None => LOOP_TRIPS,
        };
        let size = size(f, l);
        if 2 * size > MAX_COPIES.min(budget) {
            continue;
        }
        let n = factor(&counted, laps, size, &savings(f, l, &counted), budget);
        if n > 1 {
            chosen.push((runs, l, counted, n));
        }
    }
    // The hottest first, while there is room.
    chosen.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, l, counted, n) in chosen {
        let cost = n * size(f, l);
        if cost > budget - total {
            continue;
        }
        if total > 0 {
            dom = Dominators::new(f);
        }
        let entry = l.entry(f, &dom).expect("a counted loop");
        repeat(f, &dom, l, &Counted { entry, ..counted }, n);
        total += cost;
    }
    total
}

/// Puts `n` copies of `l` before it, in a loop of their own that runs while
/// `n` more passes are sure.
fn repeat(f: &mut Function, dom: &Dominators, l: &Loop, counted: &Counted, n: usize) {
    close(f, l.numbers(), dom);
    let copies = Copies::new(f, l, n);
    let own = copies.originals.len();
    let header = copies.originals.iter().position(|b| *b == l.header);
    let header = header.expect("the loop's header");
    let first = copies.header;
    // From the last copy back to the first.
    for b in &copies.blocks[(n - 1) * own..] {
        for e in f[*b].terminator.edges_mut() {
            if e.target == l.header {
                e.target = first;
            }
        }
    }
    // Each copy's counter is the first one's, some steps on.
    let counter = f[first].params[counted.k];
    for (j, blocks) in copies.blocks.chunks(own).enumerate() {
        let next = copies.blocks.get((j + 1) * own + header).copied();
        let next = next.unwrap_or(first);
        let steps: Vec<Operand> = (blocks.iter())
            .flat_map(|b| f[*b].terminator.edges())
            .filter(|e| e.target == next)
            .map(|e| e.args[counted.k])
            .collect();
        let by = Operand::number((j as i64 + 1) * counted.step);
        for b in blocks {
            for i in &mut f[*b].instrs {
                if let Instr::Op { dest, kind, args } = i
                    && steps.contains(&(*dest).into())
                {
                    (*kind, *args) = (OpKind::Add, vec![counter.into(), by]);
                }
            }
        }
        if j > 0 {
            let edge = f[blocks[header]].terminator.edges().nth(counted.stays);
            let edge = edge.expect("the way into the loop").clone();
            f[blocks[header]].terminator = Terminator::Jump(edge);
        }
    }
    // The first copy's test: are all the passes sure?
    let ahead = (n as i64 - 1) * counted.step;
    let mut instrs = Vec::new();
    let is_whole = integer_of(counted.bound).is_some()
        || (counted.bound.value()).is_some_and(|v| f[v].range.is_some_and(|r| r.integer));
    // With a fraction, `bound - ahead` may round up to a whole number, which only
    // a strict test can't mistake for a pass more.
    let cmp = match counted.cmp {
        Cmp::LessThanEq if !is_whole => Cmp::LessThan,
        Cmp::GreaterThanEq if !is_whole => Cmp::GreaterThan,
        cmp => cmp,
    };
    let limit = match fold(OpKind::Sub, &[counted.bound, Operand::number(ahead)]) {
        Some(limit) => limit.into(),
        None => {
            let limit = f.new_value(Scalar::Number);
            instrs.push(Instr::Op {
                dest: limit,
                kind: OpKind::Sub,
                args: vec![counted.bound, Operand::number(ahead)],
            });
            limit.into()
        }
    };
    let mut args: Vec<Operand> = f[first].params.iter().map(|p| (*p).into()).collect();
    if let (Some(laps), Some(start)) = (
        counted.laps,
        integer_of(f.edge(counted.entry).args[counted.k]),
    ) {
        args[counted.k] = Operand::number(start + (laps - laps % n) as i64 * counted.step);
    }
    let into = f[first].terminator.edges().nth(counted.stays);
    let into = into.expect("the way into the loop").clone();
    f[first].terminator = Terminator::Branch {
        cmp,
        left: counter.into(),
        right: limit,
        then: into,
        otherwise: Edge {
            target: l.header,
            args,
        },
    };
    let mut enter = f.edge(counted.entry).clone();
    enter.target = first;
    let pre = f.add_block(Block {
        params: Vec::new(),
        instrs,
        terminator: Terminator::Jump(enter),
    });
    *f.edge_mut(counted.entry) = Edge::to(pre);
    let at = f.order.iter().position(|b| *b == copies.originals[0]);
    let at = at.expect("a block of the function");
    f.order
        .splice(at..at, std::iter::once(pre).chain(copies.blocks));
}
