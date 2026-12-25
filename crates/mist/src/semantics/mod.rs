//! Semantic analysis (DOCS.md §7.1 steps 4-6; rules in SEMANTICS.md).

pub mod analysis;
pub mod catalog;
mod checker;
pub mod constants;
mod flow;
pub mod types;

pub use analysis::{Analysis, Binding, BindingId, BindingKind, Resolved};
pub use checker::check;
pub use constants::Constant;
pub use types::Type;

use crate::source::Diagnostic;
use crate::syntax::ast::Program;

/// Parse and check Mist source. Only a syntax error is an `Err`; what the
/// checker finds is in [`Analysis::errors`].
pub fn check_source(source: &str) -> Result<(Program, Analysis), Diagnostic> {
    let program = crate::syntax::parse(source)?;
    let analysis = check(&program);
    Ok((program, analysis))
}
