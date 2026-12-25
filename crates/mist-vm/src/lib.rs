//! Runs Mist programs without the game, to check the compiler: a reference
//! interpreter for the IR, an emulator for the MLOG it becomes, and a
//! stand-in for the world that both act on.
//!
//! The interpreter runs the compiler's own IR: a value that no correct compiler
//! gives a program is a bug, and it panics rather than report it. The emulator
//! runs text, which may be any: what it can't run is a [`Fault`].

pub mod check;
pub mod emulator;
pub mod interpreter;
pub mod world;

pub use emulator::{Emulator, Fault, emulate};
pub use interpreter::{VariableNames, interpret};
pub use world::World;

use mist::mlog::Value;

/// How a run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    /// It reached the end of the program, where MLOG starts over.
    End,
    /// It stopped for good, such as at a failing bounds check.
    Stop,
    /// It ran longer than the steps it was given.
    Timeout,
}

/// What a run did.
#[derive(Clone, Debug)]
pub struct Outcome {
    pub printed: Vec<String>,
    pub ending: Ending,
    /// World changes, as MLOG instruction text with values (MINDUSTRY.md
    /// §5.1).
    pub log: Vec<String>,
    /// Whether the stop was a full stack's (CALLS.md C6).
    pub overflow: bool,
}

/// An overflow isn't part of the behavior compared: in MLOG it is a `stop`
/// like any other.
impl PartialEq for Outcome {
    fn eq(&self, other: &Outcome) -> bool {
        self.printed == other.printed && self.ending == other.ending && self.log == other.log
    }
}

/// What `rand(bound)` gives: half the bound, a fixed stand-in in its range,
/// as the world isn't simulated.
fn rand_stand_in(bound: Value) -> Value {
    Value::Number(bound.number() * 0.5)
}
