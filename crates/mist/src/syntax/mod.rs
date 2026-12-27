//! Source text to syntax tree (GRAMMAR.md).

pub mod aliases;
pub mod ast;
pub mod lexer;
pub mod parser;
pub mod printer;
pub mod recovery;
pub mod tokens;
pub mod walk;

pub use lexer::tokenize;
pub use parser::{parse, parse_expr, parse_files, parse_written};

use crate::source::Diagnostic;

/// Every syntax error in `source`, in order (SEMANTICS.md S15).
pub fn syntax_errors(source: &str) -> Vec<Diagnostic> {
    let first = recovery::syntax_error(source);
    first.map_or_else(Vec::new, |e| recovery::syntax_errors(source, e))
}
