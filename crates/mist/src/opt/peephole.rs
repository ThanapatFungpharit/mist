//! Algebraic identities that need a non-null operand (OPTIMIZE.md §2, O4), and
//! branches on a stored comparison.
//!
//! `x + 0` and `x * 1` are `x` only if `x` isn't `null` at run time: `null + 0`
//! is `0`, which prints differently from `null`. A value is known not to be
//! `null` when it is a constant or has a range (O10). It may be `null` where
//! nothing tells the two apart: when the result only goes into arithmetic,
//! ordered comparisons and operations such as `Unit.move`, which read `null` as
//! 0. A sum's first step, `0 + x`, is mostly one of these.
//!
//! A chain of constant steps, `(y + 1) + 2` or `(y * 2) * 3`, becomes one step,
//! `y + 3` or `y * 6`, when both round the same: for additions, an integer `y`
//! whose sums all stay within 2^53; for products, an integer `y` whose
//! products do, or a step by a power of two, which only scales (O14). Bitwise
//! `|`, `&` and `^` chain the same way when `y` has a range within
//! `[-2^53, 2^53)` and the constants are integers there. The first step stays
//! if anything else uses it.
//!
//! `floor(x / d)` becomes `idiv x d` when `x / d` is surely finite (O16):
//! MLOG's `idiv` is `Math.floor(x / d)` over the same double quotient, and only
//! an infinite quotient tells them apart, `floor` of the stored `null` being
//! `0` where `idiv` keeps `null`. The divisor must be a constant or a ranged
//! value that excludes 0, and either at least 1 in magnitude or small enough
//! that the dividend's finite range can't overflow. The division stays if
//! anything else uses it.
//!
//! A branch on `b == true` where `b = a < c` branches on `a < c` itself,
//! through any `not`: `op` and `jump` compare with the same functions
//! (`LogicOp`/`ConditionOp`), so the jump is the same instruction count and the
//! `op` becomes dead once no other use needs `b`.
//!
//! A branch on one bit, `b == true` where `b = (w shr k) and 1` with a constant
//! `k` from 1 to 52, as a packed `bool` is read (STORAGE.md §5.5), branches on
//! `(w and 2^k) != 0`: `shr` and `and` both truncate to a long, so bit `k` is
//! the same, and the `shr` goes (O9). Only when nothing else uses `b` or the
//! shifted word: elsewhere `b` must stay the `bool` 0 or 1 (CODEGEN.md G2).
//!
//! A sensed team compared with a team constant other than `@derelict` compares
//! the id `sensor` gave instead (O9, MINDUSTRY.md W3), so the `lookup` goes if
//! nothing else needs the `Team`. `null` reads as id 0, which is
//! `@derelict`'s: that one is compared as a team.

use rustc_hash::FxHashMap;

use super::Context;
use crate::analysis::fold::{bool_of, number, number_of};
use crate::ir::*;
use crate::mlog::{Cmp, OpKind};
use crate::numbers::{EXACT_INT, Number, is_integer};
use crate::semantics::catalog::{Operation, TEAM_OF, TEAMS, operation};

/// Rewrites operations that equal one of their operands into copies, chains of
/// constant steps into one step, branches on a stored comparison into branches
/// on the comparison, branches on one shifted bit into branches on a mask, and
/// floor of a quotient into `idiv`.
pub fn peephole(f: &mut Function, _: &Context) -> bool {
    let mut changed = compare_team_ids(f);
    let mut ops = Ops {
        places: vec![None; f.value_count()],
    };
    let shows_null = null_shows(f);
    for k in 0..f.order.len() {
        let b = f.order[k];
        for n in 0..f[b].instrs.len() {
            let Instr::Op { dest, kind, args } = &f[b].instrs[n] else {
                continue;
            };
            let dest = *dest;
            if let Some(src) = identity(f, *kind, args, !shows_null[dest.index()]) {
                f[b].instrs[n] = Instr::Copy { dest, src };
                changed = true;
                continue;
            }
            let new = ops.reassociated(f, *kind, args);
            if let Some((kind, args)) = new.or_else(|| ops.floor_of_division(f, *kind, args)) {
                f[b].instrs[n] = Instr::Op {
                    dest,
                    kind,
                    args: args.to_vec(),
                };
                changed = true;
            }
            ops.places[dest.index()] = Some((b, n));
        }
    }
    changed |= fuse_branches(f, &ops);
    test_single_bits(f, &mut ops) || changed
}

/// The operation that defines each value, where one does.
struct Ops {
    places: Vec<Option<(BlockId, usize)>>,
}

impl Ops {
    fn get<'a>(&self, f: &'a Function, v: ValueId) -> Option<(OpKind, &'a [Operand])> {
        let (b, n) = (*self.places.get(v.index())?)?;
        match &f[b].instrs[n] {
            Instr::Op { kind, args, .. } => Some((*kind, args)),
            _ => None,
        }
    }
}

/// For each value, whether something could tell `null` from 0 in it: any use but
/// arithmetic, ordered comparisons and what the game reads as a number.
fn null_shows(f: &Function) -> Vec<bool> {
    let mut shows = vec![false; f.value_count()];
    let mut mark = |uses: Vec<Operand>| {
        for v in uses.iter().filter_map(|x| x.value()) {
            shows[v.index()] = true;
        }
    };
    for (_, block) in f.each_block() {
        for i in &block.instrs {
            use OpKind::*;
            match i {
                Instr::Op { kind, .. } if !matches!(kind, Equal | NotEqual | Not | And | Or) => {}
                Instr::Mindustry { name, .. }
                    if operation(name).is_some_and(Operation::reads_numbers) => {}
                _ => mark(i.uses()),
            }
        }
        match &block.terminator {
            Terminator::Branch {
                cmp,
                then,
                otherwise,
                ..
            } if !matches!(cmp, Cmp::Equal | Cmp::NotEqual) => {
                mark(then.args.clone());
                mark(otherwise.args.clone());
            }
            terminator => mark(terminator.uses()),
        }
    }
    shows
}

/// The operand the operation always equals, if an identity applies. With
/// `as_number`, `null` and 0 are the same to every use of the result.
fn identity(f: &Function, kind: OpKind, args: &[Operand], as_number: bool) -> Option<Operand> {
    let [a, b] = *args else {
        return None;
    };
    let (unit, commutes) = match kind {
        OpKind::Add => (0.0, true),
        OpKind::Mul => (1.0, true),
        OpKind::Sub => (0.0, false),
        OpKind::Div => (1.0, false),
        // idiv also floors, so x idiv 1 is x only for integers.
        OpKind::IDiv if is_integer_operand(f, a) => (1.0, false),
        _ => return None,
    };
    let is_unit = |c: Operand| number_of(c) == Some(unit);
    let is_same = |x: Operand| as_number || is_not_null(f, x);
    if is_unit(b) && is_same(a) {
        Some(a)
    } else {
        (commutes && is_unit(a) && is_same(b)).then_some(b)
    }
}

fn is_not_null(f: &Function, x: Operand) -> bool {
    match x {
        Operand::Value(v) => f[v].range.is_some(),
        _ => number_of(x).is_some(),
    }
}

fn is_integer_operand(f: &Function, x: Operand) -> bool {
    match x {
        Operand::Value(v) => f[v].range.is_some_and(|r| r.integer),
        Operand::Const(Const::Number(n)) => n.is_integer(),
        _ => false,
    }
}

/// An operation to put in the place of another.
type NewOp = (OpKind, [Operand; 2]);

/// The operation as `y + c` (a subtraction adds `-c`), `y * c` or the like.
fn step(kind: OpKind, args: &[Operand]) -> Option<(ValueId, f64)> {
    let [a, b] = *args else {
        return None;
    };
    if let (Operand::Value(y), Some(c)) = (a, number_of(b)) {
        return Some((y, if kind == OpKind::Sub { -c } else { c }));
    }
    match (kind, b) {
        (OpKind::Sub, _) => None,
        (_, Operand::Value(y)) => Some((y, number_of(a)?)),
        _ => None,
    }
}

/// Whether `c` is `±2^k` with `k >= 0`: multiplying by it is exact.
fn is_power_of_two(c: f64) -> bool {
    c.abs() >= 1.0 && c.is_finite() && c.to_bits() & ((1 << 52) - 1) == 0
}

/// `x` as an integer in `[-2^53, 2^53)`: there, bitwise operators, which work
/// on longs, give results in the same range, which a double holds exactly.
fn bit_constant(x: f64) -> Option<i64> {
    (is_integer(x) && (-EXACT_INT..EXACT_INT).contains(&x)).then_some(x as i64)
}

/// A bound on quotients and products that stays far from overflow, whatever
/// the rounding: 2^1000.
fn far_from_overflow() -> f64 {
    2.0_f64.powi(1000)
}

impl Ops {
    /// `(y op c1) op c2` as `y op (c1 op c2)`, where that is exact (O14).
    fn reassociated(&self, f: &Function, kind: OpKind, args: &[Operand]) -> Option<NewOp> {
        use OpKind::*;
        let is_additive = |kind| matches!(kind, Add | Sub);
        if !matches!(kind, Add | Sub | Mul | BitOr | BitAnd | BitXor) {
            return None;
        }
        let (x, c2) = step(kind, args)?;
        let (inner, args) = self.get(f, x)?;
        if inner != kind && !(is_additive(inner) && is_additive(kind)) {
            return None;
        }
        let (y, c1) = step(inner, args)?;
        let r = f[y].range?;
        let m = r.lo.abs().max(r.hi.abs());
        let is_whole = r.integer && is_integer(c1) && is_integer(c2);
        match kind {
            Add | Sub => (is_whole && m + c1.abs() + c2.abs() <= EXACT_INT)
                .then(|| (Add, [y.into(), number(c1 + c2).into()])),
            Mul => {
                let c = c1 * c2;
                let is_exact = is_whole && m * c.abs() <= EXACT_INT;
                let scales = is_power_of_two(c1) || (is_power_of_two(c2) && r.integer);
                let is_scaled =
                    scales && m * c1.abs().max(1.0) * c2.abs().max(1.0) <= far_from_overflow();
                (c1 != 0.0 && c2 != 0.0 && (is_exact || is_scaled))
                    .then(|| (Mul, [y.into(), number(c).into()]))
            }
            _ => {
                // Within the range, truncation to a long stays within it too:
                // every step converts back to a double exactly, so one step
                // equals two.
                let (c1, c2) = (bit_constant(c1)?, bit_constant(c2)?);
                let c = match kind {
                    BitOr => c1 | c2,
                    BitAnd => c1 & c2,
                    _ => c1 ^ c2,
                };
                (-EXACT_INT <= r.lo && r.hi < EXACT_INT)
                    .then(|| (kind, [y.into(), Operand::number(c)]))
            }
        }
    }

    /// `floor(x / d)` as `idiv x d`, where both are the same (O16).
    fn floor_of_division(&self, f: &Function, kind: OpKind, args: &[Operand]) -> Option<NewOp> {
        let (OpKind::Floor, [Operand::Value(quotient)]) = (kind, args) else {
            return None;
        };
        let (OpKind::Div, [dividend, divisor]) = self.get(f, *quotient)? else {
            return None;
        };
        is_quotient_finite(f, *dividend, *divisor).then_some((OpKind::IDiv, [*dividend, *divisor]))
    }
}

/// The least and greatest `|x|` can be, if `x` is a number that is never
/// `null`.
fn magnitudes(f: &Function, x: Operand) -> Option<(f64, f64)> {
    let Operand::Value(v) = x else {
        return number_of(x).map(|c| (c.abs(), c.abs()));
    };
    let r = f[v].range?;
    let (a, b) = (r.lo.abs(), r.hi.abs());
    let has_zero = r.lo <= 0.0 && 0.0 <= r.hi;
    Some((if has_zero { 0.0 } else { a.min(b) }, a.max(b)))
}

/// Whether `dividend / divisor` is surely finite: the divisor is never 0 (nor
/// `null`), and dividing can't overflow.
fn is_quotient_finite(f: &Function, dividend: Operand, divisor: Operand) -> bool {
    let Some((least, _)) = magnitudes(f, divisor) else {
        return false;
    };
    // By at least 1, a finite dividend (`null` reads as 0) only shrinks.
    least >= 1.0
        || least > 0.0
            && magnitudes(f, dividend)
                .is_some_and(|(_, greatest)| greatest <= far_from_overflow() * least)
}

/// A branch to `then` if and only if `value` is `truth`.
fn bool_test(
    cmp: Cmp,
    left: Operand,
    right: Operand,
    truth: impl Fn(Operand) -> Option<bool>,
) -> Option<(ValueId, bool)> {
    if !matches!(cmp, Cmp::Equal | Cmp::NotEqual) {
        return None;
    }
    let (value, against) = match (left, right) {
        (Operand::Value(v), c) | (c, Operand::Value(v)) => (v, truth(c)?),
        _ => return None,
    };
    Some((value, (cmp == Cmp::Equal) == against))
}

/// Branches on the comparison (or the negation) that defines the bool a branch
/// tests.
fn fuse_branches(f: &mut Function, ops: &Ops) -> bool {
    let mut changed = false;
    for k in 0..f.order.len() {
        let b = f.order[k];
        let Terminator::Branch {
            cmp, left, right, ..
        } = &f[b].terminator
        else {
            continue;
        };
        let Some((mut value, mut truth)) = bool_test(*cmp, *left, *right, bool_of) else {
            continue;
        };
        let mut defined = ops.get(f, value);
        let mut through_not = false;
        while let Some((OpKind::Not, [Operand::Value(v)])) = defined {
            (value, truth, through_not) = (*v, !truth, true);
            defined = ops.get(f, value);
        }
        let compared = defined.and_then(|(kind, args)| match (kind.cmp(), args) {
            (_, [Operand::Undef(_), _] | [_, Operand::Undef(_)]) => None,
            (Some(cmp), [a, b]) => Some((if truth { cmp } else { cmp.negate() }, *a, *b)),
            _ => None,
        });
        let new = compared.or_else(|| {
            let cmp = if truth { Cmp::Equal } else { Cmp::NotEqual };
            through_not.then_some((cmp, value.into(), Const::Bool(true).into()))
        });
        if let Some(new) = new {
            set_condition(f, b, new);
            changed = true;
        }
    }
    changed
}

fn set_condition(f: &mut Function, b: BlockId, new: (Cmp, Operand, Operand)) {
    if let Terminator::Branch {
        cmp, left, right, ..
    } = &mut f[b].terminator
    {
        (*cmp, *left, *right) = new;
    }
}

/// The highest bit tested with a mask: `2^52` is a literal the game reads back
/// exactly (O4).
const MAX_TESTED_BIT: i128 = 52;

/// How many times each value is used.
fn use_counts(f: &Function) -> Vec<u32> {
    let mut counts = vec![0; f.value_count()];
    let mut count = |x: Operand| {
        if let Operand::Value(v) = x {
            counts[v.index()] += 1;
        }
    };
    for (_, block) in f.each_block() {
        for i in &block.instrs {
            i.for_each_use(&mut count);
        }
        block.terminator.for_each_use(&mut count);
    }
    counts
}

/// Branches on `(w and 2^k) != 0` in place of `((w shr k) and 1) == true`
/// (O9).
fn test_single_bits(f: &mut Function, ops: &mut Ops) -> bool {
    let counts = use_counts(f);
    let mut changed = false;
    for k in 0..f.order.len() {
        let b = f.order[k];
        let Terminator::Branch {
            cmp, left, right, ..
        } = &f[b].terminator
        else {
            continue;
        };
        // `true` may also be spelled 1.
        let truth = |c| {
            let number = number_of(c).filter(|n| [0.0, 1.0].contains(n));
            bool_of(c).or(number.map(|n| n == 1.0))
        };
        let Some((bit, truth)) = bool_test(*cmp, *left, *right, truth) else {
            continue;
        };
        let Some((word, mask)) = single_bit(f, ops, &counts, bit) else {
            continue;
        };
        let masked = f.add_value(Value {
            ty: Scalar::Number,
            hint: f[bit].hint,
            range: None,
        });
        let (home, n) = ops.places[bit.index()].take().expect("the `and`");
        f[home].instrs[n] = Instr::Op {
            dest: masked,
            kind: OpKind::BitAnd,
            args: vec![word, Operand::number(mask)],
        };
        let cmp = if truth { Cmp::NotEqual } else { Cmp::Equal };
        set_condition(f, b, (cmp, masked.into(), Operand::number(0)));
        changed = true;
    }
    changed
}

/// The word and the mask of the one bit that `v` is, if it is a shifted word
/// `and 1` and nothing else uses either step.
fn single_bit(f: &Function, ops: &Ops, counts: &[u32], v: ValueId) -> Option<(Operand, i64)> {
    // A value made here is used once, where it was made for.
    let is_used_once = |v: ValueId| counts.get(v.index()) == Some(&1);
    let (OpKind::BitAnd, args) = ops.get(f, v)? else {
        return None;
    };
    let (shifted, one) = match args {
        [Operand::Value(x), one] | [one, Operand::Value(x)] => (*x, *one),
        _ => return None,
    };
    if number_of(one) != Some(1.0) || !is_used_once(v) || !is_used_once(shifted) {
        return None;
    }
    let (OpKind::Shr, [word, amount]) = ops.get(f, shifted)? else {
        return None;
    };
    match amount {
        Operand::Const(Const::Number(Number::Int(n @ 1..=MAX_TESTED_BIT)))
            if !matches!(word, Operand::Undef(_)) =>
        {
            Some((*word, 1 << n))
        }
        _ => None,
    }
}

/// The id of a sensed team and that of a constant it is compared with.
fn team_ids(ids: &FxHashMap<ValueId, Operand>, x: Operand, y: Operand) -> Option<[Operand; 2]> {
    let of = |x: Operand, y: Operand| {
        let id = ids.get(&x.value()?)?;
        let Operand::Symbol(name, _) = y else {
            return None;
        };
        let team = TEAMS.iter().position(|t| name == *t).filter(|n| *n > 0)?;
        Some([*id, Operand::number(team as i64)])
    };
    of(x, y).or_else(|| of(y, x))
}

/// Compares a sensed team's id, not the team, with a constant's.
fn compare_team_ids(f: &mut Function) -> bool {
    let ids: FxHashMap<ValueId, Operand> = (f.instrs())
        .filter_map(|i| match i {
            Instr::Mindustry {
                dests, name, args, ..
            } if *name == TEAM_OF => Some((dests[0], args[0])),
            _ => None,
        })
        .collect();
    if ids.is_empty() {
        return false;
    }
    let mut changed = false;
    for k in 0..f.order.len() {
        let block = f.order[k];
        let block = &mut f[block];
        for i in &mut block.instrs {
            if let Instr::Op {
                kind: OpKind::Equal | OpKind::NotEqual,
                args,
                ..
            } = i
                && let Some(new) = team_ids(&ids, args[0], args[1])
            {
                *args = new.to_vec();
                changed = true;
            }
        }
        if let Terminator::Branch {
            cmp: Cmp::Equal | Cmp::NotEqual,
            left,
            right,
            ..
        } = &mut block.terminator
            && let Some(new) = team_ids(&ids, *left, *right)
        {
            [*left, *right] = new;
            changed = true;
        }
    }
    changed
}
