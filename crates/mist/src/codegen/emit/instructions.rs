//! Instructions and operations of the game (CODEGEN.md G3; MINDUSTRY.md §5).

use super::{Emitter, integer};
use crate::calls::remote::{CALL, JOIN, RUN, WAIT};
use crate::codegen::line::Line;
use crate::codegen::operations;
use crate::intern::Name;
use crate::ir::*;
use crate::mlog::text::quoted;
use crate::mlog::{Cmp, OpKind};
use crate::numbers::EXACT_INT;
use crate::semantics::catalog::{EXPOSED_READ, EXPOSED_WRITE, Operation, SYNC, TEAM_OF, operation};

impl Emitter<'_> {
    /// Emits instruction `n` of block `b`. Returns true after a tail call.
    pub fn instr(&mut self, b: BlockId, n: usize) -> bool {
        match &self.function.f[b].instrs[n] {
            Instr::Copy { dest, src } => {
                if let Some(d) = self.named(*dest)
                    && !matches!(src, Operand::Undef(_))
                {
                    let value = self.operand(*src);
                    if value != d {
                        self.set(d, value);
                    }
                }
            }
            Instr::Op { dest, kind, args } => {
                if let Some(d) = self.named(*dest) {
                    match self.shifted_step(*kind, args) {
                        Some((p, 0)) => self.set(d, p),
                        Some((p, by)) => self.step(d, p, by),
                        None => self.compute(d, *kind, args),
                    }
                }
            }
            Instr::Check {
                index,
                size,
                low,
                high,
            } => self.check(*index, *size, *low, *high),
            Instr::TextRead { dest, codes, index } => {
                if let Some(d) = self.named(*dest)
                    && !self.fused.contains(&(b, n))
                {
                    self.text_read(d, codes, *index);
                }
            }
            Instr::Slot { .. } | Instr::Address { .. } | Instr::Key { .. } => {}
            Instr::Bank { dest, part, layout } => {
                if let Some(d) = self.named(*dest) {
                    let part = self.operand(*part);
                    self.bank(d, part, layout);
                }
            }
            Instr::TableName {
                dest,
                index,
                layout,
            } => {
                if let Some(d) = self.named(*dest) {
                    let index = self.operand(*index);
                    self.table_name(d, index, layout);
                }
            }
            Instr::Load { dest, elem } => {
                if let Some(d) = self.named(*dest) {
                    self.load(d, *elem);
                }
            }
            Instr::Store { elem, value } => {
                let value = self.operand(*value);
                self.store(*elem, value);
            }
            Instr::CopyArray {
                dest,
                dest_indices,
                src,
                src_indices,
                ..
            } => self.copy_array((*dest, dest_indices), (*src, src_indices)),
            Instr::Call {
                dests,
                function,
                args,
                tail,
            } => return self.call(dests, *function, args, *tail),
            Instr::Save { saved, checked } => self.save(saved, *checked),
            Instr::Restore(saved) => self.restore(saved),
            Instr::Mindustry {
                dests, name, args, ..
            } => self.mindustry(dests, *name, args),
            Instr::Elem { .. } => unreachable!("storage selection leaves no elem"),
        }
        false
    }

    fn compute(&mut self, dest: Name, kind: OpKind, args: &[Operand]) {
        let args: Vec<Name> = args.iter().map(|x| self.operand(*x)).collect();
        match kind {
            OpKind::Number => self.set(dest, args[0]),
            OpKind::Neg => self.op("sub", dest, integer(0), args[0]),
            OpKind::Not => self.op("equal", dest, args[0], integer(0)),
            // Booleans are 1 or 0 (IR.md I2): `or` of the bits.
            OpKind::Or => self.op("or", dest, args[0], args[1]),
            _ => {
                let mut tokens = vec!["op".into(), kind.text().into(), dest];
                tokens.extend(args);
                self.emit(Line::plain(tokens));
            }
        }
    }

    /// An operation of the game's catalog. A unit method acts on the bound unit:
    /// the checker made sure it is its receiver (MINDUSTRY.md W5).
    fn operation(&mut self, op: &Operation, dests: &[ValueId], args: &[Operand]) {
        let operands: Vec<Name> = (args.iter())
            .map(|a| match a {
                Operand::Const(Const::Variant { variant, .. }) => *variant,
                _ => self.operand(*a),
            })
            .collect();
        let mut names: Vec<Name> = Vec::with_capacity(1 + op.temps);
        for d in dests {
            let name = self.named(*d).unwrap_or_else(|| self.temporary());
            names.push(name);
        }
        while names.len() < 1 + op.temps {
            names.push(self.temporary());
        }
        let result = names[0];
        if op.starts && operands.contains(&result) {
            // The result is set before the operands are read: give it a
            // temporary, so that it can't overwrite one of them.
            names[0] = self.temporary();
        }
        for line in operations::lines(op, &names, &operands) {
            self.emit(Line::plain(line));
        }
        if names[0] != result {
            self.set(result, names[0]);
        }
    }

    /// Waits until a helper processor sets its `mistcall` back to 0 (CALLS.md
    /// C7): a loop of a `read` and a `jump`, while it is above 0. With `stops`,
    /// the function may stop the helper, which then sets it to -1: this program
    /// stops too. The loop's weight is one pass, as if the helper were done: how
    /// long it takes isn't known.
    fn wait_for(&mut self, processor: Operand, stops: bool) {
        let t = self.temporary();
        let weight = self.function.runs[self.current.index()];
        let top = self.weights.weighed(weight);
        self.place_label(top);
        let target = self.operand(processor);
        self.read(t, target, Name::new(quoted(CALL)));
        self.jump_if(top, Cmp::GreaterThan, t, integer(0));
        if stops {
            self.stop_if(Cmp::LessThan, t, integer(0));
        }
        let after = self.weights.weighed(weight);
        self.place_label(after);
    }

    /// The most characters `x` prints, for a string that is known to hold constant
    /// texts and for an integer of a known range: the game prints one without a
    /// fraction or an exponent.
    fn longest_text(&self, x: Operand) -> Option<usize> {
        let v = x.value()?;
        if let Some(longest) = self.function.longest.get(&v) {
            return Some(*longest);
        }
        let range = self.function.f[v].range?;
        let is_exact = range.integer && range.magnitude() <= EXACT_INT;
        let ends = [range.lo, range.hi].map(|end| (end as i64).to_string().len());
        is_exact.then(|| ends[0].max(ends[1]))
    }

    fn mindustry(&mut self, dests: &[ValueId], name: Name, args: &[Operand]) {
        let dest = dests.first().and_then(|d| self.named(*d));
        match (name.as_str(), args) {
            // Its uses name the block (MINDUSTRY.md W1).
            ("link", _) => {}
            ("print", [x]) => {
                let longest = self.longest_text(*x);
                let x = self.operand(*x);
                let line = Line::plain(vec!["print".into(), x]);
                self.emit(line.with_longest(longest));
            }
            (EXPOSED_WRITE, [Operand::Const(Const::Str(variable)), x]) => {
                let value = self.operand(*x);
                self.set(*variable, value);
            }
            (SYNC, [Operand::Const(Const::Str(variable))]) => {
                self.line(["sync".into(), *variable]);
            }
            (RUN, [processor, number]) => {
                let op = operation("Building.write_var").expect("an operation of the catalog");
                let call = Const::Str(Name::new(CALL)).into();
                self.operation(op, dests, &[*processor, call, *number]);
            }
            (WAIT | JOIN, [processor, Operand::Const(Const::Bool(stops))]) => {
                self.wait_for(*processor, *stops);
            }
            ("builtin" | "rand" | "lookup" | "sensor" | TEAM_OF | EXPOSED_READ, _) => {
                if let Some(d) = dest {
                    self.value_of(d, &name, args);
                }
            }
            _ => {
                let op = operation(&name).expect("an operation of the catalog");
                self.operation(op, dests, args);
            }
        }
    }

    /// An operation that does nothing but give a value.
    fn value_of(&mut self, d: Name, name: &str, args: &[Operand]) {
        match (name, args) {
            ("builtin", [symbol]) => {
                let value = self.operand(*symbol);
                self.set(d, value);
            }
            ("rand", [x]) => {
                let x = self.operand(*x);
                self.line(["op".into(), "rand".into(), d, x]);
            }
            ("lookup", [Operand::Const(Const::Str(category)), x]) => {
                let index = self.operand(*x);
                self.lookup(*category, d, index);
            }
            (TEAM_OF, [x]) => {
                // A `lookup` of null is one of 0, @derelict.
                let (number, t) = (self.operand(*x), self.temporary());
                self.lookup("team".into(), t, number);
                let null = "null".into();
                self.line([
                    "select".into(),
                    d,
                    "strictEqual".into(),
                    number,
                    null,
                    null,
                    t,
                ]);
            }
            ("sensor", [from, property]) => {
                let (from, property) = (self.operand(*from), self.operand(*property));
                self.sensor(d, from, property);
            }
            // The exposed variable itself, under its own name (W6).
            (EXPOSED_READ, [Operand::Const(Const::Str(variable))]) => self.set(d, *variable),
            _ => unreachable!("no code for {name}"),
        }
    }
}
