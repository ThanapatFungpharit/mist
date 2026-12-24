//! Mindustry Logic: what its values are, how it computes, and the lines each
//! operation of the game takes.

pub mod arithmetic;
pub mod operations;
pub mod text;
pub mod value;

pub use arithmetic::{Cmp, OpKind, evaluate};
pub use value::Value;
