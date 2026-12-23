//! The intermediate representation (IR.md; DOCS.md §7.2).

mod edit;
pub mod lower;
pub mod nodes;
pub mod printer;
pub mod verify;

pub use edit::Substitution;
pub(crate) use edit::{bind, replaced};
pub use lower::lower;
pub use nodes::*;
pub use verify::verify;
