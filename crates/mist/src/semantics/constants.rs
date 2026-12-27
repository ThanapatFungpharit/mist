//! Values known when the program is compiled (SEMANTICS.md S21).

use std::sync::Arc;

use super::analysis::BindingId;
use super::catalog::{CONSTANTS, TEAMS};
use super::types::Type;
use crate::content::CONTENT;
use crate::intern::Name;
use crate::mlog::{OpKind, Value, evaluate};
use crate::numbers::{EXACT_INT, Number, is_integer, nearest_literal};
use crate::source::Span;
use crate::syntax::ast::BinaryOp;
use crate::syntax::tokens::Str;

/// How many elements an array may have, with those of the arrays in it: no processor holds
/// as many (SEMANTICS.md §2.2).
pub const MAX_ELEMENTS: u64 = 100_000;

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
    Array(Arc<Vec<Constant>>),
    /// A struct with its fields as they are written, or a tuple, whose name is empty.
    /// `()` is a tuple without parts.
    Struct {
        name: Str,
        fields: Arc<Vec<(Str, Constant)>>,
    },
    /// A variant of an enum whose variants hold values (S33).
    Made {
        enumeration: Str,
        variant: Str,
        values: Arc<Vec<Constant>>,
    },
}

/// How many ids the values of a type of content have, from 0 (SEMANTICS.md S49).
pub fn id_count(ty: &Type) -> Option<u64> {
    let category = match ty {
        Type::Item => "item",
        Type::Liquid => "liquid",
        Type::Block => "block",
        Type::UnitType => "unit",
        Type::Team => return Some(256),
        _ => return None,
    };
    Some(CONTENT[&Name::new(category)].len() as u64)
}

/// The id of a constant, such as `copper`, if it has one of its own.
pub fn id_of(name: &str) -> Option<u64> {
    let place = |names: &Vec<Name>| names.iter().position(|n| n.as_str() == name);
    let team = || TEAMS.iter().position(|t| *t == name);
    let id = CONTENT.values().find_map(place).or_else(team);
    id.map(|id| id as u64)
}

/// The number that a constant stands for as an index (SEMANTICS.md S49). `number` gives
/// that of a variant.
pub fn index_of(index: &Constant, number: impl Fn(&str, &str) -> Option<i64>) -> Option<Number> {
    Some(match index {
        Constant::Number(n) => *n,
        Constant::Content(name) => Number::Int(id_of(name)?.into()),
        Constant::Variant {
            enumeration,
            variant,
        } => Number::Int(number(enumeration, variant)?.into()),
        _ => return None,
    })
}

/// Why an expression has no value while compiling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unknown {
    /// What is there is computed while the program runs.
    Varies(Span),
    /// What is there isn't a finite number, such as `1 / 0`: `null` in MLOG.
    Null(Span),
    /// What is there calls a function that can't give a value.
    Fails(Span, Fault),
    /// A constant whose value isn't known yet.
    Needs(BindingId),
    /// An error that the checker reports, or has reported.
    Wrong,
}

/// Why a function gives no value while compiling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// What is here needs the program to run.
    Varies(Span),
    Endless,
    /// It stops the program, or reaches past the end of an array.
    Stops,
    Index,
    /// It makes an array of more than [`MAX_ELEMENTS`].
    Large,
}

pub type Known = Result<Constant, Unknown>;

/// `kind` applied to values, for the expression at `span`.
pub(super) fn applied(kind: OpKind, args: &[Constant], span: Span) -> Known {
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
    /// Its type, given that of the content it names. That of one with parts takes more
    /// than its value.
    pub fn ty(&self) -> Type {
        match self {
            Constant::Number(_) => Type::Number,
            Constant::Bool(_) => Type::Bool,
            Constant::Str(_) => Type::Str,
            Constant::Content(name) => CONSTANTS.get(&**name).cloned().unwrap_or(Type::Error),
            Constant::Variant { enumeration, .. } => Type::Enum(enumeration.clone()),
            Constant::Array(_) | Constant::Struct { .. } | Constant::Made { .. } => Type::Error,
        }
    }

    pub(super) fn unit() -> Constant {
        Constant::Struct {
            name: "".into(),
            fields: Arc::default(),
        }
    }

    pub(super) fn number(x: f64) -> Constant {
        Constant::Number(held(x))
    }

    /// How many elements the arrays in it have together.
    pub(super) fn elements(&self) -> u64 {
        let all = |parts: &mut dyn Iterator<Item = &Constant>| {
            parts.map(Constant::elements).fold(0, u64::saturating_add)
        };
        match self {
            Constant::Array(elements) => {
                let each = elements.first().map_or(0, Constant::elements);
                (elements.len() as u64).saturating_mul(each.max(1))
            }
            Constant::Struct { fields, .. } => all(&mut fields.iter().map(|(_, x)| x)),
            Constant::Made { values, .. } => all(&mut values.iter()),
            _ => 0,
        }
    }

    /// Whether it has parts of its own.
    pub fn has_parts(&self) -> bool {
        matches!(
            self,
            Constant::Array(_) | Constant::Struct { .. } | Constant::Made { .. }
        )
    }
}
