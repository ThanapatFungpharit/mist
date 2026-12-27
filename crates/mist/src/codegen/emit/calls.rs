//! Calls, returns and the stack (CODEGEN.md §4.1, §5).

use super::elements::Place;
use super::{Emitter, STACK, integer};
use crate::calls::{step_of, stepped};
use crate::codegen::line::Line;
use crate::intern::Name;
use crate::ir::*;
use crate::mlog::{Cmp, OpKind};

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
        let is_reserved = std::mem::take(&mut self.is_return_reserved);
        let is_mine_stacked = facts.stacked.contains(&self.name);
        let is_theirs_stacked = facts.stacked.contains(&callee);
        if tail {
            match (is_mine_stacked, is_theirs_stacked) {
                (true, true) => {}
                (true, false) => {
                    // Hand the address on top of the stack to the callee.
                    self.move_stack("sub");
                    let (target, address) = self.stack_place();
                    self.read(self.return_variable(callee), target, address);
                }
                (false, true) => {
                    self.check_room(1);
                    let (target, address) = self.stack_place();
                    self.write(self.return_variable(self.name), target, address);
                    self.move_stack("add");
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
            if !is_reserved {
                self.check_room(1);
            }
            let (target, address) = self.stack_place();
            self.emit(Line::push_label(back, target, address));
            self.move_stack("add");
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
        if self.facts.stacked.contains(&self.name) {
            self.move_stack("sub");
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

    /// Moves the stack pointer by one: `add` or `sub`.
    fn move_stack(&mut self, kind: &str) {
        self.op(kind, STACK.into(), STACK.into(), integer(1));
    }

    /// Stops unless `slots` more values fit.
    fn check_room(&mut self, slots: u64) {
        let room = i128::from(self.stack().capacity) - i128::from(slots);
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

    /// What a `save` pushes, in order: its values, each element of its arrays,
    /// then the return address.
    fn stack_items(&mut self, saved: &Saved) -> Vec<Place> {
        let values = saved.values.iter();
        let mut items: Vec<Place> = values.map(|v| Place::Variable(self.variable(*v))).collect();
        for a in &saved.arrays {
            let array = &self.facts.program.arrays[*a];
            let layout = array.layout.as_ref().expect("storage for an array saved");
            items.extend((0..array.size()).map(|k| self.static_place(layout, k)));
        }
        if saved.ret && !self.facts.stacked.contains(&self.name) {
            items.push(Place::Variable(self.return_variable(self.name)));
        }
        items
    }

    pub fn save(&mut self, saved: &Saved, checked: bool) {
        self.temporaries = 1; // _t0 is the keyed stack's key
        if checked {
            self.check_room(saved.slots(&self.facts.program.arrays));
        }
        // With returns on the stack, the call pushes the return address this
        // save counted.
        self.is_return_reserved = saved.ret && self.facts.stacked.contains(&self.name);
        for item in self.stack_items(saved) {
            let value = self.read_place(item, None);
            let (target, address) = self.stack_place();
            self.write(value, target, address);
            self.move_stack("add");
        }
    }

    pub fn restore(&mut self, saved: &Saved) {
        self.temporaries = 1;
        for item in self.stack_items(saved).into_iter().rev() {
            self.move_stack("sub");
            let into = match item {
                Place::Variable(name) => name,
                Place::Cell { .. } => "_t1".into(),
            };
            let (target, address) = self.stack_place();
            self.read(into, target, address);
            self.write_place(item, into);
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
