//! Blocks, edges and terminators (CODEGEN.md G4).

use indexmap::IndexMap;

use super::{Emitter, Flow, Redirect, Rotated, integer};
use crate::analysis::conditions::Test;
use crate::analysis::dispatch::Arm;
use crate::analysis::ranges::constant_range;
use crate::codegen::line::{Label, Line};
use crate::intern::Name;
use crate::ir::*;
use crate::mlog::Cmp;

/// The most header instructions copied to put a loop's test at the bottom. A
/// size-for-speed trade (DOCS §8.1): a program it pushes past the limit is
/// generated again without it.
const ROTATE_MAX: usize = 16;

/// Whether `a cmp b` always or never holds, from the operands' proven ranges (a
/// value with a range is never `null`); `None` when unknown. Equality is left
/// alone: MLOG's `equal` is approximate.
fn decided(cmp: Cmp, a: Range, b: Range) -> Option<bool> {
    let (holds, fails) = match cmp {
        Cmp::LessThan => (a.hi < b.lo, a.lo >= b.hi),
        Cmp::LessThanEq => (a.hi <= b.lo, a.lo > b.hi),
        Cmp::GreaterThan => (a.lo > b.hi, a.hi <= b.lo),
        Cmp::GreaterThanEq => (a.lo >= b.hi, a.hi < b.lo),
        Cmp::Equal | Cmp::NotEqual => (false, false),
    };
    (holds || fails).then_some(holds)
}

/// Whether a header instruction may be copied to the bottom of its loop:
/// running a copy instead of the header changes nothing, except for calls
/// (return labels, saves) and unit binding (MINDUSTRY.md W5), which the emitter
/// tracks along the code.
fn is_rotatable(i: &Instr) -> bool {
    match i {
        Instr::Call { .. } | Instr::Save { .. } | Instr::Restore(_) => false,
        Instr::Mindustry { name, .. } => *name != "ubind" && *name != "unbind",
        _ => true,
    }
}

impl<'a> Emitter<'a> {
    fn edge(&self, e: Arm) -> &'a Edge {
        self.function.f.edge(e)
    }

    /// The copies an edge makes, to the parameters of the block it enters.
    fn edge_copies(&mut self, e: Arm) -> Vec<(Name, Name)> {
        let edge = self.edge(e);
        let mut pairs = Vec::new();
        for (p, a) in self.function.f[edge.target].params.iter().zip(&edge.args) {
            if let Some(p) = self.named(*p)
                && !matches!(a, Operand::Undef(_))
            {
                let from = self.operand(*a);
                if from != p {
                    pairs.push((p, from));
                }
            }
        }
        pairs
    }

    /// The unit still bound on entry to `b` (MINDUSTRY.md W5): its only
    /// predecessor's, unless the edge's copies write that variable.
    fn inherited_bound(&mut self, b: BlockId) -> Option<Name> {
        let predecessors = &self.function.predecessors[b.index()];
        let p = *predecessors.first()?;
        if predecessors.iter().any(|other| *other != p) {
            return None;
        }
        let bound = self.bound_at_end[p.index()]?;
        for n in 0..self.function.f[p].terminator.edges().count() {
            if self.edge((p, n)).target == b
                && self.edge_copies((p, n)).iter().any(|(d, _)| *d == bound)
            {
                return None;
            }
        }
        Some(bound)
    }

    pub fn block_code(&mut self, b: BlockId) {
        self.bound = self.inherited_bound(b);
        let instrs = &self.function.f[b].instrs;
        let is_first = self.name.is_empty() && b == self.function.f.entry();
        let mut n = 0;
        while n < instrs.len() {
            let (at, i) = (n, &instrs[n]);
            n += 1;
            self.temporaries = 0;
            if is_first && self.once.contains(&at) {
                continue;
            }
            if self.layout.loop_fills
                && matches!(i, Instr::Store { .. })
                && let Some(end) = self.fill(instrs, at)
            {
                n = end;
                continue;
            }
            if self.check_read(b, at) {
                continue;
            }
            if self.instr(b, at) {
                return; // a tail call: the rest is never reached
            }
            let is_lost = match i {
                Instr::Save { .. } | Instr::Restore(_) => true,
                Instr::Call { function, .. } if self.facts.binders.contains(function) => true,
                Instr::Mindustry { .. } => false,
                _ => self.bound.is_some() && i.defs().any(|d| self.named(d) == self.bound),
            };
            if is_lost {
                self.bound = None;
            }
        }
        self.bound_at_end[b.index()] = self.bound;
        self.temporaries = 0;
        self.terminator(b);
    }

    fn go_to(&mut self, target: BlockId) {
        if self.next != Some(target) {
            self.emit(Line::jump(self.block_labels[target.index()], None));
        }
    }

    /// Emits, in place of `jump <header>` on a loop's back edge, a copy of the
    /// header's test that jumps back into the loop. Each pass then runs one jump
    /// instead of two. The header stays where it is, so the first test, and a
    /// loop that runs zero times, are unchanged; the copy runs the same
    /// instructions the header would, once, after the same edge copies, so
    /// `break`, `continue` and nested loops see what they would have. A header of
    /// at most `ROTATE_MAX` instructions is copied, unless it calls or binds a
    /// unit; its other effects run as often as before, since the copy runs in
    /// place of the header. Returns whether it was emitted.
    fn test_at_bottom(&mut self, header: BlockId) -> bool {
        let function = self.function;
        let block = &function.f[header];
        let Terminator::Branch {
            cmp, left, right, ..
        } = &block.terminator
        else {
            return false;
        };
        let Some(l) = function.loops.get(&header) else {
            return false;
        };
        if self.is_rotating
            || !self.layout.rotate
            || !l.contains(self.current)
            || function.dispatches.contains_key(&header)
            || block.instrs.len() > ROTATE_MAX
            || !block.instrs.iter().all(is_rotatable)
        {
            return false;
        }
        let stays = [0, 1].map(|n| l.contains(self.edge((header, n)).target));
        let (stay, leave, cmp) = match stays {
            [true, false] => ((header, 0), (header, 1), *cmp),
            [false, true] => ((header, 1), (header, 0), cmp.negate()),
            _ => return false,
        };
        if !self.edge_copies(stay).is_empty() {
            return false;
        }
        let saved = (self.current, self.bound);
        self.is_rotating = true;
        self.current = header;
        // The copy is emitted as the header is: with no unit known bound.
        self.bound = None;
        for n in 0..block.instrs.len() {
            self.temporaries = 0;
            if !self.check_read(header, n) {
                self.instr(header, n);
            }
        }
        self.temporaries = 0;
        self.bound = saved.1;
        let (x, y) = (self.operand(*left), self.operand(*right));
        let back = self.block_labels[self.edge(stay).target.index()];
        self.jump_if(back, cmp, x, y);
        // The copy runs as often as the back edge is taken, in place of the
        // header; the way out of it, as often as that leaves (G11).
        let copy = function.chances.len() + self.copies.len();
        let (latch, chance) = self.flow;
        self.copies.push(Rotated {
            header,
            latch,
            chance,
        });
        let leaves = self.chance(header, self.edge(leave).target).unwrap_or(0.0);
        self.weigh((copy, leaves), None);
        self.take(leave);
        self.current = saved.0;
        self.is_rotating = false;
        true
    }

    fn chance(&self, from: BlockId, to: BlockId) -> Option<f64> {
        let mut chances = self.function.chances[from.index()].iter();
        chances.find(|(s, _)| *s == to).map(|(_, p)| *p)
    }

    /// Where a jump along `e` goes once its copies are made: past a block that
    /// only branches, when the branch's condition is settled where `e` leaves and
    /// the side it takes needs no copies. The IR can't skip such a block when its
    /// parameters are used further on; in MLOG they are only the copies on `e`.
    fn destination(&mut self, e: Arm) -> BlockId {
        let function = self.function;
        let edge = self.edge(e);
        let target = edge.target;
        let block = &function.f[target];
        let test = Test::of(&block.terminator).filter(|_| block.instrs.is_empty());
        let Some(test) = test else {
            return target;
        };
        let passed = |x: Operand| {
            let at = block.params.iter().position(|p| x == Operand::Value(*p));
            at.map(|n| edge.args[n])
        };
        let (left, right) = (passed(test.left), passed(test.right));
        let holds = if left.is_some() || right.is_some() {
            // A test of the block's parameters: settled when the ranges of what
            // `e` passes decide it (O10).
            let range = |x: Operand| match x {
                Operand::Value(v) => function.f[v].range,
                _ => constant_range(x),
            };
            let left = range(left.unwrap_or(test.left));
            let right = range(right.unwrap_or(test.right));
            left.zip(right).and_then(|(a, b)| decided(test.cmp, a, b))
        } else {
            let (source, n) = e;
            let own = Test::of(&function.f[source].terminator).and_then(|t| t.implies(test));
            own.map(|holds| holds == (n == 0)).or_else(|| {
                function
                    .conditions
                    .holds(source, test, &function.predecessors)
            })
        };
        let Some(holds) = holds else {
            return target;
        };
        let side = (target, usize::from(!holds));
        let past = self.edge(side).target;
        if past == target || function.absorbed[past.index()] || !self.edge_copies(side).is_empty() {
            return target;
        }
        past
    }

    /// How often the edge `e` is taken, for each run of the lines of the block it
    /// leaves (G11).
    fn edge_weight(&self, e: Arm) -> Flow {
        let target = self.edge(e).target;
        let chance = self.chance(e.0, target).unwrap_or(1.0);
        let edges = self.function.f[e.0].terminator.edges();
        // Both sides into one block: each its half.
        let count = edges.filter(|other| other.target == target).count();
        (e.0.index(), chance / count as f64)
    }

    /// Starts lines that run `weight` times: the lines of one edge of a branch
    /// run only as often as it is taken (G11).
    fn weigh(&mut self, weight: Flow, label: Option<Label>) {
        let label = label.unwrap_or_else(|| {
            let label = self.weights.label();
            self.place_label(label);
            label
        });
        self.pending.push((label, weight));
        self.flow = weight;
    }

    /// Where a jump along `e` goes (`destination`); a branch it jumps past runs
    /// that much less often (G11).
    fn go_past(&mut self, e: Arm, weight: Flow) -> BlockId {
        let target = self.destination(e);
        self.redirect(e, target, weight);
        target
    }

    /// The flow `weight` along `e` goes to `target` instead (G11).
    fn redirect(&mut self, e: Arm, target: BlockId, (source, chance): Flow) {
        let old = self.edge(e).target;
        if old != target {
            self.redirects.push(Redirect {
                source,
                old,
                new: target,
                chance,
            });
        }
    }

    /// Makes the copies of an edge and goes along it.
    fn take(&mut self, e: Arm) {
        let copies = self.edge_copies(e);
        self.parallel_copy(copies);
        let target = self.edge(e).target;
        // Falling through into a branch costs no more than jumping past it, and
        // jumping would add a line.
        if self.next != Some(target) && !self.test_at_bottom(target) {
            let target = self.go_past(e, self.flow);
            self.go_to(target);
        }
    }

    /// Emits the tests of one value starting at `b` as one `read @counter`, on
    /// build 160. The arm for values past the string comes right after it; then
    /// each arm whose edge has copies gets lines of its own. Returns whether it
    /// was emitted.
    fn dispatch(&mut self, b: BlockId) -> bool {
        let Some(found) = self.function.dispatches.get(&b) else {
            return false;
        };
        let value = self.operand(found.value.into());
        let mut index = value;
        if found.content {
            index = self.temporary();
            self.sensor(index, value, "@id".into());
        } else if found.offset != 0 {
            index = self.temporary();
            self.op("sub", index, value, integer(found.offset));
        }
        // Each arm's label, and the arms with lines of their own.
        let mut labels: IndexMap<Arm, Label> = IndexMap::new();
        let mut own: IndexMap<Arm, Label> = IndexMap::new();
        let mut label_for = |this: &mut Self, arm: Arm| {
            *labels.entry(arm).or_insert_with(|| {
                if this.edge_copies(arm).is_empty() {
                    let target = this.go_past(arm, this.edge_weight(arm));
                    this.block_labels[target.index()]
                } else {
                    let label = this.weights.label();
                    own.insert(arm, label);
                    label
                }
            })
        };
        let mut table: Vec<Label> = Vec::with_capacity(found.table.len());
        for arm in &found.table {
            table.push(label_for(self, *arm));
        }
        let absent = found.absent.map(|absent| {
            // `null` and content without an index read as index 0 too: that arm
            // tests for the content itself.
            table[0] = self.weights.label();
            (label_for(self, absent.arm), absent.first)
        });
        let first = table[0];
        // No arm falls through: others may follow it.
        let next = self.next.take();
        self.emit(Line::table_read(index, table, found.outside.is_some()));
        if let Some(arm) = found.outside {
            let label = own.shift_remove(&arm);
            self.weigh(self.edge_weight(arm), label);
            if let Some(label) = label {
                self.place_label(label);
            }
            self.take(arm);
        }
        if let Some((absent, name)) = absent {
            let arm = found.table[0];
            self.place_label(first);
            self.weigh(self.edge_weight(arm), Some(first));
            let value = self.operand(found.value.into());
            self.jump_if(absent, Cmp::NotEqual, value, Name::new(format!("@{name}")));
            if let Some(label) = own.shift_remove(&arm) {
                self.place_label(label);
            }
            self.take(arm);
        }
        for (arm, label) in own {
            self.place_label(label);
            self.weigh(self.edge_weight(arm), Some(label));
            self.take(arm);
        }
        self.next = next;
        true
    }

    fn terminator(&mut self, b: BlockId) {
        match &self.function.f[b].terminator {
            Terminator::Jump(_) => self.take((b, 0)),
            Terminator::Branch {
                cmp, left, right, ..
            } => {
                if !self.dispatch(b) {
                    self.branch(b, *cmp, *left, *right);
                }
            }
            Terminator::Return(values) => {
                let scalars = values.iter().filter_map(|v| match v {
                    Arg::Scalar(x) => Some(*x),
                    Arg::Array(_) => None,
                });
                for (k, x) in scalars.enumerate() {
                    let value = self.operand(x);
                    self.set(Name::new(format!("_r{k}")), value);
                }
                self.return_to_caller();
            }
            Terminator::End => self.line(["end".into()]),
            Terminator::Unreachable => {}
        }
    }

    fn branch(&mut self, b: BlockId, cmp: Cmp, left: Operand, right: Operand) {
        let (then, other) = ((b, 0), (b, 1));
        let (x, y) = (self.operand(left), self.operand(right));
        let has_then_copies = !self.edge_copies(then).is_empty();
        let has_other_copies = !self.edge_copies(other).is_empty();
        let falls_through = self.next == Some(self.edge(then).target);
        // A fall-through stays one; a jump that is emitted anyway goes past a
        // branch it would only repeat.
        let mut to_then = self.edge(then).target;
        if !falls_through {
            to_then = self.destination(then);
        }
        if !has_then_copies && !has_other_copies && self.next == Some(to_then) {
            let to_other = self.go_past(other, self.edge_weight(other));
            self.redirect(then, to_then, self.edge_weight(then));
            self.jump_if(self.block_labels[to_other.index()], cmp.negate(), x, y);
        } else if !has_then_copies {
            self.redirect(then, to_then, self.edge_weight(then));
            self.jump_if(self.block_labels[to_then.index()], cmp, x, y);
            self.weigh(self.edge_weight(other), None);
            self.take(other);
        } else if !has_other_copies {
            let to_other = self.go_past(other, self.edge_weight(other));
            self.jump_if(self.block_labels[to_other.index()], cmp.negate(), x, y);
            self.weigh(self.edge_weight(then), None);
            self.take(then);
        } else {
            let side = self.weights.label();
            self.jump_if(side, cmp, x, y);
            self.weigh(self.edge_weight(other), None);
            let copies = self.edge_copies(other);
            self.parallel_copy(copies);
            let target = self.edge(other).target;
            self.emit(Line::jump(self.block_labels[target.index()], None));
            self.place_label(side);
            self.weigh(self.edge_weight(then), Some(side));
            self.take(then);
        }
    }
}
