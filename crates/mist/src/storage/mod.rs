//! Storage selection (STORAGE.md §3–§6, M2–M6).
//!
//! [`select_storage`] chooses where every array lives and rewrites the IR so
//! that no `elem` is left:
//!
//! 1. `copy_array`s are removed where arrays can be merged (M1, `moves`).
//! 2. Calls are rewritten so that arrays move only through shared layouts and
//!    `copy_array` (M2, `calls`).
//! 3. Arrays that must share a layout are grouped (`groups`), each group's
//!    strategy is chosen by cost (M6, `choice`, `cost`), and the groups are laid
//!    out: separate variables, memory blocks (M4) or keyed variables (M5)
//!    (`layout`).
//! 4. Each `elem` becomes `check`s and a `slot`, `address` or `key` (M3,
//!    `rewrite`), and the program records what it declares.

mod calls;
mod choice;
mod cost;
mod groups;
mod layout;
mod moves;
mod rewrite;
mod split;
mod strip;

use std::fmt;

use self::choice::Selection;
use self::groups::Groups;
use crate::analysis::weights::block_weights;
use crate::content::{self, DEFAULT_VERSION};
use crate::intern::Name;
use crate::ir::Program;
use crate::opt::{optimize, tabulate};

pub use self::cost::Cost;

/// Bits packed in a number: below 2^53 a double holds every integer, and
/// `shl`, `shr`, `and`, `or` and `not` work on longs (`LogicOp`), so they are
/// exact there.
const PER_WORD: u64 = 53;

/// Where an array can live. In the order that breaks ties: the tables are
/// experimental, so any other strategy is chosen first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Strategy {
    Keyed,
    Memory,
    Scalar,
    Spanned,
    Text,
    Hybrid,
    Table,
}

impl Strategy {
    /// In the order they are explained.
    pub const ALL: [Strategy; 7] = [
        Strategy::Scalar,
        Strategy::Text,
        Strategy::Memory,
        Strategy::Keyed,
        Strategy::Spanned,
        Strategy::Table,
        Strategy::Hybrid,
    ];
}

impl fmt::Display for Strategy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Strategy::Keyed => "keyed",
            Strategy::Memory => "memory",
            Strategy::Scalar => "scalar",
            Strategy::Spanned => "spanned",
            Strategy::Text => "text",
            Strategy::Hybrid => "hybrid",
            Strategy::Table => "table",
        })
    }
}

/// Which `@counter` tables of variable names are ordinary candidates (§5.7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tables {
    Full,
    Hybrid,
    Both,
}

impl Tables {
    fn allows(self, strategy: Strategy) -> bool {
        match strategy {
            Strategy::Table => self != Tables::Hybrid,
            Strategy::Hybrid => self != Tables::Full,
            _ => false,
        }
    }
}

/// No storage fits an array, or a program needs storage not built yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StorageError(pub String);

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for StorageError {}

#[derive(Clone, Debug)]
pub struct Options {
    /// Linked memory blocks the program may use, such as `cell1` (M4).
    pub memory: Vec<Name>,
    /// The game version whose content table keyed arrays use (M5).
    pub version: String,
    /// For tests: use this strategy wherever it is possible.
    pub prefer: Option<Strategy>,
    /// Pack `bool` arrays into bits wherever they can be, not only where the
    /// cost model picks it (research/ARRAY-GAP.md D1).
    pub pack: bool,
    /// Compare candidates by program size first, then by steps (M6).
    pub prefer_size: bool,
    /// `None`: a hybrid table only as a fallback, for an array nothing else
    /// holds (§5.7).
    pub tables: Option<Tables>,
    /// Split counted loops over spanned and packed arrays at their parts'
    /// boundaries (§5.6).
    pub strip_mine: bool,
    /// The most instructions the program may have with jump tables at array
    /// accesses (§5.9), 0 for none. The compiler tries several.
    pub split: usize,
    /// Whether an arm of such a table may end with the block's branch. The
    /// compiler tries both.
    pub branches: bool,
    /// Take memory to keep `null` and every other value: strings, content,
    /// units and buildings (§8.4). Build 160, the target (research/ARRAY-GAP.md
    /// D2), does (`MemoryBlock.read`/`write` keep `objval`); `false` targets a
    /// build whose memory holds numbers only. A program that relies on it starts
    /// with a build guard (CODEGEN.md G9).
    pub memory_keeps_object: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            memory: Vec::new(),
            version: DEFAULT_VERSION.to_owned(),
            prefer: None,
            pack: false,
            prefer_size: false,
            tables: None,
            strip_mine: true,
            split: 0,
            branches: true,
            memory_keeps_object: true,
        }
    }
}

/// How many numbers a memory block holds, by its name.
pub fn block_capacity(name: Name) -> Result<u64, StorageError> {
    for (prefix, capacity) in [("cell", 64), ("bank", 512)] {
        if name.starts_with(prefix) {
            return Ok(capacity);
        }
    }
    Err(StorageError(format!(
        "memory block '{name}': the name must start with 'cell' (64 numbers) or 'bank' \
         (512 numbers)"
    )))
}

/// The program's instructions: about its lines, before tail duplication.
fn instructions(program: &Program) -> usize {
    let blocks = (program.each_function()).flat_map(|f| f.each_block().map(|(_, block)| block));
    blocks.map(|block| block.instrs.len() + 1).sum()
}

/// Chooses storage for every array of `program` and rewrites its element
/// accesses. An error when an array fits no strategy.
pub fn select_storage(program: &mut Program, options: &Options) -> Result<(), StorageError> {
    assert!(program.storage.is_none(), "storage is already selected");
    for m in &options.memory {
        block_capacity(*m)?;
        if program.links.contains(m) {
            return Err(StorageError(format!(
                "'{m}' is linked in the program, so it can't also hold arrays (MINDUSTRY.md W1)"
            )));
        }
    }
    let table = content::load(&options.version).map_err(StorageError)?;
    for f in program.functions.values_mut().chain([&mut program.main]) {
        moves::eliminate_moves(f, &program.arrays);
    }
    if options.split > 0 && options.memory_keeps_object && !options.prefer_size {
        split_accesses(program, options);
    }
    let mut shared = Groups::default();
    calls::rewrite_calls(program, &mut shared)?;
    let selection = Selection::new(program, options, &table, &mut shared);
    program.storage = Some(selection.select(program)?);
    rewrite::rewrite(program);
    if options.strip_mine && !options.prefer_size {
        // A few lines a loop for fewer steps (§5.6): not when lines count
        // first.
        strip::strip_mine(program);
    }
    // The index arithmetic is folded, shared and cleaned up (§1).
    optimize(program);
    if options.memory_keeps_object {
        if rewrite::compare_indices(program) {
            optimize(program);
        }
        let weights: Vec<Vec<f64>> = ([&program.main].into_iter())
            .chain(program.functions.values())
            .map(block_weights)
            .collect();
        if tabulate(program, &weights) {
            optimize(program);
        }
    }
    Ok(())
}

/// Gives accesses a jump table each where that runs fewer steps (§5.9).
fn split_accesses(program: &mut Program, options: &Options) {
    let has_memory = !options.memory.is_empty();
    program.split = split::split_arrays(program, has_memory, options.branches);
    if program.split > 0 {
        optimize(program);
    }
    if has_memory {
        return;
    }
    let room = options.split.saturating_sub(instructions(program));
    let tables = split::split_accesses(program, room, options.branches);
    if tables > 0 {
        program.split += tables;
        optimize(program);
    }
}
