//! `match` (SEMANTICS.md §10).

use rustc_hash::FxHashSet;

use super::{Checker, a};
use crate::semantics::analysis::BindingKind;
use crate::semantics::constants::Constant;
use crate::semantics::types::Type;
use crate::source::Span;
use crate::syntax::ast::{Expr, ExprKind, MatchArm, Pattern, PatternKind};
use crate::syntax::tokens::Str;

/// A value that isn't a number.
#[derive(PartialEq, Eq, Hash)]
enum Key {
    Bool(bool),
    Str(Str),
    Content(Str),
    Variant(Str),
}

/// Numbers from `lo` to `hi`, each of which it may include.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Interval {
    lo: (f64, bool),
    hi: (f64, bool),
}

impl Interval {
    const ALL: Interval = Interval {
        lo: (f64::NEG_INFINITY, false),
        hi: (f64::INFINITY, false),
    };

    fn is_empty(self) -> bool {
        self.lo.0 > self.hi.0 || (self.lo.0 >= self.hi.0 && !(self.lo.1 && self.hi.1))
    }

    fn and(self, other: Interval) -> Interval {
        let (a, b) = (self, other);
        let is_later = b.lo.0 > a.lo.0 || (b.lo.0 >= a.lo.0 && !b.lo.1);
        let is_earlier = b.hi.0 < a.hi.0 || (b.hi.0 <= a.hi.0 && !b.hi.1);
        Interval {
            lo: if is_later { b.lo } else { a.lo },
            hi: if is_earlier { b.hi } else { a.hi },
        }
    }

    /// What is left of it without `other`: before and after.
    fn without(self, other: Interval) -> impl Iterator<Item = Interval> {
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

/// What the arms so far match, whatever their conditions say.
struct Seen {
    wildcard: bool,
    keys: FxHashSet<Key>,
    /// The numbers that no arm matches yet.
    numbers: Vec<Interval>,
}

/// What a pattern matches: one value, or some numbers.
enum Matches {
    All,
    One(Key),
    Numbers(Interval),
}

impl Seen {
    fn has(&self, what: &Matches) -> bool {
        match what {
            Matches::All => self.wildcard,
            Matches::One(key) => self.keys.contains(key),
            Matches::Numbers(x) => self.numbers.iter().all(|rest| rest.and(*x).is_empty()),
        }
    }

    fn add(&mut self, what: Matches) {
        match what {
            Matches::All => self.wildcard = true,
            Matches::One(key) => {
                self.keys.insert(key);
            }
            Matches::Numbers(x) => {
                let rest = self.numbers.iter().flat_map(|rest| rest.without(x));
                self.numbers = rest.collect();
            }
        }
    }
}

impl Matches {
    fn of(value: Constant) -> Matches {
        Matches::One(match value {
            Constant::Number(n) => {
                let end = (n.to_f64(), true);
                return Matches::Numbers(Interval { lo: end, hi: end });
            }
            Constant::Bool(b) => Key::Bool(b),
            Constant::Str(text) => Key::Str(text),
            Constant::Content(name) => Key::Content(name),
            Constant::Variant { variant, .. } => Key::Variant(variant),
        })
    }
}

impl<'a> Checker<'a> {
    pub(super) fn match_(
        &mut self,
        expr: &Expr,
        scrutinee: &'a Expr,
        arms: &'a [MatchArm],
        hint: Option<Type>,
    ) -> Type {
        let mut matched = self.value(scrutinee);
        if !matched.is_lenient() && !matched.is_equatable() {
            self.error(
                "S14",
                format!("cannot match on {}", a(&matched)),
                scrutinee.span,
            );
            matched = Type::Error;
        }

        let mut seen = Seen {
            wildcard: false,
            keys: FxHashSet::default(),
            numbers: vec![Interval::ALL],
        };
        let mut types: Vec<(Type, Span)> = Vec::new();
        for arm in arms {
            for pattern in &arm.patterns {
                // One of several is pointed to, and an arm that has only one.
                let span = if arm.patterns.len() > 1 {
                    pattern.span
                } else {
                    arm.span
                };
                let what = self.pattern(pattern, &matched);
                if seen.wildcard {
                    self.error(
                        "S14",
                        "unreachable arm: an earlier '_' matches everything",
                        span,
                    );
                } else if let Some(what) = what {
                    if seen.has(&what) {
                        self.error(
                            "S14",
                            "unreachable arm: this pattern is already matched",
                            span,
                        );
                    }
                    // With a condition, it may not be taken.
                    if arm.guard.is_none() {
                        seen.add(what);
                    }
                }
            }
            if let Some(guard) = &arm.guard {
                self.condition(guard);
            }
            self.hint.clone_from(&hint);
            types.push((self.expr(&arm.body), arm.body.span));
        }

        if !seen.wildcard && !matched.is_lenient() {
            let missing: Vec<String> = match &matched {
                Type::Enum(name) => self.result.enums[name]
                    .variants
                    .keys()
                    .filter(|v| !seen.keys.contains(&Key::Variant((*v).clone())))
                    .map(|v| format!("{name}::{v}"))
                    .collect(),
                Type::Bool => [true, false]
                    .into_iter()
                    .filter(|&v| !seen.keys.contains(&Key::Bool(v)))
                    .map(|v| v.to_string())
                    .collect(),
                Type::Number if seen.numbers.is_empty() => Vec::new(),
                _ => vec!["_".to_owned()],
            };
            if !missing.is_empty() {
                self.error(
                    "S14",
                    format!("'match' is not exhaustive: missing {}", missing.join(", ")),
                    expr.span,
                );
            }
        }
        if arms.is_empty() {
            let empty = matches!(&matched, Type::Enum(name)
                if self.result.enums[name].variants.is_empty());
            return if empty { Type::Never } else { Type::Unit };
        }
        self.join(&types, "'match' arms")
    }

    /// Check a pattern. What it matches, unless it doesn't fit the value.
    fn pattern(&mut self, pattern: &'a Pattern, matched: &Type) -> Option<Matches> {
        let (t, what) = match &pattern.kind {
            PatternKind::Wildcard => return Some(Matches::All),
            PatternKind::Literal(value) => {
                let (t, value) = self.pattern_value(value)?;
                (t, Matches::of(value))
            }
            PatternKind::Range {
                start,
                end,
                inclusive,
            } => {
                let start = start.as_ref().map(|x| self.range_end(x));
                let end = end.as_ref().map(|x| self.range_end(x));
                let lo = start.map_or(Some((f64::NEG_INFINITY, false)), |x| Some((x?, true)));
                let hi = end.map_or(Some((f64::INFINITY, false)), |x| Some((x?, *inclusive)));
                let numbers = Interval { lo: lo?, hi: hi? };
                if numbers.is_empty() {
                    self.error("D14", "this range has no numbers in it", pattern.span);
                    return None;
                }
                (Type::Number, Matches::Numbers(numbers))
            }
            PatternKind::Variant {
                enumeration,
                variant,
            } => {
                if !self.variant(enumeration, variant, pattern.span) {
                    return None;
                }
                (
                    Type::Enum(enumeration.clone()),
                    Matches::One(Key::Variant(variant.clone())),
                )
            }
        };
        if !t.is_lenient() && !matched.is_lenient() && t != *matched {
            self.error(
                "S14",
                format!(
                    "this pattern is {}, but the value matched is {}",
                    a(&t),
                    a(matched)
                ),
                pattern.span,
            );
            return None;
        }
        Some(what)
    }

    /// The number at an end of a range.
    fn range_end(&mut self, value: &'a Expr) -> Option<f64> {
        let (t, known) = self.pattern_value(value)?;
        if let Constant::Number(n) = known {
            return Some(n.to_f64());
        }
        self.expect_with("D14", &t, &Type::Number, value.span, || {
            format!("a range pattern goes between numbers, found {}", a(&t))
        });
        None
    }

    /// A literal or a constant in a pattern.
    fn pattern_value(&mut self, value: &'a Expr) -> Option<(Type, Constant)> {
        if let ExprKind::Name(name) = &value.kind {
            let constant = |id| self.result.binding(id).kind == BindingKind::Const;
            if !self.lookup(name).is_some_and(constant) {
                self.error(
                    "D14",
                    format!(
                        "'{name}' is not a pattern: use a literal, a constant, an enum \
                         variant such as '{name}::Variant', or '_'"
                    ),
                    value.span,
                );
                return None;
            }
        }
        let t = self.expr(value);
        Some((t, self.known(value).ok()?))
    }
}
