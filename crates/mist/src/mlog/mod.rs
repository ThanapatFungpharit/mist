//! Mindustry Logic: what its values are, how it computes, and its text.

pub mod arithmetic;
pub mod text;
pub mod value;

pub use arithmetic::{Cmp, OpKind, evaluate};
pub use value::Value;
