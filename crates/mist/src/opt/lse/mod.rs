//! Load and store elimination (OPTIMIZE.md §4.1, O5).
//!
//! Element accesses are compared with the aliasing rules of IR.md §4.1: two
//! elements of different arrays never alias; two of one array alias exactly
//! when all their indices are equal after truncation. An element is named by
//! its array and its indices, so two `elem` instructions with the same indices
//! name the same element even when neither dominates the other.
//!
//! - **Store-to-load forwarding and redundant loads** (`forward`).
//! - **Dead stores** (`dead`): stores overwritten before anything could read
//!   them, stores to arrays or elements that nothing reads.
//! - **Overwritten arrays** (`covered`): stores after which a loop writes the
//!   whole array again.
//!
//! A removed `store` leaves its `elem` behind, so a bounds check (IR.md §4.2)
//! still runs; dead-code elimination removes the `elem` only if it is proven in
//! range.

mod covered;
mod dead;
mod elements;
mod forward;

use elements::Elements;

use super::Context;
use crate::ir::Function;

/// Forwards stored and loaded values, and removes dead stores.
pub fn lse(f: &mut Function, context: &Context) -> bool {
    let mut changed = forward::forward(f, context.summaries);
    // The elements are named again: an index may have been a load that is gone.
    let elements = Elements::new(f);
    changed |= dead::overwritten_elements(f, &elements);
    changed |= dead::unread_arrays(f, context.arrays);
    changed |= dead::unread_elements(f, &elements);
    covered::overwritten_arrays(f, context.arrays) || changed
}
