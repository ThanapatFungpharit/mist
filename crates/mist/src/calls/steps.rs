//! How a recursive call passes on its function's parameters (CALLS.md C10, C11).

use rustc_hash::FxHashSet;

use crate::analysis::fold::integer_of;
use crate::intern::Name;
use crate::ir::*;
use crate::mlog::OpKind;
use crate::numbers::EXACT_INT;

/// What a call of a function to itself passes for one of its parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Passed {
    /// The parameter, unchanged.
    Same,
    /// The parameter and a constant whole number, never 0.
    Step(i64),
    Other,
}

/// What a call with `args`, in `f`, passes for each parameter of `f`.
pub(super) fn passed(f: &Function, args: &[Arg]) -> Vec<Passed> {
    let pairs = f.params.iter().zip(args);
    pairs
        .map(|pair| match pair {
            (Dest::Value(p), Arg::Scalar(x)) => match stepped(f, *x) {
                _ if *x == (*p).into() => Passed::Same,
                Some((from, by)) if from == *p && by != 0 => Passed::Step(by),
                _ => Passed::Other,
            },
            (Dest::Array(p), Arg::Array(a)) if p == a => Passed::Same,
            _ => Passed::Other,
        })
        .collect()
}

/// The value and the whole number that `x` is the sum of.
pub fn stepped(f: &Function, x: Operand) -> Option<(ValueId, i64)> {
    let x = x.value()?;
    f.instrs().find_map(|i| match i {
        Instr::Op { dest, kind, args } if *dest == x => step_of(*kind, args),
        _ => None,
    })
}

/// The value and the whole number that an operation adds.
pub fn step_of(kind: OpKind, args: &[Operand]) -> Option<(ValueId, i64)> {
    match (kind, args) {
        (OpKind::Add, [Operand::Value(v), c] | [c, Operand::Value(v)]) => {
            Some((*v, integer_of(*c)?))
        }
        (OpKind::Sub, [Operand::Value(v), c]) => Some((*v, -integer_of(*c)?)),
        _ => None,
    }
}

/// How far from 0 a call may start a whole parameter, and the longest step it may take
/// from call to call. As for a counter (OPTIMIZE.md O10), it is then taken to stay within
/// 2^52, where each step is exact: leaving that would take years.
const FARTHEST: f64 = EXACT_INT / 4.0;
const LONGEST: u64 = 4_096;

/// The parameters that hold a whole number whenever their function is called: every call
/// gives them one, or a step from another such parameter.
pub(super) struct Whole(FxHashSet<(Name, ValueId)>);

impl Whole {
    pub fn new(program: &Program) -> Whole {
        let functions = program.functions.values();
        let params = functions.flat_map(|f| f.scalar_params().map(|p| (f.name, p)));
        let mut whole = Whole(params.collect());
        loop {
            let mut wrong = Vec::new();
            for caller in program.each_function() {
                for i in caller.instrs() {
                    let Instr::Call { function, args, .. } = i else {
                        continue;
                    };
                    for (p, a) in program.functions[function].params.iter().zip(args) {
                        if let (Dest::Value(p), Arg::Scalar(a)) = (p, a)
                            && whole.0.contains(&(*function, *p))
                            && !whole.is_given(caller, *a)
                        {
                            wrong.push((*function, *p));
                        }
                    }
                }
            }
            if wrong.is_empty() {
                return whole;
            }
            wrong.iter().for_each(|p| {
                whole.0.remove(p);
            });
        }
    }

    /// Whether `x`, an argument of a call in `f`, is a whole number.
    fn is_given(&self, f: &Function, x: Operand) -> bool {
        let is_near = |r: Range| r.integer && r.magnitude() <= FARTHEST;
        match x {
            Operand::Value(v) => {
                f[v].range.is_some_and(is_near)
                    || self.contains(f, v)
                    || stepped(f, x)
                        .is_some_and(|(p, by)| self.contains(f, p) && by.unsigned_abs() <= LONGEST)
            }
            _ => integer_of(x).is_some_and(|n| n.unsigned_abs() as f64 <= FARTHEST),
        }
    }

    /// Whether the parameter `p` of `f` is one.
    pub fn contains(&self, f: &Function, p: ValueId) -> bool {
        self.0.contains(&(f.name, p))
    }
}
