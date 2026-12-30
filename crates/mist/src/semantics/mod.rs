//! Semantic analysis (DOCS.md §7.1 steps 4-6; rules in SEMANTICS.md).

pub mod analysis;
pub mod catalog;
mod checker;
pub mod constants;
pub mod evaluate;
mod flow;
pub mod layers;
pub mod types;

pub use analysis::{Analysis, Binding, BindingId, BindingKind, Resolved};
pub use checker::check;
pub use constants::Constant;
pub use types::Type;

use crate::source::{Diagnostic, Sources};
use crate::syntax::ast::Program;

/// Parse and check Mist source. Only a syntax error is an `Err`; what the
/// checker finds is in [`Analysis::errors`].
pub fn check_source(source: &str) -> Result<(Program, Analysis), Diagnostic> {
    check_files(&mut Sources::new(source))
}

/// [`check_source`], for a program that may import modules (SEMANTICS.md S30).
pub fn check_files(sources: &mut Sources) -> Result<(Program, Analysis), Diagnostic> {
    let program = crate::syntax::parse_files(sources)?;
    let analysis = check(&program);
    Ok((program, analysis))
}
