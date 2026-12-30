//! Pure work on one small integer, as one read of a constant string
//! (OPTIMIZE.md O15).
//!
//! `read v "<codes>" x` gives character `x` of a string in one instruction.
//! So two or more operations that depend on nothing but `x`, an
//! integer proven in `0..MAX_LENGTH - 1`, become one read, when each result is
//! an integer a character can hold, or a bool:
//!
//! ```text
//! t = mul x, x            ; d = text_read [0, 1, 4, 9, 5, ...], x
//! d = mod t, 11
//! ```
//!
//! So do tests of `x` whose every arm only passes constants to one block
//! (`match x { 0 => 31, 1 => 28, ... }`): each parameter is a read.
//!
//! Every result is computed here as the game would (`evaluate`), and only with
//! operations that are exact in both: not the trigonometry, logarithms and
//! float functions, as in constant folding (O4).
//!
//! It runs after storage selection, so loops are unrolled and joins duplicated
//! (O12, O13) first: they may settle the same work at compile time.

use std::collections::BTreeMap;

use indexmap::IndexMap;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::analysis::dispatch::Dispatches;
use crate::analysis::fold::number_of;
use crate::analysis::ranges::integral_values;
use crate::ir::*;
use crate::mlog::{OpKind, Value as Computed, evaluate};
use crate::numbers::{EXACT_INT, is_integer, sum};

/// The longest string: one character per value of the integer.
const MAX_LENGTH: f64 = 1024.0;
/// The most characters of all the strings made here: the game takes 100 KB of
/// code, a character is written in up to six, and constant arrays may take half
/// (STORAGE.md §5.8).
const MAX_TOTAL: usize = 4096;
/// The least estimated steps to save a run: a program that holds constant
/// strings pays a few on its first run, and one on each (CODEGEN.md G9).
const MIN_GAIN: f64 = 8.0;

/// `kind` of `args` where that is certainly what the game computes.
fn compute(kind: OpKind, args: &[Computed]) -> Option<Computed> {
    use OpKind::*;
    match kind {
        Angle | Len | Sin | Cos | Tan | Asin | Acos | Atan | Log | Log10 => return None,
        // Unconfirmed (OPTIMIZE.md §2).
        Shl | Shr if !matches!(args[1], Computed::Number(n) if (0.0..=63.0).contains(&n)) => {
            return None;
        }
        _ => {}
    }
    let result = evaluate(kind, args);
    if kind == Pow {
        // Java's is exact only for integers with an exact result.
        let (Computed::Number(x), Computed::Number(y)) = (args[0], args[1]) else {
            return None;
        };
        let is_whole = is_integer(x) && is_integer(y) && (0.0..=64.0).contains(&y);
        if !is_whole || !matches!(result, Computed::Number(r) if r.abs() < EXACT_INT) {
            return None;
        }
    }
    (result != Computed::Null).then_some(result)
}

/// The character that stands for a result.
fn code(x: Computed, ty: Scalar) -> Option<u16> {
    match x {
        Computed::Bool(b) if ty == Scalar::Bool => Some(b.into()),
        Computed::Number(n) if ty != Scalar::Bool => {
            (is_integer(n) && (0.0..=f64::from(u16::MAX)).contains(&n)).then_some(n as u16)
        }
        _ => None,
    }
}

/// The values of `x`, if it is an integer small enough to index.
fn domain(f: &Function, x: ValueId) -> Option<(usize, usize)> {
    let Value { ty, range, .. } = f[x];
    range
        .filter(|r| ty == Scalar::Number && r.integer && r.lo >= 0.0 && r.hi < MAX_LENGTH)
        .map(|r| (r.lo as usize, r.hi as usize))
}

/// Whether a value of `v`'s type can be computed and stand as a character.
fn is_plain(f: &Function, v: ValueId) -> bool {
    matches!(f[v].ty, Scalar::Number | Scalar::Bool)
}

/// The operations of one block, and what depends on what.
struct Cones<'a> {
    f: &'a Function,
    /// The operation or the string read that defines a value, and its place in the block.
    defs: FxHashMap<ValueId, (usize, &'a Instr)>,
    /// How many times the function uses each value.
    uses: &'a [u32],
    /// The values with a small integer somewhere above them.
    leads: FxHashSet<ValueId>,
}

/// What computes a value from an integer alone.
struct Cone {
    /// How many operations nothing else needs.
    saved: usize,
    from: ValueId,
    /// The values computed, in order.
    values: Vec<ValueId>,
}

impl Cones<'_> {
    /// Where reading `d` from a string saves the most operations: the nearest such value.
    ///
    /// Goes up the block from `d`, over the operations that it needs. Where they need only
    /// one value from further up, they depend on nothing else.
    fn best(&self, d: ValueId) -> Option<Cone> {
        if !self.leads.contains(&d) {
            return None;
        }
        // The operations passed, the value they need, and how many of them that saves.
        let mut found: Option<(usize, ValueId, usize)> = None;
        let mut values = Vec::new();
        let mut saved = 0;
        // How often what is saved uses each value.
        let mut inside: FxHashMap<ValueId, u32> = FxHashMap::default();
        // The values still needed: of the block, by their place, and from outside of it.
        let mut needed = BTreeMap::from([(self.defs[&d].0, d)]);
        let mut outside = None;
        'up: while let Some((_, v)) = needed.pop_last() {
            // What something else reads stays.
            let is_saved = v == d || inside.get(&v) == Some(&self.uses[v.index()]);
            saved += usize::from(is_saved);
            values.push(v);
            for a in self.defs[&v].1.uses() {
                let a = match a {
                    Operand::Value(a) => a,
                    Operand::Const(Const::Number(_) | Const::Bool(_)) => continue,
                    _ => break 'up,
                };
                if is_saved {
                    *inside.entry(a).or_default() += 1;
                }
                if let Some((place, _)) = self.defs.get(&a) {
                    needed.insert(*place, a);
                } else if outside.replace(a).is_some_and(|other| other != a) {
                    break 'up; // two that no string gives
                }
            }
            let mut left = needed.values().copied().chain(outside);
            if let (Some(x), None) = (left.next(), left.next())
                && saved >= 2
                && found.is_none_or(|(.., most)| saved > most)
                && domain(self.f, x).is_some()
            {
                found = Some((values.len(), x, saved));
            }
        }
        let (count, from, saved) = found?;
        values.truncate(count);
        values.reverse();
        Some(Cone {
            saved,
            from,
            values,
        })
    }

    /// Each result of a cone, by the integer, or `None` if a character can't
    /// stand for one.
    fn codes(&self, cone: &Cone) -> Option<Vec<u16>> {
        let (lo, hi) = domain(self.f, cone.from)?;
        let last = cone.values.last()?;
        let results: Vec<u16> = (lo..=hi)
            .map(|k| {
                let mut at = FxHashMap::from_iter([(cone.from, Computed::Number(k as f64))]);
                for v in &cone.values {
                    at.insert(*v, self.result(*v, &at)?);
                }
                code(at[last], self.f[*last].ty)
            })
            .collect::<Option<_>>()?;
        // Below its least value, the integer never goes.
        let mut codes = vec![results[0]; lo];
        codes.extend(results);
        Some(codes)
    }

    /// What `v` is, given what it is computed from: `None` if it is null, or
    /// not certainly what the game gives.
    fn result(&self, v: ValueId, at: &FxHashMap<ValueId, Computed>) -> Option<Computed> {
        let value = |a: Operand| match a {
            Operand::Value(a) => at[&a],
            Operand::Const(Const::Bool(b)) => Computed::Bool(b),
            _ => Computed::Number(number_of(a).expect("a number or a bool")),
        };
        let is_bool = self.f[v].ty == Scalar::Bool;
        let result = match self.defs[&v].1 {
            Instr::TextRead { codes, index, .. } => {
                let index = value(*index).number().trunc();
                if index < 0.0 || !is_plain(self.f, v) {
                    return None;
                }
                Computed::Number(f64::from(*codes.get(index as usize)?))
            }
            Instr::Op { kind, args, .. } => {
                let args: Vec<Computed> = args.iter().map(|a| value(*a)).collect();
                compute(*kind, &args)?
            }
            _ => unreachable!("an operation or a string read"),
        };
        Some(match result {
            // `and 1` into a bool (STORAGE.md §5.5).
            Computed::Number(n) if is_bool => Computed::Bool(n != 0.0),
            _ => result,
        })
    }
}

/// A string read that takes the place of an instruction.
struct Change {
    /// The estimated steps saved.
    gain: f64,
    block: BlockId,
    place: usize,
    dest: ValueId,
    index: ValueId,
    codes: Vec<u16>,
}

/// The operations that one read could do.
fn operations(f: &Function, weights: &[f64]) -> Vec<Change> {
    let mut uses = vec![0; f.value_count()];
    let mut count = |x: Operand| {
        if let Operand::Value(v) = x {
            uses[v.index()] += 1;
        }
    };
    for (_, block) in f.each_block() {
        for i in &block.instrs {
            i.for_each_use(&mut count);
        }
        block.terminator.for_each_use(&mut count);
    }
    let mut found = Vec::new();
    for (b, block) in f.each_block() {
        let mut leads: FxHashSet<ValueId> = FxHashSet::default();
        for i in &block.instrs {
            if let Instr::Op { dest, .. } | Instr::TextRead { dest, .. } = i {
                let mut is_led = false;
                i.for_each_use(|x| {
                    is_led |=
                        (x.value()).is_some_and(|v| leads.contains(&v) || domain(f, v).is_some());
                });
                if is_led {
                    leads.insert(*dest);
                }
            }
        }
        let cones = Cones {
            leads,
            f,
            defs: (block.instrs.iter().enumerate())
                .filter_map(|(n, i)| match i {
                    Instr::Op { dest, .. } | Instr::TextRead { dest, .. } => Some((*dest, (n, i))),
                    _ => None,
                })
                .collect(),
            uses: &uses,
        };
        let mut gone = FxHashSet::default();
        for (n, i) in block.instrs.iter().enumerate().rev() {
            let (Instr::Op { dest, .. } | Instr::TextRead { dest, .. }) = i else {
                continue;
            };
            if gone.contains(dest) || !is_plain(f, *dest) {
                continue;
            }
            let Some(cone) = cones.best(*dest) else {
                continue;
            };
            let Some(codes) = cones.codes(&cone) else {
                continue;
            };
            found.push(Change {
                gain: (cone.saved - 1) as f64 * weights[b.index()],
                block: b,
                place: n,
                dest: *dest,
                index: cone.from,
                codes,
            });
            gone.extend(cone.values);
        }
    }
    found
}

/// Tests that a block's reads and a jump take the place of.
struct ConstantArms {
    block: BlockId,
    value: ValueId,
    target: BlockId,
    /// What each parameter of the target gets: the codes of a string, or the
    /// one operand that every arm passes.
    args: Vec<Result<Vec<u16>, Operand>>,
}

/// Tests whose every arm only passes constants to one block.
fn constant_arms(f: &Function, program: &Program) -> Vec<ConstantArms> {
    let storage = program.storage.as_ref().expect("storage is selected");
    let dispatches = Dispatches {
        f,
        predecessors: &f.predecessors(),
        integral: &integral_values(f),
        enums: &program.enums,
        content: &storage.content,
    };
    let of_block = |b: BlockId| {
        if !dispatches.is_exact(b) {
            return None;
        }
        let d = dispatches.find(b, 1)?;
        if d.outside.is_some() || d.offset != 0 || d.content {
            return None;
        }
        let edges: Vec<&Edge> = d.table.iter().map(|arm| f.edge(*arm)).collect();
        let target = edges[0].target;
        let params = &f[target].params;
        if params.is_empty() || edges.iter().any(|e| e.target != target) {
            return None;
        }
        let args = (params.iter().enumerate())
            .map(|(k, p)| {
                let first = edges[0].args[k];
                if edges.iter().all(|e| e.args[k] == first) {
                    return Some(Err(first));
                }
                let codes = edges.iter().map(|e| constant_code(e.args[k], f[*p].ty));
                codes.collect::<Option<_>>().map(Ok)
            })
            .collect::<Option<_>>()?;
        Some(ConstantArms {
            block: b,
            value: d.value,
            target,
            args,
        })
    };
    f.order.iter().filter_map(|b| of_block(*b)).collect()
}

fn constant_code(a: Operand, ty: Scalar) -> Option<u16> {
    match a.constant()? {
        Const::Variant { number, .. } => u16::try_from(number).ok(),
        Const::Bool(b) => code(Computed::Bool(b), ty),
        Const::Number(n) if ty == Scalar::Number => code(Computed::Number(n.to_f64()), ty),
        _ => None,
    }
}

/// Replaces work on one small integer by reads of constant strings, where
/// `weights`, how often each block of each function runs, `main` first, says
/// that saves enough. Returns whether `program` changed; the operations
/// replaced are left for dead-code elimination.
pub fn tabulate(program: &mut Program, weights: &[Vec<f64>]) -> bool {
    let functions = || {
        [&program.main]
            .into_iter()
            .chain(program.functions.values())
    };
    let mut total = 0.0;
    let mut found = Vec::new();
    // By string, the steps it saves.
    let mut gains: IndexMap<Vec<u16>, f64> = IndexMap::new();
    for (f, weights) in functions().zip(weights) {
        let changes = operations(f, weights);
        total += sum(changes.iter().map(|c| c.gain));
        for c in &changes {
            *gains.entry(c.codes.clone()).or_default() += c.gain;
        }
        let arms = constant_arms(f, program);
        let mut gain = 0.0;
        for a in &arms {
            gain += weights[a.block.index()];
        }
        total += gain;
        found.push((changes, arms));
    }
    if total < MIN_GAIN {
        return false;
    }
    // The strings that save the most first, while they fit.
    gains.sort_by(|_, a, _, b| b.total_cmp(a));
    let mut room = MAX_TOTAL;
    gains.retain(|codes, _| {
        let fits = codes.len() <= room;
        if fits {
            room -= codes.len();
        }
        fits
    });
    let functions = [&mut program.main]
        .into_iter()
        .chain(program.functions.values_mut());
    for (f, (changes, arms)) in functions.zip(found) {
        for c in changes {
            if gains.contains_key(&c.codes) {
                f[c.block].instrs[c.place] = Instr::TextRead {
                    dest: c.dest,
                    codes: c.codes,
                    index: c.index.into(),
                };
            }
        }
        let has_arms = !arms.is_empty();
        for a in arms {
            read_arms(f, a);
        }
        if has_arms {
            f.reorder();
        }
    }
    true
}

/// Puts the reads of what the arms pass in the place of the tests.
fn read_arms(f: &mut Function, arms: ConstantArms) {
    let params = f[arms.target].params.clone();
    let args = (params.iter().zip(arms.args))
        .map(|(p, arg)| match arg {
            Err(same) => same,
            Ok(codes) => {
                let dest = f.add_value(Value {
                    range: None,
                    ..f[*p]
                });
                f[arms.block].instrs.push(Instr::TextRead {
                    dest,
                    codes,
                    index: arms.value.into(),
                });
                dest.into()
            }
        })
        .collect();
    f[arms.block].terminator = Terminator::Jump(Edge {
        target: arms.target,
        args,
    });
}
