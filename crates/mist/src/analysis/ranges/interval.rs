//! Arithmetic on ranges: what holds of a result when it holds of the operands.

use crate::ir::{Const, Operand, Range};
use crate::mlog::value::java_round;
use crate::mlog::{Cmp, OpKind};
use crate::numbers::is_integer;

/// The range of MLOG's 64-bit bitwise results.
const LONG: f64 = 9_223_372_036_854_775_808.0;

const ANY_LONG: Range = Range {
    lo: -LONG,
    hi: LONG,
    integer: true,
};

/// The comparison with its sides swapped.
pub fn mirrored(cmp: Cmp) -> Cmp {
    match cmp {
        Cmp::LessThan => Cmp::GreaterThan,
        Cmp::LessThanEq => Cmp::GreaterThanEq,
        Cmp::GreaterThan => Cmp::LessThan,
        Cmp::GreaterThanEq => Cmp::LessThanEq,
        Cmp::Equal | Cmp::NotEqual => cmp,
    }
}

impl Range {
    /// A range, or `None` if a bound isn't finite.
    pub fn checked(lo: f64, hi: f64, integer: bool) -> Option<Range> {
        // `+ 0.0` makes one zero of the two, as an integer has only one.
        let (lo, hi) = if integer {
            (lo.ceil() + 0.0, hi.floor() + 0.0)
        } else {
            (lo, hi)
        };
        (lo.is_finite() && hi.is_finite() && lo <= hi).then_some(Range { lo, hi, integer })
    }

    pub fn integers(lo: f64, hi: f64) -> Range {
        Range {
            lo,
            hi,
            integer: true,
        }
    }

    fn exactly(x: f64) -> Range {
        Range {
            lo: x,
            hi: x,
            integer: false,
        }
    }

    pub fn join(self, other: Range) -> Range {
        Range {
            lo: self.lo.min(other.lo),
            hi: self.hi.max(other.hi),
            integer: self.integer && other.integer,
        }
    }

    /// The greatest magnitude in it.
    pub fn magnitude(self) -> f64 {
        self.lo.abs().max(self.hi.abs())
    }

    /// The least magnitude in it.
    pub fn least_magnitude(self) -> f64 {
        if self.contains_zero() {
            0.0
        } else {
            self.lo.abs().min(self.hi.abs())
        }
    }

    fn contains_zero(self) -> bool {
        self.lo <= 0.0 && 0.0 <= self.hi
    }

    /// Narrowed by the fact `value cmp bound`. Ordering comparisons are exact
    /// in MLOG; `equal` has a tolerance and isn't used.
    fn narrowed(self, cmp: Cmp, bound: Range) -> Range {
        let (mut lo, mut hi) = (self.lo, self.hi);
        match cmp {
            Cmp::LessThan if self.integer => hi = hi.min(bound.hi.ceil() - 1.0),
            Cmp::LessThan | Cmp::LessThanEq => hi = hi.min(bound.hi),
            Cmp::GreaterThan if self.integer => lo = lo.max(bound.lo.floor() + 1.0),
            Cmp::GreaterThan | Cmp::GreaterThanEq => lo = lo.max(bound.lo),
            Cmp::Equal | Cmp::NotEqual => return self,
        }
        Range::checked(lo, hi, self.integer).unwrap_or(self)
    }
}

pub fn constant_range(x: Operand) -> Option<Range> {
    match x {
        Operand::Const(Const::Number(n)) if n.to_f64().is_finite() => Some(Range {
            integer: n.is_integer(),
            ..Range::exactly(n.to_f64())
        }),
        _ => None,
    }
}

/// The intersection of two true facts; `None` is no fact.
pub fn meet(a: Option<Range>, b: Option<Range>) -> Option<Range> {
    let (Some(x), Some(y)) = (a, b) else {
        return a.or(b);
    };
    let both = Range::checked(x.lo.max(y.lo), x.hi.min(y.hi), x.integer || y.integer);
    // Disjoint facts only happen in unreachable code: keep either.
    both.or(a)
}

/// The least and the greatest `f` gives at the ends of two ranges.
fn corners(f: impl Fn(f64, f64) -> f64, a: Range, b: Range) -> (f64, f64) {
    let values = [f(a.lo, b.lo), f(a.lo, b.hi), f(a.hi, b.lo), f(a.hi, b.hi)];
    (
        values.into_iter().fold(f64::INFINITY, f64::min),
        values.into_iter().fold(f64::NEG_INFINITY, f64::max),
    )
}

/// The most that a division by `b` can leave, either way of 0: less than `|b|`, which a
/// remainder never reaches, as it is exact.
fn most_left(b: Range, integer: bool) -> f64 {
    if integer {
        b.magnitude() - 1.0
    } else {
        b.magnitude().next_down()
    }
}

/// The range of `kind` applied to operands with `args` ranges.
pub fn apply(kind: OpKind, args: &[Option<Range>]) -> Option<Range> {
    use OpKind::*;
    match kind {
        // Bitwise operators truncate to 64-bit integers, null reading as 0, so
        // their result is always a finite integer.
        BitAnd => {
            let bounded = args.iter().flatten().find(|r| r.lo >= 0.0 && r.hi < LONG);
            return Some(bounded.map_or(ANY_LONG, |r| Range::integers(0.0, r.hi.trunc())));
        }
        BitOr | BitXor | Shl | Shr => return Some(ANY_LONG),
        BitNot => {
            let bounded = args[0].filter(|a| -LONG < a.lo && a.hi < LONG);
            return Some(bounded.map_or(ANY_LONG, |a| {
                Range::integers(-a.hi.trunc() - 1.0, -a.lo.trunc() - 1.0)
            }));
        }
        // Any number has a sine and an arc tangent, and `null` reads as 0. A
        // quarter turn in degrees is rounded.
        Sin | Cos => return Range::checked(-1.0, 1.0, false),
        Atan => return Range::checked(-90.1, 90.1, false),
        _ => {}
    }
    let a = args[0]?;
    let b = match args.get(1) {
        Some(b) => (*b)?,
        None => a,
    };
    let integer = a.integer && b.integer;
    match kind {
        Neg => Range::checked(-a.hi, -a.lo, a.integer),
        Add => Range::checked(a.lo + b.lo, a.hi + b.hi, integer),
        Sub => Range::checked(a.lo - b.hi, a.hi - b.lo, integer),
        Mul => {
            let (lo, hi) = corners(|x, y| x * y, a, b);
            Range::checked(lo, hi, integer)
        }
        Div | IDiv | Mod | EMod if b.contains_zero() => None,
        Div => {
            let (lo, hi) = corners(|x, y| x / y, a, b);
            Range::checked(lo, hi, false)
        }
        IDiv => {
            let (lo, hi) = corners(|x, y| x / y, a, b);
            Range::checked(lo.floor(), hi.floor(), true)
        }
        Mod => {
            let m = most_left(b, integer);
            if a.lo >= 0.0 {
                Range::checked(0.0, a.hi.min(m), integer)
            } else if a.hi <= 0.0 {
                Range::checked(a.lo.max(-m), 0.0, integer)
            } else {
                Range::checked(a.lo.max(-m), a.hi.min(m), integer)
            }
        }
        // From 0 up to the divisor, whose sign it has.
        EMod => {
            let most = most_left(b, integer);
            if b.lo > 0.0 {
                Range::checked(0.0, most, integer)
            } else {
                Range::checked(-most, 0.0, integer)
            }
        }
        // The game computes it in floats, whose sums are rounded.
        AngleDiff => Range::checked(0.0, 180.001, false),
        Round => {
            let round = |x| java_round(x) as f64;
            Range::checked(round(a.lo), round(a.hi), true)
        }
        Sign => {
            let sign = |x: f64| if x == 0.0 { 0.0 } else { x.signum() };
            Range::checked(sign(a.lo), sign(a.hi), true)
        }
        Floor => Range::checked(a.lo.floor(), a.hi.floor(), true),
        Ceil => Range::checked(a.lo.ceil(), a.hi.ceil(), true),
        Abs => Range::checked(a.least_magnitude(), a.magnitude(), a.integer),
        Sqrt if a.lo >= 0.0 => Range::checked(a.lo.sqrt(), a.hi.sqrt(), false),
        // Computed in floats, whose squares are finite well past this bound.
        Len if a.magnitude().max(b.magnitude()) < 1e15 => {
            Range::checked(0.0, a.magnitude().hypot(b.magnitude()) * 1.000_001, false)
        }
        Min => Range::checked(a.lo.min(b.lo), a.hi.min(b.hi), integer),
        Max => Range::checked(a.lo.max(b.lo), a.hi.max(b.hi), integer),
        _ => None,
    }
}

/// `op rand` is `nextDouble() * x` with `nextDouble()` in [0, 1): for a
/// positive `x`, the rounded product is still below `x` (it is at least half
/// an ulp below), so the result is at most the double just below the largest
/// `x`.
pub fn rand_range(x: Option<Range>) -> Option<Range> {
    x.filter(|x| x.lo > 0.0).map(|x| Range {
        lo: 0.0,
        hi: x.hi.next_down(),
        integer: false,
    })
}

/// Bounds of the number `kind` gives, from those of the numbers its operands
/// read as. A result that overflows is `null` and reads as 0, so a side
/// without a bound lets 0 in on the other.
pub fn reads(kind: OpKind, args: &[(f64, f64)]) -> (f64, f64) {
    use OpKind::*;
    let (a, b) = args[0];
    let second = args.get(1).copied();
    let same = second.filter(|(c, d)| c == d && c.is_finite()).map(|s| s.0);
    let (mut lo, mut hi) = match (kind, second) {
        (Add, Some((c, d))) => (a + c, b + d),
        (Sub, Some((c, d))) => (a - d, b - c),
        (Min, Some((c, d))) => return (a.min(c), b.min(d)),
        (Max, Some((c, d))) => return (a.max(c), b.max(d)),
        (Abs, _) => return (0.0, f64::INFINITY),
        (Floor, _) => return (a.floor(), b.floor()),
        (Mod | IDiv, _) => match (kind, same) {
            (Mod, Some(c)) if c != 0.0 => {
                // The result has the dividend's sign, and is nearer 0 than c.
                let m = c.abs().next_down();
                return (
                    if a >= 0.0 { 0.0 } else { -m },
                    if b <= 0.0 { 0.0 } else { m },
                );
            }
            (IDiv, Some(c)) if c >= 1.0 => return ((a / c).floor(), (b / c).floor()),
            _ => return (f64::NEG_INFINITY, f64::INFINITY),
        },
        _ => return (f64::NEG_INFINITY, f64::INFINITY),
    };
    if !hi.is_finite() {
        lo = lo.min(0.0);
    }
    if !lo.is_finite() {
        hi = hi.max(0.0);
    }
    (lo, hi)
}

/// How to round a bound of an operand derived from its result's.
#[derive(Clone, Copy)]
enum Rounding {
    /// Everything involved is an integer that a double holds.
    Exact,
    /// Outward, by more than the rounding of the operation and of the bound's
    /// own arithmetic: a few ulps of the largest magnitude involved (a
    /// difference can cancel), and never 0.
    Outward,
}

impl Rounding {
    fn slack(self, v: f64, inputs: &[f64]) -> f64 {
        match self {
            Rounding::Exact => 0.0,
            Rounding::Outward => {
                let inputs: f64 = inputs.iter().map(|i| i.abs()).sum();
                (v.abs() + inputs) * 2.0_f64.powi(-48) + 2.0_f64.powi(-1000)
            }
        }
    }

    fn up(self, v: f64, inputs: &[f64]) -> f64 {
        v + self.slack(v, inputs)
    }

    fn down(self, v: f64, inputs: &[f64]) -> f64 {
        v - self.slack(v, inputs)
    }
}

/// An operation on a value `x`, for what a bound on it says about `x`.
#[derive(Clone, Copy)]
pub enum Inverse {
    /// `x * x`.
    Square,
    /// `x + k` or `k + x`.
    Plus(Range),
    /// `x - k`.
    Minus(Range),
    /// `k - x`.
    From(Range),
    /// `x * c`.
    Times(Range),
}

/// Narrows the range `r` of `x` with the fact `t cmp bound`, where `t` is an
/// operation on `x`, with range `result`. `t` and `k` have ranges, so neither
/// is `null` and `t` didn't overflow.
pub fn derived(r: Range, inverse: Inverse, result: Range, cmp: Cmp, bound: Range) -> Range {
    // An integer result below 2^53 was computed exactly (its operands are
    // integers too, or it couldn't be): a strict comparison is the non-strict
    // one with the next integer, and no rounding is needed.
    let mut bound = bound;
    let mut rounding = if result.integer && result.magnitude() < crate::numbers::EXACT_INT {
        if cmp == Cmp::LessThan {
            bound = Range::integers(bound.lo, bound.hi.ceil() - 1.0);
        } else if cmp == Cmp::GreaterThan {
            bound = Range::integers(bound.lo.floor() + 1.0, bound.hi);
        }
        Rounding::Exact
    } else {
        Rounding::Outward
    };
    if cmp == Cmp::Equal && !(matches!(rounding, Rounding::Exact) && bound.integer) {
        // MLOG's equal holds for numbers less than 1e-6 apart.
        rounding = Rounding::Outward;
        bound = Range {
            lo: rounding.down(bound.lo - crate::numbers::EQUAL_TOLERANCE, &[]),
            hi: rounding.up(bound.hi + crate::numbers::EQUAL_TOLERANCE, &[]),
            integer: false,
        };
    }
    // t <= upper, and t >= lower.
    let upper = matches!(cmp, Cmp::LessThan | Cmp::LessThanEq | Cmp::Equal).then_some(bound.hi);
    let lower =
        matches!(cmp, Cmp::GreaterThan | Cmp::GreaterThanEq | Cmp::Equal).then_some(bound.lo);
    let up = |v: f64, inputs: &[f64]| Some(rounding.up(v, inputs));
    let down = |v: f64, inputs: &[f64]| Some(rounding.down(v, inputs));
    let (lo, hi) = match inverse {
        Inverse::Square => {
            let root = upper.filter(|u| *u >= 0.0).map(|u| match rounding {
                Rounding::Exact => integer_root(u),
                Rounding::Outward => rounding.up(u.sqrt(), &[]),
            });
            (root.map(|s| -s), root)
        }
        // x = t - k
        Inverse::Plus(k) => (
            lower.and_then(|l| down(l - k.hi, &[l, k.hi])),
            upper.and_then(|u| up(u - k.lo, &[u, k.lo])),
        ),
        // x = t + k
        Inverse::Minus(k) => (
            lower.and_then(|l| down(l + k.lo, &[l, k.lo])),
            upper.and_then(|u| up(u + k.hi, &[u, k.hi])),
        ),
        // x = k - t
        Inverse::From(k) => (
            upper.and_then(|u| down(k.lo - u, &[k.lo, u])),
            lower.and_then(|l| up(k.hi - l, &[k.hi, l])),
        ),
        // x = t / c
        Inverse::Times(c) if c.lo == c.hi && c.lo > 0.0 => (
            lower.and_then(|l| down(l / c.lo, &[l])),
            upper.and_then(|u| up(u / c.lo, &[u])),
        ),
        Inverse::Times(_) => (None, None),
    };
    let mut r = r;
    if let Some(hi) = hi.filter(|h| h.is_finite()) {
        r = r.narrowed(Cmp::LessThanEq, Range::exactly(hi));
    }
    if let Some(lo) = lo.filter(|l| l.is_finite()) {
        r = r.narrowed(Cmp::GreaterThanEq, Range::exactly(lo));
    }
    r
}

/// The greatest integer whose square is at most `x`. Past 2^64 it is only
/// close, and no operand of an exact square is that large.
fn integer_root(x: f64) -> f64 {
    if x < 18_446_744_073_709_551_616.0 {
        (x as u64).isqrt() as f64
    } else {
        x.sqrt().floor()
    }
}

/// `r` narrowed by `value cmp bound`.
pub fn narrow(r: Range, cmp: Cmp, bound: Range) -> Range {
    r.narrowed(cmp, bound)
}

/// Whether an operand is an integer constant of at most 2^31, and which.
pub fn small_integer(x: Operand) -> Option<f64> {
    match x {
        Operand::Const(Const::Number(n)) => {
            Some(n.to_f64()).filter(|c| is_integer(*c) && c.abs() <= 2_147_483_648.0)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mlog::{Value, evaluate};
    use crate::testing::Random;

    fn int(lo: i32, hi: i32) -> Option<Range> {
        Some(Range::integers(lo.into(), hi.into()))
    }

    fn real(lo: f64, hi: f64) -> Option<Range> {
        Range::checked(lo, hi, false)
    }

    #[test]
    fn range_rules() {
        use OpKind::*;
        let huge = real(1.0, 1e200);
        let under = f64::next_down; // a remainder never reaches the divisor
        type Case<'a> = (OpKind, &'a [Option<Range>], Option<Range>);
        let cases: &[Case] = &[
            (Add, &[int(0, 3), int(1, 1)], int(1, 4)),
            (Add, &[None, int(0, 0)], None), // may be null
            (Mul, &[int(-2, 3), int(-1, 4)], int(-8, 12)),
            (Mul, &[huge, huge], None),                      // overflow
            (Div, &[real(1.0, 2.0), real(-1.0, 1.0)], None), // may divide by 0
            (Div, &[int(1, 2), int(2, 4)], real(0.25, 1.0)),
            (IDiv, &[int(-7, 7), int(2, 2)], int(-4, 3)),
            (Mod, &[int(-7, 7), int(3, 3)], int(-2, 2)),
            (
                Mod,
                &[real(-7.0, 7.0), int(3, 3)],
                real(-under(3.0), under(3.0)),
            ), // 5.5 % 3 = 2.5
            (Mod, &[int(0, 20), int(4, 4)], int(0, 3)),
            (Mod, &[int(0, 2), int(5, 5)], int(0, 2)),
            (EMod, &[int(-7, 7), int(3, 3)], int(0, 2)),
            (EMod, &[int(-7, 7), int(2, 5)], int(0, 4)),
            (
                EMod,
                &[real(-7.0, 7.0), int(-3, -3)],
                real(-under(3.0), 0.0),
            ),
            (EMod, &[int(0, 7), int(0, 3)], None), // may divide by 0
            (Round, &[real(-1.5, 2.5)], int(-1, 3)),
            (Sign, &[real(0.5, 2.5)], int(1, 1)),
            (Sign, &[int(-3, 0)], int(-1, 0)),
            (Pow, &[real(2.0, 2.0), real(3.0, 3.0)], None),
            (Floor, &[real(-1.5, 2.5)], int(-2, 2)),
            (Floor, &[None], None), // floor(inf) is null
            (Ceil, &[real(-1.5, 2.5)], int(-1, 3)),
            (Abs, &[int(-3, 2)], int(0, 3)),
            (Abs, &[real(-3.0, -1.0)], real(1.0, 3.0)),
            (Min, &[int(0, 5), int(2, 3)], int(0, 3)),
            (Max, &[int(0, 5), real(2.0, 3.0)], real(2.0, 5.0)),
            // Always finite integers, null reading as 0.
            (BitAnd, &[None, int(0, 7)], int(0, 7)),
            (BitNot, &[int(0, 3)], int(-4, -1)),
            (Sin, &[None], real(-1.0, 1.0)),
            (Cos, &[None], real(-1.0, 1.0)),
            (Sqrt, &[real(4.0, 9.0)], real(2.0, 3.0)),
            (Sqrt, &[real(-1.0, 9.0)], None), // null below 0
            (Len, &[real(-3.0, 1.0), None], None),
            (Len, &[real(0.0, 1e30), real(0.0, 1.0)], None), // floats overflow
        ];
        for (kind, args, expected) in cases {
            assert_eq!(apply(*kind, args), *expected, "{kind:?} {args:?}");
        }
    }

    /// What the game computes for angles and lengths stays in their ranges.
    #[test]
    fn angles_and_lengths_stay_in_their_ranges() {
        let mut random = Random::new(7);
        for _ in 0..5_000 {
            let scale = 10_f64.powi(random.below(20) as i32 - 6);
            let mut any = || (random.share() * 2.0 - 1.0) * scale;
            let (x, y) = (any(), any());
            for kind in [
                OpKind::Sin,
                OpKind::Cos,
                OpKind::Atan,
                OpKind::Len,
                OpKind::Sqrt,
                OpKind::AngleDiff,
                OpKind::Mod,
                OpKind::EMod,
                OpKind::Round,
                OpKind::Sign,
            ] {
                let given = [x, y].map(|x| Range::checked(x, x, false));
                let args = if kind.is_unary() { &given[..1] } else { &given };
                let Some(range) = apply(kind, args) else {
                    continue;
                };
                let result = evaluate(kind, &[Value::Number(x), Value::Number(y)]);
                assert!(result != Value::Null, "{kind:?} {x} {y}");
                let result = result.number();
                assert!(
                    range.lo <= result && result <= range.hi,
                    "{kind:?} {x} {y}: {result}"
                );
            }
        }
    }

    #[test]
    fn a_random_number_is_below_its_limit() {
        let below_5 = rand_range(int(5, 5)).unwrap();
        assert!(below_5.lo == 0.0 && below_5.hi < 5.0);
        assert_eq!(apply(OpKind::Floor, &[Some(below_5)]), int(0, 4));
        assert_eq!(rand_range(int(-1, 3)), None); // rand of a negative is negative
        assert_eq!(rand_range(None), None);
    }

    /// A value x that makes `fl(x op k) cmp b` true, computed in doubles as
    /// MLOG does, is always within the bound derived for x.
    #[test]
    fn bounds_derived_from_a_result_hold_for_rounded_arithmetic() {
        use Cmp::*;
        let mut random = Random::new(1);
        for _ in 0..12_000 {
            let scale = 10_f64.powi(random.below(19) as i32 - 3);
            let mut any = || (random.share() * 2.0 - 1.0) * scale;
            let (x, k) = (any(), any());
            let c = k.abs() + 1e-9;
            let exactly = |k: f64| Range::checked(k, k, false).unwrap();
            let (inverse, result) = random.choose(&[
                (Inverse::Square, x * x),
                (Inverse::Plus(exactly(k)), x + k),
                (Inverse::Minus(exactly(k)), x - k),
                (Inverse::From(exactly(k)), k - x),
                (Inverse::Times(exactly(c)), x * c),
            ]);
            // A bound the computed result satisfies, right at it.
            let (cmp, bound) = random.choose(&[
                (LessThan, result.next_up()),
                (LessThanEq, result),
                (GreaterThan, result.next_down()),
                (GreaterThanEq, result),
            ]);
            let any = real(-1e40, 1e40).unwrap();
            let r = derived(
                any,
                inverse,
                real(-1e90, 1e90).unwrap(),
                cmp,
                exactly(bound),
            );
            assert!(r.lo <= x && x <= r.hi, "{x} {k} {cmp:?} {bound} {r}");
        }
    }
}
