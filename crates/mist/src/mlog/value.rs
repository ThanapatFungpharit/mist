//! The values a processor's variables hold while a program runs.

use crate::intern::Name;
use crate::numbers::{float_text, is_integer};

/// A value. Content is the string `@copper`, and a building or a unit a
/// string in angle brackets: only the stand-in for the game tells them from
/// other text.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Value {
    #[default]
    Null,
    Number(f64),
    /// In MLOG a `bool` is 1 or 0 (IR.md I2). The compiler keeps the two
    /// apart until code generation.
    Bool(bool),
    Object(Name),
}

impl Value {
    /// The value as MLOG computes with it (`LVar.num`): `null` is 0 and any
    /// other object 1.
    pub fn number(self) -> f64 {
        match self {
            Value::Null => 0.0,
            Value::Number(x) => x,
            Value::Bool(b) => f64::from(u8::from(b)),
            Value::Object(_) => 1.0,
        }
    }

    /// The value truncated to a 64-bit integer, as an index or for a bitwise
    /// operator: past either end, that end.
    pub fn integer(self) -> i64 {
        self.number() as i64
    }

    pub fn is_object(self) -> bool {
        matches!(self, Value::Null | Value::Object(_))
    }

    pub fn object(self) -> Option<Name> {
        match self {
            Value::Object(name) => Some(name),
            _ => None,
        }
    }

    /// What a run is compared by: a stable text, whatever the optimizer did.
    pub fn show(self) -> String {
        match self {
            Value::Null => "null".to_owned(),
            Value::Bool(b) => b.to_string(),
            Value::Number(x) => number_text(x),
            Value::Object(name) => name.to_string(),
        }
    }

    /// What MLOG's `print` appends for the value (`LExecutor.PrintI`): a
    /// number within 0.00001 of an integer as that integer, other numbers as
    /// Java prints a `double`.
    pub fn printed(self) -> String {
        match self {
            Value::Number(_) | Value::Bool(_) => {
                let x = self.number();
                let rounded = java_round(x);
                if (x - rounded as f64).abs() < 0.00001 {
                    rounded.to_string()
                } else {
                    java_double(x)
                }
            }
            Value::Null | Value::Object(_) => self.show(),
        }
    }
}

/// A number, an integer below 10^15 without a dot.
pub fn number_text(x: f64) -> String {
    if is_integer(x) && x.abs() < 1e15 {
        format!("{}", x as i64)
    } else {
        float_text(x)
    }
}

/// Java's `Math.round`: half up, clamped to a `long`.
pub fn java_round(x: f64) -> i64 {
    // Not `(x + 0.5).floor()`, whose sum may round up to the next integer.
    let whole = x.floor();
    if x - whole >= 0.5 {
        (whole + 1.0) as i64
    } else {
        whole as i64
    }
}

/// Java's `Double.toString`: plain decimals from 10^-3 to 10^7, and
/// scientific notation (`1.0E-4`) outside.
fn java_double(x: f64) -> String {
    if x.is_nan() {
        return "NaN".to_owned();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity" } else { "-Infinity" }.to_owned();
    }
    let text = float_text(x);
    if x == 0.0 || (1e-3..1e7).contains(&x.abs()) {
        return text;
    }
    let sign = if x < 0.0 { "-" } else { "" };
    let text = text.trim_start_matches('-');
    let (mantissa, exponent) = text.split_once('e').unwrap_or((text, "0"));
    let exponent: i32 = exponent.parse().expect("an exponent");
    let (whole, part) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = format!("{whole}{part}");
    let leading = digits.len() - digits.trim_start_matches('0').len();
    let power = exponent + whole.len() as i32 - 1 - leading as i32;
    let digits = digits[leading..].trim_end_matches('0');
    let rest = if digits.len() > 1 { &digits[1..] } else { "0" };
    format!("{sign}{}.{rest}E{power}", &digits[..1])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn printed(x: f64) -> String {
        Value::Number(x).printed()
    }

    #[test]
    fn numbers_print_as_java_prints_them() {
        for (x, text) in [
            (0.0, "0"),
            (-0.0, "0"),
            (3.0, "3"),
            (2.999_995, "3"),
            (0.5, "0.5"),
            (-2.25, "-2.25"),
            (0.001, "0.001"),
            (0.000_15, "1.5E-4"),
            (0.000_02, "2.0E-5"),
            (12_345_678.5, "1.23456785E7"),
            (-12_345_678.25, "-1.234567825E7"),
            (1e300, "1.0E300"),
        ] {
            assert_eq!(printed(x), text, "{x}");
        }
    }

    #[test]
    fn a_half_rounds_up() {
        assert_eq!(java_round(2.5), 3);
        assert_eq!(java_round(-2.5), -2);
        assert_eq!(java_round(0.499_999_999_999_999_94), 0);
        assert_eq!(java_round(1e300), i64::MAX);
    }
}
