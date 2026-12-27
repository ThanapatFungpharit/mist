//! Mist: a statically checked language that compiles to Mindustry Logic.
//!
//! Each module uses only the ones above it in this list.

pub mod bits;
pub mod graph;
pub mod intern;
pub mod numbers;
pub mod source;

pub mod docs;

pub mod content;
pub mod processors;
pub mod syntax;

pub mod mlog;

pub mod semantics;

pub mod ir;

pub mod analysis;

pub mod opt;

pub mod storage;

pub mod calls;

pub mod codegen;

pub mod driver;

pub use driver::{CompileError, Compiled, Options, compile, compile_files, compile_program};

/// The stack that a thread needs to compile any program, in bytes. The evaluator of
/// constants recurses for every level of nesting (GRAMMAR.md D16) in every call inside
/// another (SEMANTICS.md S21): 100 calls of 124 levels each took 115 MB, and 623 MB in a
/// debug build. Only what is used takes memory.
pub const STACK_SIZE: usize = if cfg!(debug_assertions) { 1280 } else { 256 } << 20;

#[cfg(test)]
mod testing;
