//! Array accesses through a jump table (STORAGE.md §5.9).
//!
//! `a[i] += x` on a keyed array runs five instructions: `lookup`, `sensor`,
//! `read`, `op` and `write`. With `i` proven in range and few elements, the
//! block can instead split at the access into one arm for each element:
//!
//! ```text
//! b:      ... branch equal i, 0 ? arm0 : test1
//! test1:  branch equal i, 1 ? arm1 : ...
//! arm0:   a[0] += x; jump rest
//! arm1:   a[1] += x; jump rest
//! rest:   ...
//! ```
//!
//! The tests become one `read @counter` (CODEGEN.md G4), and every index of the
//! array is now a constant, so its elements are variables of their own (§5.1):
//! `read @counter`, `op`, `jump`.
//!
//! A small array is split only whole (`arrays`): if one access at a run-time
//! index stays, the elements can't be variables. Accesses to larger ones may
//! still get a table each (`tables`). The program grows by every arm: when it
//! then doesn't fit a processor, the compiler tries the same speed level without
//! any split (DECISIONS.md V8).

mod arrays;
mod site;
mod tables;

pub(super) use self::arrays::split_arrays;
pub(super) use self::tables::split_accesses;

/// Steps to reach an arm and to leave it.
const DISPATCH: f64 = 2.0;
/// Steps to find a keyed element at run time: `lookup` and `sensor`.
const INDEX_KEYED: f64 = 2.0;
