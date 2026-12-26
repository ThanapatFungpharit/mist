//! Values known when the program is compiled (SEMANTICS.md S21).

use super::analysis::NUMBER;
use super::catalog::{CONSTANTS, PACK_COLOR, math_constant, math_operation};
use super::types::Type;
use crate::mlog::{OpKind, Value, evaluate};
use crate::numbers::{EXACT_INT, Number, is_integer, nearest_literal, pack_color};
use crate::source::Span;
use crate::syntax::ast::{BinaryOp, Expr, ExprKind, UnaryOp};
use crate::syntax::tokens::Str;

#[derive(Clone, Debug, PartialEq)]
pub enum Constant {
    Number(Number),
    Bool(bool),
    Str(Str),
    /// Content or a team, such as `@copper`, without its `@`.
    Content(Str),
    Variant {
        enumeration: Str,
        variant: Str,
    },
}

/// Why an expression has no value while compiling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unknown {
    /// What is there is computed while the program runs.
    Varies(Span),
    /// What is there isn't a finite number, such as `1 / 0`: `null` in MLOG.
    Null(Span),
    /// An error that the checker reports, or has reported.
    Wrong,
}

pub type Known = Result<Constant, Unknown>;

/// The value of `expr`, computed as MLOG computes it. `named` gives the value
/// of a name, or of another operand that only the checker knows.
pub fn known(expr: &Expr, named: &impl Fn(&Expr) -> Known) -> Known {
    // A chain of operators can be any length (GRAMMAR.md D16).
    let mut spine = Vec::new();
    let mut first = expr;
    while let ExprKind::Binary { op, left, right } = &first.kind {
        let kind = match op {
            BinaryOp::And => OpKind::And,
            BinaryOp::Or => OpKind::Or,
            op => operator(*op).ok_or(Unknown::Varies(first.span))?,
        };
        spine.push((first.span, kind, right));
        first = left;
    }
    let mut value = operand(first, named)?;
    for (span, kind, right) in spine.into_iter().rev() {
        value = applied(kind, &[value, known(right, named)?], span)?;
    }
    Ok(value)
}

fn operand(expr: &Expr, named: &impl Fn(&Expr) -> Known) -> Known {
    let varies = Err(Unknown::Varies(expr.span));
    match &expr.kind {
        ExprKind::Number(n) => Ok(Constant::Number(*n)),
        ExprKind::Bool(b) => Ok(Constant::Bool(*b)),
        ExprKind::Str(text) => Ok(Constant::Str(text.clone())),
        ExprKind::Constant(name) => match (math_constant(name), CONSTANTS.get(&**name)) {
            (Some(x), _) => Ok(Constant::Number(Number::Float(x))),
            (_, Some(t)) if t.is_named() => Ok(Constant::Content(name.clone())),
            (_, Some(_)) => varies,
            (_, None) => Err(Unknown::Wrong),
        },
        ExprKind::Variant {
            enumeration,
            variant,
        } => named(expr).or_else(|why| match why {
            // One of an enum whose variants hold values isn't constant (S33).
            Unknown::Varies(_) => Err(why),
            _ => Ok(Constant::Variant {
                enumeration: enumeration.clone(),
                variant: variant.clone(),
            }),
        }),
        ExprKind::Unary { op, operand } => {
            let kind = match op {
                UnaryOp::Neg => OpKind::Neg,
                UnaryOp::BitNot => OpKind::BitNot,
                UnaryOp::Not => OpKind::Not,
                UnaryOp::Deref | UnaryOp::Borrow | UnaryOp::BorrowMut => return varies,
            };
            applied(kind, &[known(operand, named)?], expr.span)
        }
        ExprKind::Call { callee, args } => {
            let ExprKind::Name(name) = &callee.kind else {
                return varies;
            };
            if &**name == NUMBER {
                return named(expr);
            }
            if &**name == PACK_COLOR {
                let channels: Vec<Constant> = args
                    .iter()
                    .map(|arg| known(arg, named))
                    .collect::<Result<_, _>>()?;
                return match channels[..] {
                    [
                        Constant::Number(r),
                        Constant::Number(g),
                        Constant::Number(b),
                        Constant::Number(a),
                    ] => {
                        let color = pack_color([r, g, b, a].map(Number::to_f64));
                        Ok(Constant::Number(Number::Float(color)))
                    }
                    _ => Err(Unknown::Wrong),
                };
            }
            let Some(kind) = math_operation(name).filter(|k| k.is_exact()) else {
                return varies;
            };
            let args: Vec<Constant> = args
                .iter()
                .map(|arg| known(arg, named))
                .collect::<Result<_, _>>()?;
            if args.len() != if kind.is_unary() { 1 } else { 2 } {
                return Err(Unknown::Wrong);
            }
            applied(kind, &args, expr.span)
        }
        ExprKind::Name(_) | ExprKind::Field { .. } => named(expr),
        _ => varies,
    }
}

/// `kind` applied to values, for the expression at `span`.
fn applied(kind: OpKind, args: &[Constant], span: Span) -> Known {
    use OpKind::*;
    let numbers = args.iter().all(|a| matches!(a, Constant::Number(_)));
    let bools = args.iter().all(|a| matches!(a, Constant::Bool(_)));
    match kind {
        Not | And | Or if !bools => return Err(Unknown::Wrong),
        Equal | NotEqual if !numbers => {
            return Ok(Constant::Bool((args[0] == args[1]) == (kind == Equal)));
        }
        _ if !numbers && !bools => return Err(Unknown::Wrong),
        _ => {}
    }
    let args = args.iter().map(|a| match a {
        Constant::Number(n) => Value::Number(n.to_f64()),
        Constant::Bool(b) => Value::Bool(*b),
        _ => Value::Null,
    });
    match evaluate(kind, &args.collect::<Vec<_>>()) {
        Value::Bool(b) => Ok(Constant::Bool(b)),
        Value::Number(x) => Ok(Constant::Number(held(x))),
        _ => Err(Unknown::Null(span)),
    }
}

/// `x` as a literal holds it: what the program uses is written as one.
fn held(x: f64) -> Number {
    if is_integer(x) && x.abs() <= EXACT_INT {
        Number::Int(x as i128)
    } else {
        Number::Float(nearest_literal(x))
    }
}

/// The operation a binary operator computes; `None` for `and`, `or` and
/// ranges.
pub fn operator(op: BinaryOp) -> Option<OpKind> {
    Some(match op {
        BinaryOp::Add => OpKind::Add,
        BinaryOp::Sub => OpKind::Sub,
        BinaryOp::Mul => OpKind::Mul,
        BinaryOp::Div => OpKind::Div,
        BinaryOp::Mod => OpKind::Mod,
        BinaryOp::Pow => OpKind::Pow,
        BinaryOp::BitAnd => OpKind::BitAnd,
        BinaryOp::BitOr => OpKind::BitOr,
        BinaryOp::BitXor => OpKind::BitXor,
        BinaryOp::Shl => OpKind::Shl,
        BinaryOp::Shr => OpKind::Shr,
        BinaryOp::Eq => OpKind::Equal,
        BinaryOp::Ne => OpKind::NotEqual,
        BinaryOp::Lt => OpKind::LessThan,
        BinaryOp::Le => OpKind::LessThanEq,
        BinaryOp::Gt => OpKind::GreaterThan,
        BinaryOp::Ge => OpKind::GreaterThanEq,
        BinaryOp::And | BinaryOp::Or | BinaryOp::Range | BinaryOp::RangeInclusive => {
            return None;
        }
    })
}

impl Constant {
    /// Its type, given that of the content it names.
    pub fn ty(&self) -> Type {
        match self {
            Constant::Number(_) => Type::Number,
            Constant::Bool(_) => Type::Bool,
            Constant::Str(_) => Type::Str,
            Constant::Content(name) => CONSTANTS.get(&**name).cloned().unwrap_or(Type::Error),
            Constant::Variant { enumeration, .. } => Type::Enum(enumeration.clone()),
        }
    }
}
