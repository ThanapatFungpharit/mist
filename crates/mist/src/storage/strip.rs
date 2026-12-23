//! Strip-mining loops over spanned and packed arrays (STORAGE.md §5.6).
//!
//! A spanned access `a[i]` finds its part with `shr i, s`, the part's block with
//! a table read (`bank`), and its offset with `and i, C - 1`. A packed one finds
//! its word with `idiv i, 53` and its bit with `mod i, 53`. In a loop whose
//! counter `i` steps by 1, the part stays the same for `C` (or 53) iterations in
//! a row. Splitting the loop at those boundaries makes the part an invariant of
//! an inner loop:
//!
//! ```text
//! entry:  ... outer(i0, ...)       ; every edge into the loop
//! outer(i', ...):   branch lessThan i', n ? chunk : exit(...)
//! chunk:  part = shr i', s        ; idiv i', K
//!         off0 = and i', C - 1    ; mod i', K
//!         end  = min (shl (part + 1), s), n      ; mul (part + 1), K
//!         jump inner(i', ..., off0)
//! inner(i, ..., off): branch lessThan i, end ? body : outer(i, ...)
//! body:   ... shr i, s is part, and i, C - 1 is off ...
//! latch:  jump inner(i + 1, ..., off + 1)
//! ```
//!
//! Loop-invariant code motion then moves the `bank` out of the inner loop, into
//! `chunk`: an access in the loop costs nothing over memory but the `off`
//! counter, shared by every access at `i`.
//!
//! **When.** The loop's header has no instructions and is its only exit; it
//! tests `lessThan i, n` with `n` defined outside the loop; its one latch passes
//! `i + 1`; and `i` has a range from 0 up, so truncation, `shr`, `and`, `idiv`
//! and `mod` all agree on it. Inside a chunk, `i` lies in `[part · K, (part + 1)
//! · K)`, so `shr i, s` (or `idiv i, K`) is `part`, and `and i, C - 1` (or
//! `mod i, K`) is `i - part · K`, which starts at `off0` and steps by 1 with
//! `i`. The loop must run at least `MIN_TRIPS` times by its counter's range, so
//! the outer loop's instructions are paid back. The loop may have any number of
//! edges in, as when an `if` with no `else` falls into it: each goes to the
//! outer header with its own arguments.

use indexmap::IndexMap;
use rustc_hash::{FxHashMap, FxHashSet};

use super::PER_WORD;
use crate::analysis::dominators::{Dominators, Loop, loops};
use crate::intern::Name;
use crate::ir::*;
use crate::mlog::{Cmp, OpKind};

/// The fewest iterations, by the counter's range, worth a split.
const MIN_TRIPS: f64 = 8.0;

/// How an index splits into a part and an offset, by the size of a part.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Chunk {
    /// Blocks of a spanned array: `shr` and `and`.
    Spanned(u64),
    /// Words of a packed one: `idiv` and `mod`.
    Packed(u64),
}

impl Chunk {
    fn size(self) -> u64 {
        match self {
            Chunk::Spanned(size) | Chunk::Packed(size) => size,
        }
    }

    /// The operation that gives an index's part.
    fn part(self) -> (OpKind, Operand) {
        match self {
            Chunk::Spanned(size) => (OpKind::Shr, Operand::number(size.ilog2())),
            Chunk::Packed(size) => (OpKind::IDiv, Operand::number(size)),
        }
    }

    /// The one that gives its offset.
    fn offset(self) -> (OpKind, Operand) {
        match self {
            Chunk::Spanned(size) => (OpKind::BitAnd, Operand::number(size - 1)),
            Chunk::Packed(size) => (OpKind::Mod, Operand::number(size)),
        }
    }

    /// The one that gives a part's first index.
    fn start(self) -> (OpKind, Operand) {
        match self {
            Chunk::Spanned(size) => (OpKind::Shl, Operand::number(size.ilog2())),
            Chunk::Packed(size) => (OpKind::Mul, Operand::number(size)),
        }
    }
}

fn is_op(i: &Instr, x: ValueId, (wanted, by): (OpKind, Operand)) -> bool {
    matches!(i, Instr::Op { kind, args, .. } if *kind == wanted && args[..] == [x.into(), by])
}

/// Splits the loops over spanned and packed arrays at their parts' boundaries.
pub(super) fn strip_mine(program: &mut Program) {
    for f in program.each_function_mut() {
        let mut split = FxHashSet::default();
        while let Some(header) = split_one(f, &split) {
            split.insert(header);
        }
    }
}

/// Splits one loop, but those with a header in `done`. Returns its header.
fn split_one(f: &mut Function, done: &FxHashSet<BlockId>) -> Option<BlockId> {
    let dom = Dominators::new(f);
    for l in loops(f, &dom) {
        if done.contains(&l.header) {
            continue;
        }
        let Some(shape) = Shape::of(f, &l, &dom) else {
            continue;
        };
        if let Some(chunk) = best_chunk(f, &l, shape.counter) {
            split(f, &l, &shape, chunk);
            return Some(l.header);
        }
    }
    None
}

/// A loop that can be split.
struct Shape {
    counter: ValueId,
    /// Which parameter of the header the counter is.
    k: usize,
    bound: Operand,
    /// The edges into the loop.
    entries: Vec<(BlockId, usize)>,
    latch: BlockId,
}

impl Shape {
    fn of(f: &Function, l: &Loop, dom: &Dominators) -> Option<Shape> {
        let header = &f[l.header];
        let [latch] = l.latches[..] else {
            return None;
        };
        let Terminator::Branch {
            cmp: Cmp::LessThan,
            left: Operand::Value(counter),
            right: bound,
            then,
            otherwise,
        } = &header.terminator
        else {
            return None;
        };
        let leaves = |b: BlockId| f[b].successors().any(|s| !l.contains(s));
        if !header.instrs.is_empty()
            || !l.contains(then.target)
            || l.contains(otherwise.target)
            || l.blocks().any(|b| b != l.header && leaves(b))
        {
            return None;
        }
        let k = header.params.iter().position(|p| p == counter)?;
        let r = f[*counter].range?;
        if r.lo < 0.0 || r.hi - r.lo < MIN_TRIPS || r.hi > 2_f64.powi(31) {
            return None;
        }
        if let Operand::Value(n) = bound {
            let defines = |b: &Block| {
                b.params.contains(n) || b.instrs.iter().flat_map(Instr::defs).any(|d| d == *n)
            };
            if l.blocks().any(|b| defines(&f[b])) {
                return None;
            }
        }
        let mut outside = dom.predecessors[l.header.index()].clone();
        outside.retain(|p| !l.contains(*p));
        outside.dedup();
        let entries: Vec<(BlockId, usize)> = (outside.into_iter())
            .flat_map(|p| {
                let targets = f[p].successors().enumerate();
                targets
                    .filter(|(_, s)| *s == l.header)
                    .map(move |(n, _)| (p, n))
            })
            .collect();
        let Terminator::Jump(back) = &f[latch].terminator else {
            return None;
        };
        let next = back.args[k].value()?;
        let counts = l.blocks().flat_map(|b| &f[b].instrs).any(|i| match i {
            Instr::Op {
                dest,
                kind: OpKind::Add,
                args,
            } => {
                let (x, one) = (Operand::Value(*counter), Operand::number(1));
                *dest == next && (args[..] == [x, one] || args[..] == [one, x])
            }
            _ => false,
        });
        (counts && !entries.is_empty()).then_some(Shape {
            counter: *counter,
            k,
            bound: *bound,
            entries,
            latch,
        })
    }
}

/// The way of splitting that removes the most instructions from the loop, or
/// makes them invariant.
fn best_chunk(f: &Function, l: &Loop, counter: ValueId) -> Option<Chunk> {
    let blocks = || f.order.iter().filter(|b| l.contains(**b));
    let instrs = || blocks().flat_map(|b| &f[*b].instrs);
    let mut banks = FxHashMap::default();
    for i in instrs() {
        if let Instr::Bank {
            part: Operand::Value(part),
            layout,
            ..
        } = i
        {
            banks.insert(*part, layout.capacity);
        }
    }
    let mut found: IndexMap<Chunk, usize> = IndexMap::new();
    for i in instrs() {
        let Instr::Op { dest, .. } = i else {
            continue;
        };
        if let Some(capacity) = banks.get(dest) {
            let chunk = Chunk::Spanned(*capacity);
            if is_op(i, counter, chunk.part()) {
                *found.entry(chunk).or_default() += 2; // shr and bank
            }
        }
        let chunk = Chunk::Packed(PER_WORD);
        if is_op(i, counter, chunk.part()) {
            *found.entry(chunk).or_default() += 1;
        }
    }
    // A split needs the offsets too: count them.
    let mut best: Option<(Chunk, usize)> = None;
    for (chunk, count) in found {
        let offsets = instrs().filter(|i| is_op(i, counter, chunk.offset()));
        let count = count + offsets.count();
        if best.is_none_or(|(_, most)| count > most) {
            best = Some((chunk, count));
        }
    }
    best.map(|(chunk, _)| chunk)
}

fn split(f: &mut Function, l: &Loop, shape: &Shape, chunk: Chunk) {
    let h = l.header;
    let counter = shape.counter;
    let size = chunk.size() as f64;
    let named = |hint: &str, range| Value {
        ty: Scalar::Number,
        hint: Name::new(hint),
        range,
    };
    // mod keeps a fraction of i: below size, not size - 1.
    let is_integer = matches!(chunk, Chunk::Spanned(_));
    let offsets = |lo, hi| {
        Some(Range {
            lo,
            hi,
            integer: is_integer,
        })
    };
    let Terminator::Branch {
        then, otherwise, ..
    } = f[h].terminator.clone()
    else {
        unreachable!("the loop's test");
    };

    // The outer header: a copy of the header's parameters.
    let inner_params = f[h].params.clone();
    let params: Vec<ValueId> = inner_params.iter().map(|p| f.add_value(f[*p])).collect();
    let passed: Vec<Operand> = params.iter().map(|p| (*p).into()).collect();
    let out = bind(&inner_params, &passed);
    let i = passed[shape.k];

    // The chunk: part, first offset and end.
    let part_range = f[counter].range.map(|r| {
        let part = |x: f64| (x.trunc() / size).floor();
        Range::integers(part(r.lo), part(r.hi))
    });
    let part = f.add_value(named("part", part_range));
    let first = f.add_value(named(
        "off",
        offsets(0.0, if is_integer { size - 1.0 } else { size }),
    ));
    let next = f.new_value(Scalar::Number);
    let limit = f.new_value(Scalar::Number);
    let end = f.add_value(named("end", None));
    let op = |dest, (kind, by), x| Instr::Op {
        dest,
        kind,
        args: vec![x, by],
    };
    let instrs = vec![
        op(part, chunk.part(), i),
        op(first, chunk.offset(), i),
        op(next, (OpKind::Add, Operand::number(1)), part.into()),
        op(limit, chunk.start(), next.into()),
        op(end, (OpKind::Min, shape.bound), limit.into()),
    ];
    let mut args = passed.clone();
    args.push(first.into());
    let chunk_block = f.add_block(Block {
        params: Vec::new(),
        instrs,
        terminator: Terminator::Jump(Edge { target: h, args }),
    });
    let mut exit = otherwise;
    exit.args.iter_mut().for_each(|x| *x = replaced(&out, *x));
    let outer = f.add_block(Block {
        params,
        instrs: Vec::new(),
        terminator: Terminator::Branch {
            cmp: Cmp::LessThan,
            left: i,
            right: shape.bound,
            then: Edge::to(chunk_block),
            otherwise: exit,
        },
    });

    // The inner loop: the header tests the chunk's end and goes back out. It
    // sees one past the chunk's last offset, as the test fails.
    let offset = f.add_value(named("off", offsets(0.0, size)));
    f[h].terminator = Terminator::Branch {
        cmp: Cmp::LessThan,
        left: counter.into(),
        right: end.into(),
        then,
        otherwise: Edge {
            target: outer,
            args: inner_params.iter().map(|p| (*p).into()).collect(),
        },
    };
    f[h].params.push(offset);
    let step = f.add_value(named("off", offsets(1.0, size)));
    let one = (OpKind::Add, Operand::number(1));
    f[shape.latch].instrs.push(op(step, one, offset.into()));
    f.edge_mut((shape.latch, 0)).args.push(step.into());
    for entry in &shape.entries {
        f.edge_mut(*entry).target = outer;
    }

    // Inside: the part and the offset of i are the chunk's.
    let mut inside = Substitution::default();
    for b in l.blocks() {
        f[b].instrs.retain(|i| {
            let new = if is_op(i, counter, chunk.part()) {
                part
            } else if is_op(i, counter, chunk.offset()) {
                offset
            } else {
                return true;
            };
            inside.extend(i.defs().map(|d| (d, new.into())));
            false
        });
    }
    // Outside: the header's parameters are the outer header's.
    for k in 0..f.order.len() {
        let b = f.order[k];
        let sub = if l.contains(b) { &inside } else { &out };
        let block = &mut f[b];
        for i in &mut block.instrs {
            i.map_uses(|x| replaced(sub, x));
        }
        block.terminator.map_uses(|x| replaced(sub, x));
    }
    let at = f.order.iter().position(|b| *b == h);
    let at = at.expect("a block of the function");
    f.order.splice(at..at, [outer, chunk_block]);
}
