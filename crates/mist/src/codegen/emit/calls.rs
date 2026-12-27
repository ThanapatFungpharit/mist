//! Calls, returns and the stack (CODEGEN.md §4.1, §5).

use super::elements::Place;
use super::{Emitter, STACK, integer};
use crate::analysis::dominators::Dominators;
use crate::calls::{step_of, stepped};
use crate::codegen::line::Line;
use crate::intern::Name;
use crate::ir::*;
use crate::mlog::{Cmp, OpKind};

/// What a `save` or a `restore` moves.
#[derive(Clone, Copy)]
enum Moved {
    Return,
    Value(ValueId),
    Element(ArrayId, u64),
}

impl Emitter<'_> {
    /// Returns true after a tail call.
    pub fn call(&mut self, dests: &[Dest], callee: Name, args: &[Arg], tail: bool) -> bool {
        let facts = self.facts;
        let number = facts.number(callee);
        let called = &facts.functions[number];
        let mut pairs = Vec::new();
        let mut steps = Vec::new();
        for (p, a) in called.f.params.iter().zip(args) {
            if let (Dest::Value(value), Arg::Scalar(a)) = (p, a)
                && let Some(p) = called.names[value.index()]
                && !matches!(a, Operand::Undef(_))
            {
                // A parameter that this function undoes (CALLS.md C10) steps in place.
                let is_kept = callee == self.name && called.f.kept_params.contains(value);
                match stepped(called.f, *a) {
                    Some((from, by)) if is_kept && from == *value && !tail => {
                        steps.push((*value, p, by));
                    }
                    _ => {
                        self.undo(|v| *a == v.into());
                        pairs.push((p, self.operand(*a)));
                    }
                }
            }
        }
        self.parallel_copy(pairs);
        for (value, p, by) in steps {
            let by = by - self.take_shift(value);
            if by != 0 {
                self.step(p, p, by);
            }
        }
        self.shifted.clear();
        let entry = self.function_labels[number];
        let left = self.left.take();
        let is_mine_stacked = facts.stacked.contains(&self.name);
        let is_theirs_stacked = facts.stacked.contains(&callee);
        self.go_to_slot(self.slot_at_call(self.slot, callee, tail, left));
        if tail {
            match (is_mine_stacked, is_theirs_stacked) {
                (true, true) => {}
                (true, false) => {
                    // Hand the address on top of the stack to the callee.
                    let (target, address) = self.stack_place();
                    self.read(self.return_variable(callee), target, address);
                }
                (false, true) => {
                    self.check_room(self.slot + 1);
                    let (target, address) = self.stack_place();
                    self.write(self.return_variable(self.name), target, address);
                }
                (false, false) => {
                    self.set(
                        self.return_variable(callee),
                        self.return_variable(self.name),
                    );
                }
            }
            self.emit(Line::jump(entry, None));
            return true;
        }
        let back = self.weights.label();
        if is_theirs_stacked {
            if left.is_none() {
                self.check_room(self.slot + 1);
            }
            let (target, address) = self.stack_place();
            self.emit(Line::push_label(back, target, address));
        } else {
            self.emit(Line::set_label(self.return_variable(callee), back));
        }
        self.emit(Line::jump(entry, None));
        self.place_label(back);
        let scalars = dests.iter().filter_map(|d| match d {
            Dest::Value(v) => Some(*v),
            Dest::Array(_) => None,
        });
        for (k, d) in scalars.enumerate() {
            if let Some(d) = self.named(d) {
                self.set(d, Name::new(format!("_r{k}")));
            }
        }
        false
    }

    pub fn return_to_caller(&mut self) {
        self.go_to_slot(0);
        if self.facts.stacked.contains(&self.name) {
            let (target, address) = self.stack_place();
            self.emit(Line::pop_return(target, address));
        } else {
            self.set("@counter".into(), self.return_variable(self.name));
        }
    }

    // The stack.

    fn stack(&self) -> &Stack {
        self.facts.program.stack.as_ref().expect("a stack planned")
    }

    /// Moves the stack pointer to a slot of the function's part (G18).
    pub fn go_to_slot(&mut self, slot: u64) {
        let (kind, by) = if slot > self.slot {
            ("add", slot - self.slot)
        } else {
            ("sub", self.slot - slot)
        };
        if by > 0 {
            self.op(kind, STACK.into(), STACK.into(), integer(by));
        }
        self.slot = slot;
    }

    /// The slot the stack pointer, at `slot` before, is at when `callee` is called: the
    /// callee's slot 0, after the `left` ones that the call's `save` counted. A call
    /// without a `save` leaves nothing but this function's own return address, if that is
    /// on the stack.
    fn slot_at_call(&self, slot: u64, callee: Name, tail: bool, left: Option<u64>) -> u64 {
        match left {
            Some(left) => left,
            None if tail => 0,
            None if self.facts.stack_users.contains(&callee) => {
                u64::from(self.facts.stacked.contains(&self.name))
            }
            None => slot,
        }
    }

    /// Whether `_sp` stays where it is at the end of `b`: every block after it has only
    /// this one before it, and has lines of its own, so no jump goes past it (G4).
    pub fn keeps_slot(&self, b: BlockId) -> bool {
        let function = self.function;
        let is_own = |s: BlockId| {
            let block = &function.f[s];
            let has_lines =
                !block.instrs.is_empty() || matches!(block.terminator, Terminator::Return(_));
            function.predecessors[s.index()] == [b]
                && has_lines
                && !function.absorbed[s.index()]
                && !function.dispatches.contains_key(&s)
        };
        let mut after = function.f[b].successors().peekable();
        match function.f[b].terminator {
            // The return moves it.
            Terminator::Return(_) | Terminator::Unreachable => true,
            _ => {
                !function.dispatches.contains_key(&b) && after.peek().is_some() && after.all(is_own)
            }
        }
    }

    /// The slot that `_sp` is at when each block starts.
    pub fn slots_at_starts(&self) -> Vec<u64> {
        let f = self.function.f;
        let mut at_start = vec![0; f.block_count()];
        // A block with one before it comes after that in reverse postorder.
        for b in &Dominators::new(f).rpo {
            let mut slot = at_start[b.index()];
            let mut left = None;
            for i in &f[*b].instrs {
                match i {
                    Instr::Save { saved, .. } => {
                        left = Some(saved.slots(&self.facts.program.arrays));
                    }
                    Instr::Call { function, tail, .. } => {
                        slot = self.slot_at_call(slot, *function, *tail, left.take());
                    }
                    Instr::Restore(saved) => {
                        slot = (self.slots_moved(saved).first()).map_or(slot, |(k, _)| *k);
                    }
                    _ => {}
                }
            }
            if self.keeps_slot(*b) {
                for s in f[*b].successors() {
                    at_start[s.index()] = slot;
                }
            }
        }
        at_start
    }

    /// Stops unless the stack has room for `slots` from the start of the function's part.
    fn check_room(&mut self, slots: u64) {
        let room = i128::from(self.stack().capacity) - i128::from(slots) + i128::from(self.slot);
        self.stop_if(Cmp::GreaterThan, STACK.into(), integer(room));
    }

    /// The target and the address of the slot the stack pointer is at.
    fn stack_place(&mut self) -> (Name, Name) {
        match self.stack().layout {
            Layout::Memory { block, .. } => (self.block(block), STACK.into()),
            Layout::Keyed { category, .. } => {
                let t = "_t0".into();
                self.content_name(category, t, STACK.into());
                ("@this".into(), t)
            }
            ref layout => unreachable!("no stack in {layout:?}"),
        }
    }

    /// What a `save` writes and a `restore` reads, by slot, in order: the return address
    /// but where the call puts it there, values, and each element of the arrays.
    fn slots_moved(&self, saved: &Saved) -> Vec<(u64, Moved)> {
        let is_stacked = self.facts.stacked.contains(&self.name);
        let moves = saved.moves.iter().filter(|k| **k > 0 || !is_stacked);
        let mut moved: Vec<(u64, Moved)> = moves
            .map(|k| match k {
                0 => (0, Moved::Return),
                k => (*k as u64, Moved::Value(saved.values[k - 1])),
            })
            .collect();
        let mut slot = 1 + saved.values.len() as u64;
        for a in &saved.arrays {
            let elements = 0..self.facts.program.arrays[*a].size();
            moved.extend(elements.clone().map(|k| (slot + k, Moved::Element(*a, k))));
            slot += elements.end;
        }
        moved
    }

    fn place_of(&mut self, moved: Moved) -> Place {
        match moved {
            Moved::Return => Place::Variable(self.return_variable(self.name)),
            Moved::Value(v) => Place::Variable(self.variable(v)),
            Moved::Element(a, k) => {
                let layout = self.facts.program.arrays[a].layout.as_ref();
                self.static_place(layout.expect("storage for an array saved"), k)
            }
        }
    }

    pub fn save(&mut self, saved: &Saved, checked: bool) {
        self.temporaries = 1; // _t0 is the keyed stack's key
        let slots = saved.slots(&self.facts.program.arrays);
        self.left = Some(slots);
        if checked {
            // With returns on the stack, the called function has one there too.
            let is_stacked = self.facts.stacked.contains(&self.name);
            self.check_room(slots + u64::from(is_stacked));
        }
        for (slot, item) in self.slots_moved(saved) {
            let place = self.place_of(item);
            let value = self.read_place(place, None);
            self.go_to_slot(slot);
            let (target, address) = self.stack_place();
            self.write(value, target, address);
        }
    }

    pub fn restore(&mut self, saved: &Saved) {
        self.temporaries = 1;
        for (slot, item) in self.slots_moved(saved).into_iter().rev() {
            self.go_to_slot(slot);
            let place = self.place_of(item);
            let into = match place {
                Place::Variable(name) => name,
                Place::Cell { .. } => "_t1".into(),
            };
            let (target, address) = self.stack_place();
            self.read(into, target, address);
            self.write_place(place, into);
        }
        self.shifted.clone_from(&saved.undone);
    }

    // Parameters undone after a call (CALLS.md C10).

    /// `dest = from + by`.
    pub fn step(&mut self, dest: Name, from: Name, by: i64) {
        let kind = if by < 0 { "sub" } else { "add" };
        self.op(kind, dest, from, integer(by.unsigned_abs()));
    }

    fn take_shift(&mut self, v: ValueId) -> i64 {
        let at = self.shifted.iter().position(|(p, _)| *p == v);
        at.map_or(0, |at| self.shifted.swap_remove(at).1)
    }

    /// Gives the parameters that `matters` picks their own values again.
    pub fn undo(&mut self, matters: impl Fn(ValueId) -> bool) {
        let (now, later) = std::mem::take(&mut self.shifted)
            .into_iter()
            .partition::<Vec<_>, _>(|(p, _)| matters(*p));
        self.shifted = later;
        for (p, by) in now {
            if let Some(p) = self.named(p) {
                self.step(p, p, -by);
            }
        }
    }

    /// The same for what `i` needs. What only takes a constant step from one waits: the
    /// two steps are one, and the next call may make it a third.
    pub fn undo_before(&mut self, i: &Instr) {
        if self.shifted.is_empty() {
            return;
        }
        match i {
            Instr::Op { kind, args, .. } if self.shifted_step(*kind, args).is_some() => {}
            Instr::Op { .. } | Instr::Copy { .. } => {
                let uses = i.uses();
                self.undo(|p| uses.contains(&p.into()));
            }
            Instr::Save { saved, .. } => self.undo(|p| saved.values.contains(&p)),
            Instr::Call { function, .. } if *function == self.name => {}
            // An element may be named by one.
            _ => self.undo(|_| true),
        }
    }

    /// For a whole step from a shifted parameter: its variable, and the step from what
    /// that holds.
    pub fn shifted_step(&self, kind: OpKind, args: &[Operand]) -> Option<(Name, i64)> {
        let (p, by) = step_of(kind, args)?;
        let (_, shift) = self.shifted.iter().find(|(v, _)| *v == p)?;
        Some((self.named(p)?, by - shift))
    }
}
