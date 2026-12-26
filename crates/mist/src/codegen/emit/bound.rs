//! Which variable names the unit that `@unit` holds (MINDUSTRY.md W5): reading
//! `@unit` itself needs no copy of it.

use super::Emitter;
use crate::intern::Name;
use crate::ir::*;

impl Emitter<'_> {
    /// The variable that names the bound unit after `i`, `bound` being the one
    /// before.
    pub fn bound_after(&self, i: &Instr, bound: Option<Name>) -> Option<Name> {
        match i {
            Instr::Mindustry { name, dests, .. } if *name == "ubind" => self.named(dests[0]),
            Instr::Mindustry { name, .. } if *name == "Unit.unbind" => None,
            Instr::Save { .. } | Instr::Restore(_) => None,
            Instr::Call { function, .. } if self.facts.binders.contains(function) => None,
            // Once nothing reads the unit, another value may take its variable.
            _ => bound.filter(|bound| i.defs().all(|d| self.named(d) != Some(*bound))),
        }
    }

    /// The variable that names the bound unit at the start of each block: the
    /// same one on every way into it, around loops too, so the greatest fixed
    /// point.
    pub fn bound_at_starts(&self) -> Vec<Option<Name>> {
        let f = self.function.f;
        let mut starts = vec![None; f.block_count()];
        let is_bind = |i: &Instr| matches!(i, Instr::Mindustry { name, .. } if *name == "ubind");
        if !f.instrs().any(is_bind) {
            return starts;
        }
        // Not known yet: `None`.
        let mut ends: Vec<Option<Option<Name>>> = vec![None; f.block_count()];
        let mut changed = true;
        while changed {
            changed = false;
            for b in self.function.order(false) {
                let ways = self.function.predecessors[b.index()].iter();
                let mut ways =
                    ways.filter_map(|p| Some(ends[p.index()]?.filter(|x| self.passes(*p, *b, *x))));
                let start = if *b == f.entry() {
                    None
                } else {
                    let Some(first) = ways.next() else {
                        continue;
                    };
                    first.filter(|_| ways.all(|way| way == first))
                };
                starts[b.index()] = start;
                let end = f[*b].instrs.iter();
                let end = Some(end.fold(start, |bound, i| self.bound_after(i, bound)));
                changed |= ends[b.index()] != end;
                ends[b.index()] = end;
            }
        }
        starts
    }

    /// Whether `bound` still names the unit in `b`, coming from `p`: no edge
    /// between them copies another value to it.
    fn passes(&self, p: BlockId, b: BlockId, bound: Name) -> bool {
        let edges = self.function.f[p].terminator.edges();
        let mut edges = edges.filter(|e| e.target == b);
        edges.all(|e| {
            let copied = self.function.f[b].params.iter().zip(&e.args);
            let mut written = copied.filter(|(p, _)| self.named(**p) == Some(bound));
            written.all(|(_, a)| a.value().is_some_and(|v| self.named(v) == Some(bound)))
        })
    }
}
