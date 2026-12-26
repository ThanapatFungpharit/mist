//! Source text to syntax tree (GRAMMAR.md).

pub mod aliases;
pub mod ast;
pub mod lexer;
pub mod parser;
pub mod printer;
pub mod tokens;
pub mod walk;

pub use lexer::tokenize;
pub use parser::{parse, parse_expr, parse_files, parse_written};
