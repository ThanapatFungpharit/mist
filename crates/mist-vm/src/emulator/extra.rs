//! The `op`s of MLOG that Mist has no operator or function for (`LogicOp`).

use mist::mlog::Value;

use super::strictly_equal;

#[derive(Clone, Copy, PartialEq)]
pub enum Extra {
    UShr,
    StrictEqual,
}

impl Extra {
    /// The operation `name`, given `count` operands.
    pub fn parse(name: &str, count: usize) -> Result<Extra, String> {
        let op = match name {
            "ushr" => Extra::UShr,
            "strictEqual" => Extra::StrictEqual,
            _ => return Err(format!("no operation '{name}'")),
        };
        if count < 2 {
            return Err(format!("'op {name}' takes two operands"));
        }
        Ok(op)
    }

    pub fn evaluate(self, a: Value, b: Value) -> Value {
        match self {
            Extra::UShr => {
                let shifted = a.integer().cast_unsigned() >> b.integer().rem_euclid(64);
                Value::Number(shifted.cast_signed() as f64)
            }
            Extra::StrictEqual => Value::Number(f64::from(u8::from(strictly_equal(a, b)))),
        }
    }
}
