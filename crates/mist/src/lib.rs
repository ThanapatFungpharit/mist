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

#[cfg(test)]
mod testing;
