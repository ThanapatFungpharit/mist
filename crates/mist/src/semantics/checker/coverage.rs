//! Which values the patterns of a `match` leave out (SEMANTICS.md S14, S34).

use crate::semantics::constants::Constant;
use crate::semantics::types::Type;
use crate::syntax::tokens::Str;

/// A value that isn't a number.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Key {
    Bool(bool),
    Str(Str),
    Content(Str),
    Variant(Str),
}

/// Numbers from `lo` to `hi`, each of which it may include.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Interval {
    pub lo: (f64, bool),
    pub hi: (f64, bool),
}

impl Interval {
    pub const ALL: Interval = Interval {
        lo: (f64::NEG_INFINITY, false),
        hi: (f64::INFINITY, false),
    };

    pub fn is_empty(self) -> bool {
        self.lo.0 > self.hi.0 || (self.lo.0 >= self.hi.0 && !(self.lo.1 && self.hi.1))
    }

    pub fn and(self, other: Interval) -> Interval {
        let (a, b) = (self, other);
        let is_later = b.lo.0 > a.lo.0 || (b.lo.0 >= a.lo.0 && !b.lo.1);
        let is_earlier = b.hi.0 < a.hi.0 || (b.hi.0 <= a.hi.0 && !b.hi.1);
        Interval {
            lo: if is_later { b.lo } else { a.lo },
            hi: if is_earlier { b.hi } else { a.hi },
        }
    }

    /// What is left of it without `other`: before and after.
    pub fn without(self, other: Interval) -> impl Iterator<Item = Interval> {
        let before = Interval {
            lo: self.lo,
            hi: (other.lo.0, !other.lo.1),
        };
        let after = Interval {
            lo: (other.hi.0, !other.hi.1),
            hi: self.hi,
        };
        [self.and(before), self.and(after)]
            .into_iter()
            .filter(|x| !x.is_empty())
    }
}

/// What a pattern matches.
#[derive(Clone, Debug)]
pub(super) enum Matches {
    All,
    One(Key),
    Numbers(Interval),
    /// A variant with its values, or a struct or a tuple, whose name is empty, with
    /// all of its fields.
    Parts(Str, Vec<Matches>),
}

impl Matches {
    pub fn of(value: Constant) -> Matches {
        Matches::One(match value {
            Constant::Number(n) => {
                let end = (n.to_f64(), true);
                return Matches::Numbers(Interval { lo: end, hi: end });
            }
            Constant::Bool(b) => Key::Bool(b),
            Constant::Str(text) => Key::Str(text),
            Constant::Content(name) => Key::Content(name),
            Constant::Variant { variant, .. } => Key::Variant(variant),
            Constant::Array(_) | Constant::Struct { .. } | Constant::Made { .. } => {
                unreachable!("a constant with parts is no pattern (S21)")
            }
        })
    }

    /// Whether it matches `piece`, which no pattern in question divides.
    fn covers(&self, piece: &Matches) -> bool {
        match (self, piece) {
            (Matches::All, _) => true,
            (Matches::One(a), Matches::One(b)) => a == b,
            (Matches::Numbers(a), Matches::Numbers(b)) => !a.and(*b).is_empty(),
            (Matches::Parts(a, _), Matches::Parts(b, _)) => a == b,
            _ => false,
        }
    }
}

/// How the values of a type divide.
pub(super) enum Shape {
    /// By variant, or whole: the name and the types of the parts.
    Parts(Vec<(Str, Vec<Type>)>),
    Keys(Vec<Key>),
    Numbers,
    /// Without end, such as strings.
    Open,
}

/// Values that `pattern` matches and none of `rows` does, if there are any: one row of
/// patterns has one for each of the `types`.
pub(super) fn missing(
    rows: &[Vec<&Matches>],
    pattern: &[&Matches],
    types: &[Type],
    shape: &impl Fn(&Type) -> Shape,
) -> Option<Vec<Matches>> {
    const ALL: &Matches = &Matches::All;
    let Some((ty, types)) = types.split_first() else {
        return rows.is_empty().then(Vec::new);
    };
    let heads = || rows.iter().map(|row| row[0]).chain([pattern[0]]);
    if heads().all(|head| matches!(head, Matches::All)) {
        let rest: Vec<Vec<&Matches>> = rows.iter().map(|row| row[1..].to_vec()).collect();
        let mut found = missing(&rest, &pattern[1..], types, shape)?;
        found.insert(0, Matches::All);
        return Some(found);
    }
    // The values of the first type, divided so that each pattern matches all of a
    // piece or nothing of it.
    let whole = |piece| (piece, Vec::new());
    let pieces: Vec<(Matches, Vec<Type>)> = match shape(ty) {
        Shape::Parts(kinds) => kinds
            .into_iter()
            .map(|(name, types)| (Matches::Parts(name, Vec::new()), types))
            .collect(),
        Shape::Keys(keys) => keys.into_iter().map(|k| whole(Matches::One(k))).collect(),
        Shape::Numbers => {
            let mut pieces = vec![Interval::ALL];
            for head in heads() {
                let Matches::Numbers(x) = head else { continue };
                pieces = (pieces.iter())
                    .flat_map(|piece| {
                        let shared = Some(piece.and(*x)).filter(|p| !p.is_empty());
                        shared.into_iter().chain(piece.without(*x))
                    })
                    .collect();
            }
            pieces
                .into_iter()
                .map(|x| whole(Matches::Numbers(x)))
                .collect()
        }
        Shape::Open => {
            let mut keys: Vec<&Key> = Vec::new();
            for head in heads() {
                if let Matches::One(key) = head
                    && !keys.contains(&key)
                {
                    keys.push(key);
                }
            }
            // And any other value.
            let keys = keys.into_iter().map(|k| Matches::One(k.clone()));
            keys.chain([Matches::All]).map(whole).collect()
        }
    };
    for (piece, parts) in pieces {
        let taken_apart = |row: &[&'_ Matches]| -> Vec<Matches> {
            let own = match row[0] {
                Matches::Parts(_, own) => own.clone(),
                _ => vec![Matches::All; parts.len()],
            };
            own.into_iter()
                .chain(row[1..].iter().map(|m| (*m).clone()))
                .collect()
        };
        if !pattern[0].covers(&piece) {
            continue;
        }
        let inner: Vec<Vec<Matches>> = (rows.iter())
            .filter(|row| row[0].covers(&piece))
            .map(|row| taken_apart(row))
            .collect();
        let inner: Vec<Vec<&Matches>> = inner.iter().map(|row| row.iter().collect()).collect();
        let own = taken_apart(pattern);
        let all_types: Vec<Type> = parts.iter().chain(types).cloned().collect();
        let own: Vec<&Matches> = own.iter().collect();
        let Some(mut found) = missing(&inner, &own, &all_types, shape) else {
            continue;
        };
        let rest = found.split_off(parts.len());
        let first = match piece {
            Matches::Parts(name, _) => Matches::Parts(name, found),
            Matches::One(key) => Matches::One(key),
            Matches::Numbers(_) | Matches::All => ALL.clone(),
        };
        return Some(std::iter::once(first).chain(rest).collect());
    }
    None
}
