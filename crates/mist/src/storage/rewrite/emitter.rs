//! Writing instructions, with their index arithmetic folded.

use crate::analysis::summary::indices_in_bounds;
use crate::intern::Name;
use crate::ir::*;
use crate::mlog::OpKind;

pub(super) struct Emitter<'a> {
    pub f: &'a mut Function,
    pub out: Vec<Instr>,
}

impl Emitter<'_> {
    pub fn new(f: &mut Function) -> Emitter<'_> {
        Emitter { f, out: Vec::new() }
    }

    pub fn value(&mut self, ty: Scalar, hint: &str, range: Option<Range>) -> ValueId {
        let hint = Name::new(hint);
        self.f.add_value(Value { ty, hint, range })
    }

    /// `kind` of `args`, as a number named after `hint`.
    pub fn compute(&mut self, kind: OpKind, args: &[Operand], hint: &str) -> ValueId {
        let dest = self.value(Scalar::Number, hint, None);
        self.compute_into(dest, kind, args);
        dest
    }

    pub fn compute_into(&mut self, dest: ValueId, kind: OpKind, args: &[Operand]) {
        self.out.push(Instr::Op {
            dest,
            kind,
            args: args.to_vec(),
        });
    }

    /// `a + n`, where `n` is an integer.
    pub fn plus(&mut self, a: Operand, n: u64) -> Operand {
        match a {
            Operand::Const(Const::Number(x)) => Operand::number(x.trunc() + i128::from(n)),
            _ if n == 0 => a,
            _ => (self.compute(OpKind::Add, &[a, Operand::number(n)], "")).into(),
        }
    }

    fn truncated(&mut self, x: Operand) -> Operand {
        match x {
            Operand::Const(Const::Number(n)) => Operand::number(n.trunc()),
            Operand::Value(v) if self.f[v].range.is_some_and(|r| r.integer) => x,
            _ => (self.compute(OpKind::BitOr, &[x, Operand::number(0)], "")).into(),
        }
    }

    /// The row-major index of `indices`, one for each of `dims`.
    ///
    /// `direct`: the index goes into `read`, `write` or `lookup` with nothing
    /// added or multiplied, and those truncate it themselves (`numi()`), exactly
    /// as `or i 0` would. A one-dimensional index then needs no truncation of
    /// its own.
    pub fn linear(&mut self, indices: &[Operand], dims: &[u64], direct: bool) -> Operand {
        if let [x @ Operand::Value(_)] = indices
            && direct
        {
            return *x;
        }
        let mut result = Operand::number(0);
        for (x, size) in indices.iter().zip(dims) {
            let part = self.truncated(*x);
            let scaled = self.times(result, *size);
            result = match (scaled, part) {
                (Operand::Const(Const::Number(a)), Operand::Const(Const::Number(b))) => {
                    Operand::number(a.trunc() + b.trunc())
                }
                (a, Operand::Const(Const::Number(b))) if b.trunc() == 0 => a,
                (a, b) => self.compute(OpKind::Add, &[a, b], "").into(),
            };
        }
        result
    }

    fn times(&mut self, a: Operand, n: u64) -> Operand {
        match a {
            Operand::Const(Const::Number(x)) => Operand::number(x.trunc() * i128::from(n)),
            _ if n == 1 => a,
            _ => (self.compute(OpKind::Mul, &[a, Operand::number(n)], "")).into(),
        }
    }

    /// Tests each index that isn't known to be in range.
    pub fn checks(&mut self, indices: &[Operand], dims: &[u64]) {
        for (x, size) in indices.iter().zip(dims) {
            if !indices_in_bounds(self.f, &[*x], &[*size]) {
                self.out.push(Instr::Check {
                    index: *x,
                    size: *size,
                    low: true,
                    high: true,
                });
            }
        }
    }

    /// Ends block `b` with what was written: the program stops there.
    pub fn stop(self, b: BlockId) {
        let block = &mut self.f[b];
        block.instrs = self.out;
        block.terminator = Terminator::Unreachable;
    }
}
