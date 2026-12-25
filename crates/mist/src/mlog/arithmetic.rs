//! MLOG's arithmetic, as the game computes it (OPTIMIZE.md §2): `null` reads
//! as 0, a result that isn't finite becomes `null`, `equal` has a tolerance,
//! and bitwise operators truncate to 64-bit integers.

use std::f64::consts::PI;

use super::value::Value;
use crate::numbers::EQUAL_TOLERANCE;

macro_rules! keywords {
    ($(#[$doc:meta])* $name:ident {
        $($(#[$variant_doc:meta])* $variant:ident = $text:literal),* $(,)?
    }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum $name { $($(#[$variant_doc])* $variant),* }

        impl $name {
            pub const ALL: &[$name] = &[$($name::$variant),*];

            /// The keyword, as it is written.
            pub fn text(self) -> &'static str {
                match self { $($name::$variant => $text),* }
            }

            pub fn parse(text: &str) -> Option<$name> {
                match text { $($text => Some($name::$variant),)* _ => None }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.text())
            }
        }
    };
}

keywords! {
    /// Pure operations. Names follow MLOG's `op` where it has one.
    OpKind {
        Add = "add",
        Sub = "sub",
        Mul = "mul",
        Div = "div",
        IDiv = "idiv",
        Mod = "mod",
        Pow = "pow",
        Neg = "neg",
        /// The number that stands for a `bool` or an enum variant (SEMANTICS.md
        /// S25), which MLOG holds already: a `set`.
        Number = "number",
        Equal = "equal",
        NotEqual = "notEqual",
        LessThan = "lessThan",
        LessThanEq = "lessThanEq",
        GreaterThan = "greaterThan",
        GreaterThanEq = "greaterThanEq",
        BitAnd = "and",
        BitOr = "or",
        BitXor = "xor",
        Shl = "shl",
        Shr = "shr",
        /// Bitwise complement: MLOG's `op not r a 0`, `~trunc(a)`.
        BitNot = "not",
        /// Logical negation of a `bool`. MLOG has no such `op`; code
        /// generation chooses its encoding (IR.md I2).
        Not = "lnot",
        /// Logical conjunction of two `bool`s: MLOG's `op land` (I2,
        /// OPTIMIZE.md O18).
        And = "land",
        /// Logical disjunction of two `bool`s. MLOG has no such `op`; on the
        /// encoded booleans 1 and 0 it is the bitwise `op or` (I2,
        /// OPTIMIZE.md O18).
        Or = "lor",
        // Math functions (SEMANTICS.md S18): MLOG's `op` of the same name.
        // Angles are in degrees, as in MLOG.
        Min = "min",
        Max = "max",
        Angle = "angle",
        Len = "len",
        Abs = "abs",
        Floor = "floor",
        Ceil = "ceil",
        Sqrt = "sqrt",
        Sin = "sin",
        Cos = "cos",
        Tan = "tan",
        Asin = "asin",
        Acos = "acos",
        Atan = "atan",
        Log = "log",
        Log10 = "log10",
    }
}

keywords! {
    /// A comparison that a `jump` or a `select` makes.
    Cmp {
        Equal = "equal",
        NotEqual = "notEqual",
        LessThan = "lessThan",
        LessThanEq = "lessThanEq",
        GreaterThan = "greaterThan",
        GreaterThanEq = "greaterThanEq",
    }
}

impl Cmp {
    pub fn negate(self) -> Cmp {
        match self {
            Cmp::Equal => Cmp::NotEqual,
            Cmp::NotEqual => Cmp::Equal,
            Cmp::LessThan => Cmp::GreaterThanEq,
            Cmp::LessThanEq => Cmp::GreaterThan,
            Cmp::GreaterThan => Cmp::LessThanEq,
            Cmp::GreaterThanEq => Cmp::LessThan,
        }
    }

    /// The comparison that computes a `bool`.
    pub fn op(self) -> OpKind {
        match self {
            Cmp::Equal => OpKind::Equal,
            Cmp::NotEqual => OpKind::NotEqual,
            Cmp::LessThan => OpKind::LessThan,
            Cmp::LessThanEq => OpKind::LessThanEq,
            Cmp::GreaterThan => OpKind::GreaterThan,
            Cmp::GreaterThanEq => OpKind::GreaterThanEq,
        }
    }

    pub fn holds(self, a: Value, b: Value) -> bool {
        let (x, y) = (a.number(), b.number());
        match self {
            Cmp::Equal => equal(a, b),
            Cmp::NotEqual => !equal(a, b),
            Cmp::LessThan => x < y,
            Cmp::LessThanEq => x <= y,
            Cmp::GreaterThan => x > y,
            Cmp::GreaterThanEq => x >= y,
        }
    }
}

impl OpKind {
    /// The comparison this operation makes, if it is one.
    pub fn cmp(self) -> Option<Cmp> {
        Cmp::ALL.iter().copied().find(|c| c.op() == self)
    }

    /// Whether Java's doubles and Rust's give the same result, so that it can
    /// be computed while compiling (SEMANTICS.md S18).
    pub fn is_exact(self) -> bool {
        use OpKind::*;
        !matches!(
            self,
            Angle | Len | Sin | Cos | Tan | Asin | Acos | Atan | Log | Log10
        )
    }

    /// Whether it reads one operand.
    pub fn is_unary(self) -> bool {
        use OpKind::*;
        matches!(
            self,
            Neg | Number
                | BitNot
                | Not
                | Abs
                | Floor
                | Ceil
                | Sqrt
                | Sin
                | Cos
                | Tan
                | Asin
                | Acos
                | Atan
                | Log
                | Log10
        )
    }
}

/// `LogicOp.equal`: two objects are compared as objects, anything else as
/// numbers.
fn equal(a: Value, b: Value) -> bool {
    if a.is_object() && b.is_object() {
        a == b
    } else {
        (a.number() - b.number()).abs() < EQUAL_TOLERANCE
    }
}

/// `x`, or `null` when it isn't finite.
pub fn finite(x: f64) -> Value {
    if x.is_finite() {
        Value::Number(x)
    } else {
        Value::Null
    }
}

/// One `op`, as MLOG computes it. A unary operation reads the first operand
/// only.
pub fn evaluate(kind: OpKind, args: &[Value]) -> Value {
    use OpKind::*;
    let a = args[0];
    let b = args.get(1).copied().unwrap_or_default();
    let (x, y) = (a.number(), b.number());
    let (m, n) = (a.integer(), b.integer());
    if let Some(cmp) = kind.cmp() {
        return Value::Bool(cmp.holds(a, b));
    }
    match kind {
        Not => Value::Bool(match a {
            Value::Object(name) => name.is_empty(),
            _ => x == 0.0,
        }),
        And => Value::Bool(x != 0.0 && y != 0.0),
        Or => Value::Bool(x != 0.0 || y != 0.0),
        Add => finite(x + y),
        Sub => finite(x - y),
        Mul => finite(x * y),
        Div => finite(x / y),
        // `+ 0.0` makes one zero of the two, as an integer has only one.
        IDiv => finite((x / y).floor() + 0.0),
        Mod => finite(x % y),
        Pow => finite(x.powf(y)),
        Neg => Value::Number(-x),
        Number if a == Value::Null => a,
        Number => Value::Number(x),
        BitAnd => Value::Number((m & n) as f64),
        BitOr => Value::Number((m | n) as f64),
        BitXor => Value::Number((m ^ n) as f64),
        BitNot => Value::Number(!m as f64),
        Shl => Value::Number((m << n.rem_euclid(64)) as f64),
        Shr => Value::Number((m >> n.rem_euclid(64)) as f64),
        Min => Value::Number(if y < x { y } else { x }),
        Max => Value::Number(if y > x { y } else { x }),
        Angle => finite(angle(x as f32, y as f32)),
        Len => {
            let (x, y) = (x as f32, y as f32);
            finite(f64::from((x * x + y * y).sqrt()))
        }
        Abs => Value::Number(x.abs()),
        Floor => finite(x.floor() + 0.0),
        Ceil => finite(x.ceil() + 0.0),
        Sqrt => finite(x.sqrt()),
        Sin => finite(radians(x).sin()),
        Cos => finite(radians(x).cos()),
        Tan => finite(radians(x).tan()),
        Asin => finite(degrees(x.asin())),
        Acos => finite(degrees(x.acos())),
        Atan => finite(degrees(x.atan())),
        Log => finite(x.ln()),
        Log10 => finite(x.log10()),
        Equal | NotEqual | LessThan | LessThanEq | GreaterThan | GreaterThanEq => {
            unreachable!("a comparison")
        }
    }
}

fn radians(degrees: f64) -> f64 {
    degrees * (PI / 180.0)
}

fn degrees(radians: f64) -> f64 {
    radians * (180.0 / PI)
}

/// Arc's `Angles.angle`: a polynomial close to `atan2`, in floats
/// (`Mathf.atan2`).
#[expect(
    clippy::float_cmp,
    reason = "the game compares exactly, after a NaN, where only infinities can be equal"
)]
fn angle(x: f32, y: f32) -> f64 {
    let pi = PI as f32;
    let mut x = x;
    let mut n = y / x;
    if n.is_nan() {
        n = if y == x { 1.0 } else { -1.0 };
    } else if n.is_infinite() {
        x = 0.0;
    }
    let a = if x != 0.0 {
        let n = f64::from(n);
        let m = n.abs();
        let c = (m - 1.0) / (m + 1.0);
        let c2 = c * c;
        let c3 = c * c2;
        let c5 = c3 * c2;
        let c7 = c5 * c2;
        let c9 = c7 * c2;
        let c11 = c9 * c2;
        let sum = 0.999_977_26 * c - 0.332_623_47 * c3 + 0.193_543_46 * c5 - 0.116_432_87 * c7
            + 0.052_653_32 * c9
            - 0.011_721_2 * c11;
        let a = (PI * 0.25 + sum).copysign(n) as f32;
        match (x < 0.0, y >= 0.0) {
            (false, _) => a,
            (true, true) => a + pi,
            (true, false) => a - pi,
        }
    } else if y != 0.0 {
        ((PI / 2.0) as f32).copysign(y)
    } else {
        0.0
    };
    let degrees = a * (180.0 / pi);
    f64::from(if degrees < 0.0 {
        degrees + 360.0
    } else {
        degrees
    })
}
