//! Short-circuit diamonds of `bool` values become logical operations
//! (OPTIMIZE.md §6, O18).
//!
//! Lowering gives `a and b` and `a or b` as branches (IR.md §8): the value of
//! one is a block parameter that receives `true` or `false` from each arm.
//! When both operands are `bool` values already computed, one `land` or `lor`
//! gives the same value:
//!
//! ```text
//! h:  branch equal p, true ? m : j(false)        h:  r = land p, q
//! m:  branch equal q, true ? j(true) : j(false)  →     jump j(r)
//! ```

use super::Context;
use crate::analysis::fold::bool_of;
use crate::ir::*;
use crate::mlog::{Cmp, OpKind};

/// The `bool` value that is true exactly when `left cmp right` is `holds`, if
/// the branch only tests a `bool` value against `true` or `false`. Any other
/// test would need an instruction of its own.
fn tested_value(
    f: &Function,
    cmp: Cmp,
    left: Operand,
    right: Operand,
    holds: bool,
) -> Option<ValueId> {
    if !matches!(cmp, Cmp::Equal | Cmp::NotEqual) {
        return None;
    }
    let (tested, against) = match (left, right) {
        (Operand::Value(v), x) | (x, Operand::Value(v)) => (v, bool_of(x)?),
        _ => return None,
    };
    // `tested == true` and `tested != false` hold when it is true.
    let is_same = against == ((cmp == Cmp::Equal) == holds);
    (is_same && f[tested].ty == Scalar::Bool).then_some(tested)
}

/// The values that reach a `branch` or a `return`, directly or passed on
/// through the parameters of other blocks.
fn tested_values(f: &Function) -> Vec<bool> {
    let mut passed_to = vec![Vec::new(); f.value_count()];
    let mut reached = Vec::new();
    for (_, block) in f.each_block() {
        // A returned value may be tested by a caller it is inlined into.
        if matches!(
            block.terminator,
            Terminator::Branch { .. } | Terminator::Return(_)
        ) {
            block.terminator.for_each_use(|x| reached.extend(x.value()));
        }
        for e in block.terminator.edges() {
            for (p, a) in f[e.target].params.iter().zip(&e.args) {
                passed_to[p.index()].extend(a.value());
            }
        }
    }
    // Walk back from each tested value to the values that feed it.
    let mut is_tested = vec![false; f.value_count()];
    while let Some(v) = reached.pop() {
        if !std::mem::replace(&mut is_tested[v.index()], true) {
            reached.extend(&passed_to[v.index()]);
        }
    }
    is_tested
}

/// A diamond that one operation replaces.
struct Diamond {
    middle: BlockId,
    /// The edge that skips the middle.
    to_join: Edge,
    /// Which argument of it the result takes the place of.
    result: usize,
    kind: OpKind,
    operands: [ValueId; 2],
}

/// The diamond that `h`'s branch starts, if it is one that O18 allows.
fn diamond(
    f: &Function,
    h: BlockId,
    predecessors: &[Vec<BlockId>],
    is_tested: &[bool],
) -> Option<Diamond> {
    let Terminator::Branch {
        cmp,
        left,
        right,
        then,
        otherwise,
    } = &f[h].terminator
    else {
        return None;
    };
    let of_side = |to_middle: &Edge, to_join: &Edge, middle_on_true: bool| {
        let (middle, join) = (to_middle.target, to_join.target);
        let block = &f[middle];
        let Terminator::Branch {
            cmp: middle_cmp,
            left: middle_left,
            right: middle_right,
            then: on_true,
            otherwise: on_false,
        } = &block.terminator
        else {
            return None;
        };
        if [h, join, f.entry()].contains(&middle)
            || join == h
            || !block.params.is_empty()
            || !block.instrs.is_empty()
            || predecessors[middle.index()] != [h]
            || on_true.target != join
            || on_false.target != join
        {
            return None;
        }
        // Exactly one parameter of the join tells the three edges apart.
        let mut differing = (0..to_join.args.len()).filter(|k| {
            [on_true, on_false]
                .iter()
                .any(|e| e.args[*k] != to_join.args[*k])
        });
        let (Some(k), None) = (differing.next(), differing.next()) else {
            return None;
        };
        let result = f[join].params[k];
        if f[result].ty != Scalar::Bool || is_tested[result.index()] {
            // A tested result is better left to the branches: each arm settles
            // the test, and threading and code generation send it straight to
            // its side (O9, CODEGEN.md G4).
            return None;
        }
        let short_circuit = bool_of(to_join.args[k])?;
        let (on_true, on_false) = (bool_of(on_true.args[k])?, bool_of(on_false.args[k])?);
        if on_true == on_false {
            return None;
        }
        let of_middle = tested_value(f, *middle_cmp, *middle_left, *middle_right, on_true)?;
        // `h` short-circuits to `true` for an `or` and to `false` for an
        // `and`. The `or` is true when `h` goes to the join, the `and` when it
        // goes to the middle.
        let of_head = tested_value(f, *cmp, *left, *right, middle_on_true != short_circuit)?;
        Some(Diamond {
            middle,
            to_join: to_join.clone(),
            result: k,
            kind: if short_circuit {
                OpKind::Or
            } else {
                OpKind::And
            },
            operands: [of_head, of_middle],
        })
    };
    of_side(then, otherwise, true).or_else(|| of_side(otherwise, then, false))
}

/// Collapses each short-circuit diamond of two `bool` values that no branch
/// tests into `land` or `lor` (O18).
pub fn logical_operations(f: &mut Function, _: &Context) -> bool {
    let mut predecessors = f.predecessors();
    let is_tested = tested_values(f);
    let mut is_removed = vec![false; f.block_count()];
    for h in f.order.clone() {
        if is_removed[h.index()] {
            continue;
        }
        let Some(found) = diamond(f, h, &predecessors, &is_tested) else {
            continue;
        };
        let dest = f.new_value(Scalar::Bool);
        let mut edge = found.to_join;
        edge.args[found.result] = dest.into();
        let entering = &mut predecessors[edge.target.index()];
        entering.retain(|p| *p != h && *p != found.middle);
        entering.push(h);
        f[h].instrs.push(Instr::Op {
            dest,
            kind: found.kind,
            args: found.operands.map(Operand::Value).to_vec(),
        });
        f[h].terminator = Terminator::Jump(edge);
        is_removed[found.middle.index()] = true;
    }
    f.order.retain(|b| !is_removed[b.index()]);
    is_removed.contains(&true)
}
