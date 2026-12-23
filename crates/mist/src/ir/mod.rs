//! The intermediate representation (IR.md; DOCS.md §7.2).

pub mod lower;
pub mod nodes;
pub mod printer;
pub mod verify;

pub use lower::lower;
pub use nodes::*;
pub use verify::verify;
