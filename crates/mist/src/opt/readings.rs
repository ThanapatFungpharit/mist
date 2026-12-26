//! Facts of a building, sensed once (OPTIMIZE.md O25).
//!
//! `sensor` reads the world, so a second one is never taken for the first
//! (`gvn`). But where a building is, what it is and how much it can hold stays
//! as it was, unless something carries the building off. That takes a while, or
//! a unit of the program's own. So one reading does for the next on every way
//! that goes through no loop, no call and no operation that waits or moves a
//! load: a program can't tell that from both being read in the same tick.

use rustc_hash::FxHashMap;

use super::Context;
use crate::analysis::dominators::Dominators;
use crate::intern::Name;
use crate::ir::*;
use crate::semantics::catalog::{FIXED, operation};

/// The building and the property, and the value that holds what was sensed.
type Known = FxHashMap<(Operand, Name), ValueId>;

/// The building and the fact that an instruction senses, and its result.
fn reading(i: &Instr) -> Option<((Operand, Name), ValueId)> {
    let Instr::Mindustry {
        dests, name, args, ..
    } = i
    else {
        return None;
    };
    match (&dests[..], &args[..]) {
        ([dest], [building, Operand::Symbol(property, _)])
            if *name == "Building.sensor"
                && FIXED.contains(&property.as_str())
                && !matches!(building, Operand::Undef(_)) =>
        {
            Some(((*building, *property), *dest))
        }
        _ => None,
    }
}

/// Whether a building may be elsewhere once `i` is done.
fn is_later(i: &Instr) -> bool {
    match i {
        Instr::Call { .. } => true,
        // A wait for a helper processor is no operation of the catalog.
        Instr::Mindustry { name, .. } => {
            operation(name).map_or(name.starts_with("remote."), |op| op.moves_buildings())
        }
        _ => false,
    }
}

/// Takes the last reading of a fact in the place of the next, on ways that
/// take no time.
pub fn readings(f: &mut Function, _: &Context) -> bool {
    if f.instrs().filter_map(reading).nth(1).is_none() {
        return false;
    }
    let dom = Dominators::new(f);
    let mut at_end: Vec<Option<Known>> = vec![None; f.block_count()];
    let mut sub = Substitution::default();
    for b in &dom.rpo {
        // What every way into the block knows. In a reverse postorder, only a
        // jump back comes from a block not seen yet: nothing outlives a lap.
        let mut ways = dom.predecessors[b.index()]
            .iter()
            .map(|p| at_end[p.index()].as_ref());
        let first = ways.next().flatten().cloned().unwrap_or_default();
        let mut known = ways.fold(first, |mut known, way| {
            known.retain(|k, v| way.is_some_and(|way| way.get(k) == Some(v)));
            known
        });
        f[*b].instrs.retain(|i| {
            if is_later(i) {
                known.clear();
            }
            let Some((fact, dest)) = reading(i) else {
                return true;
            };
            let first = *known.entry(fact).or_insert(dest);
            if first != dest {
                sub.insert(dest, first.into());
            }
            first == dest
        });
        at_end[b.index()] = Some(known);
    }
    f.substitute(&sub);
    !sub.is_empty()
}
