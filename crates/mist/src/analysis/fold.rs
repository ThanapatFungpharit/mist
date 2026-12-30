//! Constant folding with MLOG's numeric semantics (OPTIMIZE.md §2, O4).
//!
//! Every rule here was confirmed in game; see the table in OPTIMIZE.md §2. A
//! result is folded only when it is certain to be what MLOG computes:
//!
//! - a result that would be `null` (non-finite) is never folded;
//! - no folded number is larger than 2^53 in magnitude, so its literal reads
//!   back exactly;
//! - `equal`/`notEqual` on numbers fold only outside the tolerance band.

use crate::ir::*;
use crate::mlog::OpKind;
use crate::mlog::value::java_round;
use crate::numbers::{EXACT_INT, Number, is_integer, representable};

/// Numbers closer than this are certainly `equal` in MLOG.
const EQUAL_BELOW: f64 = 1e-9;
/// Numbers further apart than this are certainly not `equal`.
const UNEQUAL_ABOVE: f64 = 1e-3;

pub fn is_constant(x: Operand) -> bool {
    matches!(x, Operand::Const(_) | Operand::Symbol(..))
}

/// The number a constant is.
pub fn number_of(x: Operand) -> Option<f64> {
    match x {
        Operand::Const(Const::Number(n)) => Some(n.to_f64()),
        _ => None,
    }
}

/// The integer a constant is, up to 2^53 in magnitude.
pub fn integer_of(x: Operand) -> Option<i64> {
    number_of(x)
        .filter(|n| is_integer(*n) && n.abs() <= EXACT_INT)
        .map(|n| n as i64)
}

/// The value of a `bool` constant.
pub fn bool_of(x: Operand) -> Option<bool> {
    match x {
        Operand::Const(Const::Bool(b)) => Some(b),
        _ => None,
    }
}

/// A number constant: an integer where it is one.
pub fn number(x: f64) -> Const {
    Const::Number(if is_integer(x) && x.abs() <= EXACT_INT {
        Number::Int(x as i128)
    } else {
        Number::Float(x)
    })
}

/// A number constant, or `None` if MLOG would hold `null` or the literal might
/// not read back exactly: then it is left to the processor to compute.
fn folded(x: f64) -> Option<Const> {
    let is_exact = x.is_finite() && x.abs() <= EXACT_INT && (is_integer(x) || representable(x));
    is_exact.then(|| number(x))
}

fn folded_long(n: i64) -> Option<Const> {
    (n.unsigned_abs() <= EXACT_INT as u64).then(|| Const::int(n))
}

/// Exact equality of two constants that aren't both numbers, or `None` if
/// unknown.
fn same(a: Operand, b: Operand) -> Option<bool> {
    match (a, b) {
        // Content and team constants are fixed; built-ins such as @unit change
        // at run time.
        (Operand::Symbol(x, s), Operand::Symbol(y, t)) => {
            (s.is_named() && t.is_named()).then_some(x == y)
        }
        (Operand::Const(x), Operand::Const(y)) => Some(x == y),
        _ => None,
    }
}

fn equal(a: Operand, b: Operand) -> Option<bool> {
    let (Some(x), Some(y)) = (number_of(a), number_of(b)) else {
        return same(a, b);
    };
    let apart = (x - y).abs();
    if apart < EQUAL_BELOW {
        Some(true)
    } else if apart > UNEQUAL_ABOVE {
        Some(false)
    } else {
        None
    }
}

/// Folds `kind` applied to constants.
pub fn fold(kind: OpKind, args: &[Operand]) -> Option<Const> {
    use OpKind::*;
    match (kind, args) {
        (Equal, [a, b]) => return equal(*a, *b).map(Const::Bool),
        (NotEqual, [a, b]) => return equal(*a, *b).map(|e| Const::Bool(!e)),
        (Not, [a]) => return bool_of(*a).map(|a| Const::Bool(!a)),
        (Number, [a]) => {
            return match *a {
                Operand::Const(Const::Bool(b)) => Some(Const::int(b)),
                Operand::Const(Const::Variant { number, .. }) => Some(Const::int(number)),
                _ => None,
            };
        }
        (And, [a, b]) => return Some(Const::Bool(bool_of(*a)? && bool_of(*b)?)),
        (Or, [a, b]) => return Some(Const::Bool(bool_of(*a)? || bool_of(*b)?)),
        _ => {}
    }
    let x = number_of(args[0])?;
    let y = match args.get(1) {
        Some(b) => number_of(*b)?,
        None => 0.0,
    };
    // Bitwise operators truncate toward zero, and clamp to 64 bits (confirmed:
    // `shr 1e19 62` is 1).
    let (m, n) = (x as i64, y as i64);
    match kind {
        Add => folded(x + y),
        Sub => folded(x - y),
        Mul => folded(x * y),
        // By 0, the quotient isn't finite: null.
        Div => folded(x / y),
        // Confirmed: the floor of the float quotient.
        IDiv => folded((x / y).floor()),
        // Confirmed: the float remainder with the dividend's sign.
        Mod => folded(x % y),
        EMod => folded((x % y + y) % y),
        Pow => folded(x.powf(y)),
        // Exact, however large: `-number::HUGE` is a literal too.
        Neg => representable(-x).then(|| number(-x)),
        LessThan => Some(Const::Bool(x < y)),
        LessThanEq => Some(Const::Bool(x <= y)),
        GreaterThan => Some(Const::Bool(x > y)),
        GreaterThanEq => Some(Const::Bool(x >= y)),
        BitAnd => folded_long(m & n),
        BitOr => folded_long(m | n),
        BitXor => folded_long(m ^ n),
        BitNot => folded_long(!m),
        // Negative counts are unconfirmed (OPTIMIZE.md §2).
        Shl if (0..64).contains(&n) => folded_long(m << n),
        Shr if (0..64).contains(&n) => folded_long(m >> n),
        Min => folded(if y < x { y } else { x }),
        Max => folded(if y > x { y } else { x }),
        Abs => folded(x.abs()),
        Floor => folded(x.floor()),
        Ceil => folded(x.ceil()),
        Round => folded(java_round(x) as f64),
        Sign => folded(if x == 0.0 { 0.0 } else { x.signum() }),
        Sqrt => folded(x.sqrt()),
        // Trigonometry, `angle`, `len`, `log` and the like are left to run time
        // (SEMANTICS.md S18): Java computes them in its own way.
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::intern::Name;

    /// The folding rules of OPTIMIZE.md §2 (O4). Most rows were confirmed in
    /// game; the caveat there lists the few that are only consistent with it.
    #[test]
    fn numbers_fold_as_mlog_computes_them() {
        use OpKind::*;
        let cases: &[(OpKind, &[f64], Option<f64>)] = &[
            // Non-finite results are null in MLOG: never folded.
            (Div, &[1.0, 0.0], None),
            (Div, &[0.0, 0.0], None),
            (Mul, &[1e308, 10.0], None),
            (Pow, &[0.0, -1.0], None),
            (Pow, &[-8.0, 0.333_333_333_3], None),
            (Pow, &[-8.0, 0.5], None),
            (IDiv, &[1e308, 1e-308], None),
            (IDiv, &[7.0, 0.0], None),
            (Mod, &[7.0, 0.0], None),
            // idiv is the floor; mod keeps the dividend's sign.
            (IDiv, &[-7.0, 2.0], Some(-4.0)),
            (IDiv, &[7.0, -2.0], Some(-4.0)),
            (IDiv, &[7.5, 2.0], Some(3.0)),
            (IDiv, &[-7.5, 2.0], Some(-4.0)),
            (Mod, &[-7.0, 3.0], Some(-1.0)),
            (EMod, &[-7.0, 3.0], Some(2.0)),
            (EMod, &[7.0, -3.0], Some(-2.0)),
            (EMod, &[7.0, 0.0], None),
            // Half up, as Java rounds.
            (Round, &[2.5], Some(3.0)),
            (Round, &[-2.5], Some(-2.0)),
            (Round, &[0.499_999_999_999_999_94], Some(0.0)),
            (Sign, &[-0.1], Some(-1.0)),
            (Sign, &[0.0], Some(0.0)),
            (Mod, &[7.0, -3.0], Some(1.0)),
            (Mod, &[7.5, 2.0], Some(1.5)),
            (Mod, &[7.5, -2.0], Some(1.5)),
            (Mod, &[-0.5, 1.0], Some(-0.5)),
            (Pow, &[0.0, 0.0], Some(1.0)),
            (Pow, &[-8.0, 3.0], Some(-512.0)),
            (Pow, &[2.0, 0.5], Some(std::f64::consts::SQRT_2)),
            // Float arithmetic.
            (Add, &[0.1, 0.2], Some(0.300_000_000_000_000_04)),
            (Div, &[1.0, 3.0], Some(0.333_333_333_333_333_3)),
            (Div, &[1.0, 10.0], Some(0.1)),
            (Mul, &[1e-300, 1e-300], Some(0.0)),
            (Mul, &[1e308, 0.0], Some(0.0)),
            // Bitwise: truncate toward zero, 64-bit, clamp, shift count 0..63.
            (Shl, &[1.5, 1.0], Some(2.0)),
            (Shl, &[1.0, 64.0], None), // confirmed 1, but folds only 0..63
            (Shl, &[1.0, -1.0], None), // unconfirmed
            (Shr, &[-5.0, 1.0], Some(-3.0)),
            (BitAnd, &[5.7, 3.0], Some(1.0)),
            (BitAnd, &[-5.7, 3.0], Some(3.0)),
            (BitOr, &[1.9, 2.0], Some(3.0)),
            (BitXor, &[5.0, 3.0], Some(6.0)),
            (BitNot, &[6.0], Some(-7.0)),
            (BitNot, &[3.4], Some(-4.0)),
            (BitNot, &[-4.0], Some(3.0)),
            (Shr, &[1e19, 62.0], Some(1.0)),
            (BitAnd, &[-1e19, 1.0], Some(0.0)),
            // No folded constant above 2^53: its literal might not read back.
            (Add, &[EXACT_INT, 2.0], None),
            (Shl, &[1.0, 62.0], None),
            (Add, &[EXACT_INT - 1.0, 1.0], Some(EXACT_INT)),
        ];
        for (kind, args, expected) in cases {
            let operands: Vec<Operand> = args.iter().map(|x| number(*x).into()).collect();
            let result = fold(*kind, &operands).map(|c| number_of(c.into()).unwrap());
            assert_eq!(result, *expected, "{kind:?} {args:?}");
        }
    }

    #[test]
    fn comparisons_fold_outside_the_tolerance() {
        use OpKind::*;
        let cases = [
            (Equal, 1.0, 1.000_000_001, None),
            (Equal, 1.0, 1.000_000_000_000_1, Some(true)),
            (Equal, 0.1, 0.100_000_1, None),
            (Equal, 1.0, 1.001, None),
            (Equal, 0.1, 0.11, Some(false)),
            (NotEqual, 1.0, 1.01, Some(true)),
            // Ordering is exact.
            (LessThan, 1.0, 1.000_000_1, Some(true)),
            (LessThanEq, 1.000_000_1, 1.0, Some(false)),
            (GreaterThan, 1.000_000_1, 1.0, Some(true)),
            (GreaterThanEq, 1.0, 1.000_000_1, Some(false)),
        ];
        for (kind, x, y, expected) in cases {
            let result = fold(kind, &[number(x).into(), number(y).into()]);
            assert_eq!(result, expected.map(Const::Bool), "{kind:?} {x} {y}");
        }
    }

    #[test]
    fn typed_constants_fold() {
        use OpKind::*;
        let [yes, no] = [true, false].map(|b| Operand::Const(Const::Bool(b)));
        let text = Operand::Const(Const::Str(Name::new("a")));
        let [copper, lead] =
            ["copper", "lead"].map(|x| Operand::Symbol(Name::new(x), Scalar::Item));
        let unit = Operand::Symbol(Name::new("unit"), Scalar::Unit);
        let cases: &[(OpKind, &[Operand], Option<bool>)] = &[
            (Not, &[yes], Some(false)),
            (And, &[yes, no], Some(false)),
            (And, &[yes, yes], Some(true)),
            (Or, &[no, yes], Some(true)),
            (Or, &[no, no], Some(false)),
            (And, &[yes, Operand::number(1)], None),
            (Equal, &[text, text], Some(true)),
            (Equal, &[copper, lead], Some(false)),
            (NotEqual, &[copper, copper], Some(false)),
            // Built-ins such as @unit change at run time.
            (Equal, &[unit, unit], None),
        ];
        for (kind, args, expected) in cases {
            assert_eq!(
                fold(*kind, args),
                expected.map(Const::Bool),
                "{kind:?} {args:?}"
            );
        }
    }
}
