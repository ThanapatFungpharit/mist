//! The `op`s of MLOG that Mist has no operator or function for (`LogicOp`).

use mist::mlog::Value;
use mist::mlog::arithmetic::finite;
use mist::mlog::value::java_round;

use super::strictly_equal;

#[derive(Clone, Copy, PartialEq)]
pub enum Extra {
    EMod,
    UShr,
    LogN,
    Sign,
    Round,
    AngleDiff,
    Noise,
    StrictEqual,
}

impl Extra {
    /// The operation `name`, given `count` operands.
    pub fn parse(name: &str, count: usize) -> Result<Extra, String> {
        let op = match name {
            "emod" => Extra::EMod,
            "ushr" => Extra::UShr,
            "logn" => Extra::LogN,
            "sign" => Extra::Sign,
            "round" => Extra::Round,
            "angleDiff" => Extra::AngleDiff,
            "noise" => Extra::Noise,
            "strictEqual" => Extra::StrictEqual,
            _ => return Err(format!("no operation '{name}'")),
        };
        let unary = matches!(op, Extra::Sign | Extra::Round);
        if !unary && count < 2 {
            return Err(format!("'op {name}' takes two operands"));
        }
        Ok(op)
    }

    pub fn evaluate(self, a: Value, b: Value) -> Value {
        let (x, y) = (a.number(), b.number());
        match self {
            Extra::EMod => finite((x % y + y) % y),
            Extra::UShr => {
                let shifted = a.integer().cast_unsigned() >> b.integer().rem_euclid(64);
                Value::Number(shifted.cast_signed() as f64)
            }
            Extra::LogN => {
                let base = y.ln();
                if base == 0.0 {
                    Value::Null
                } else {
                    finite(x.ln() / base)
                }
            }
            Extra::Sign => Value::Number(if x == 0.0 { 0.0 } else { x.signum() }),
            Extra::Round => Value::Number(java_round(x) as f64),
            Extra::AngleDiff => finite(angle_diff(x as f32, y as f32)),
            Extra::Noise => finite(noise(x, y)),
            Extra::StrictEqual => Value::Number(f64::from(u8::from(strictly_equal(a, b)))),
        }
    }
}

/// Arc's `Angles.angleDist`.
fn angle_diff(a: f32, b: f32) -> f64 {
    let turn = |x: f32| (x % 360.0 + 360.0) % 360.0;
    let d = turn(a) - turn(b);
    if d.is_nan() {
        return f64::NAN;
    }
    let forward = |e: f32| if e < 0.0 { e + 360.0 } else { e };
    f64::from(forward(d).min(forward(-d)))
}

const GRADIENTS: [(f64, f64); 12] = [
    (1.0, 1.0),
    (-1.0, 1.0),
    (1.0, -1.0),
    (-1.0, -1.0),
    (1.0, 0.0),
    (-1.0, 0.0),
    (1.0, 0.0),
    (-1.0, 0.0),
    (0.0, 1.0),
    (0.0, -1.0),
    (0.0, 1.0),
    (0.0, -1.0),
];

/// `Simplex.perm` with seed 0, in Java ints.
fn permuted(x: i32) -> i32 {
    let mix = |x: u32| ((x >> 16) ^ x).wrapping_mul(0x045D_9F3B);
    let x = mix((x & 255).cast_unsigned().wrapping_mul(0x045D_9F3B));
    (((x >> 16) ^ x) & 0xFF).cast_signed()
}

/// Arc's `Simplex.raw2d` with seed 0.
fn noise(x: f64, y: f64) -> f64 {
    let root = 3.0f64.sqrt();
    let skew = (x + y) * (0.5 * (root - 1.0));
    let g = (3.0 - root) / 6.0;
    let fast_floor = |v: f64| {
        let n = v as i32;
        if v > 0.0 { n } else { n.wrapping_sub(1) }
    };
    let (i, j) = (fast_floor(x + skew), fast_floor(y + skew));
    let t = f64::from(i.wrapping_add(j)) * g;
    let (x0, y0) = (x - (f64::from(i) - t), y - (f64::from(j) - t));
    let (i1, j1) = if x0 > y0 { (1, 0) } else { (0, 1) };
    let (ii, jj) = (i & 255, j & 255);
    let corners = [
        (x0, y0, ii + permuted(jj)),
        (
            x0 - f64::from(i1) + g,
            y0 - f64::from(j1) + g,
            ii + i1 + permuted(jj + j1),
        ),
        (
            x0 - 1.0 + 2.0 * g,
            y0 - 1.0 + 2.0 * g,
            ii + 1 + permuted(jj + 1),
        ),
    ];
    let mut total = 0.0;
    for (cx, cy, hashed) in corners {
        let near = 0.5 - cx * cx - cy * cy;
        if near >= 0.0 {
            let (gx, gy) = GRADIENTS[permuted(hashed) as usize % 12];
            let near = near * near;
            total += near * near * (gx * cx + gy * cy);
        }
    }
    70.0 * total
}
