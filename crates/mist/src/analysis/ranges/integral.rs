//! The values that are integers, however large.

use crate::ir::*;
use crate::mlog::OpKind;
use crate::numbers::is_integer;

/// The `number` values that are always an integer or `null`, however large, by
/// value: weaker than a range, which a value that may grow without bound
/// doesn't get. A sum or product of integers rounds to an integer, as every
/// double from 2^53 up is one; one that overflows is `null`, which the next
/// operation reads as 0.
pub fn integral_values(f: &Function) -> Vec<bool> {
    let mut found = vec![false; f.value_count()];
    let mut passed: Vec<(ValueId, Operand)> = Vec::new();
    for (_, block) in f.each_block() {
        for v in block.instrs.iter().flat_map(Instr::defs) {
            found[v.index()] = f[v].ty == Scalar::Number;
        }
        for e in block.terminator.edges() {
            for (p, a) in f[e.target].params.iter().zip(&e.args) {
                found[p.index()] = f[*p].ty == Scalar::Number;
                passed.push((*p, *a));
            }
        }
    }
    let is_known = |v: ValueId| f[v].range.is_some_and(|r| r.integer);
    for v in f.scalar_params() {
        found[v.index()] = is_known(v);
    }
    // Every value is taken to be one until something shows it isn't: around a
    // loop, a counter is an integer because it starts as one and stays one.
    let mut changed = true;
    while changed {
        changed = false;
        let is_integral = |found: &[bool], x: Operand| match x {
            Operand::Const(Const::Number(n)) => is_integer(n.to_f64()),
            Operand::Const(Const::Bool(_)) => true,
            Operand::Value(v) => found[v.index()],
            Operand::Const(_) | Operand::Symbol(..) => false,
            Operand::Undef(_) => true, // never read
        };
        let mut rule_out = |found: &mut [bool], v: ValueId, holds: bool| {
            if found[v.index()] && !holds && !is_known(v) {
                found[v.index()] = false;
                changed = true;
            }
        };
        for (p, a) in &passed {
            let holds = is_integral(&found, *a);
            rule_out(&mut found, *p, holds);
        }
        for i in f.instrs() {
            for v in i.defs() {
                let holds = match i {
                    Instr::Copy { src, .. } => is_integral(&found, *src),
                    Instr::TextRead { .. } => true,
                    Instr::Op { kind, args, .. } => match kind {
                        OpKind::Number
                        | OpKind::Floor
                        | OpKind::Ceil
                        | OpKind::Round
                        | OpKind::Sign
                        | OpKind::IDiv
                        | OpKind::BitAnd
                        | OpKind::BitOr
                        | OpKind::BitXor
                        | OpKind::BitNot
                        | OpKind::Shl
                        | OpKind::Shr => true,
                        OpKind::Add
                        | OpKind::Sub
                        | OpKind::Mul
                        | OpKind::Mod
                        | OpKind::EMod
                        | OpKind::Neg
                        | OpKind::Abs
                        | OpKind::Min
                        | OpKind::Max => args.iter().all(|a| is_integral(&found, *a)),
                        _ => false,
                    },
                    _ => false,
                };
                rule_out(&mut found, v, holds);
            }
        }
    }
    found
}
