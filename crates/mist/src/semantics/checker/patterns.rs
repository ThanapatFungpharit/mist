//! `match` (SEMANTICS.md §10).

use rustc_hash::FxHashSet;

use super::{Checker, a};
use crate::numbers::Number;
use crate::semantics::analysis::BindingKind;
use crate::semantics::constants::Constant;
use crate::semantics::types::Type;
use crate::source::Span;
use crate::syntax::ast::{Expr, ExprKind, MatchArm, Pattern, PatternKind};
use crate::syntax::tokens::Str;

/// What a pattern matches.
#[derive(PartialEq, Eq, Hash)]
enum Key {
    Wildcard,
    Number(Number),
    Bool(bool),
    Str(Str),
    Content(Str),
    Variant(Str),
}

impl Key {
    fn of(value: Constant) -> Key {
        match value {
            Constant::Number(n) => Key::Number(n),
            Constant::Bool(b) => Key::Bool(b),
            Constant::Str(text) => Key::Str(text),
            Constant::Content(name) => Key::Content(name),
            Constant::Variant { variant, .. } => Key::Variant(variant),
        }
    }
}

impl<'a> Checker<'a> {
    pub(super) fn match_(
        &mut self,
        expr: &Expr,
        scrutinee: &'a Expr,
        arms: &'a [MatchArm],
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

        let mut seen: FxHashSet<Key> = FxHashSet::default();
        let mut types: Vec<(Type, Span)> = Vec::new();
        for arm in arms {
            if seen.contains(&Key::Wildcard) {
                self.error(
                    "S14",
                    "unreachable arm: an earlier '_' matches everything",
                    arm.span,
                );
            }
            if let Some(key) = self.pattern(&arm.pattern, &matched) {
                let wildcard = key == Key::Wildcard;
                if !seen.insert(key) && !wildcard {
                    self.error(
                        "S14",
                        "unreachable arm: this pattern is already matched",
                        arm.span,
                    );
                }
            }
            types.push((self.expr(&arm.body), arm.body.span));
        }

        if !seen.contains(&Key::Wildcard) && !matched.is_lenient() {
            let missing: Vec<String> = match &matched {
                Type::Enum(name) => self.result.enums[name]
                    .variants
                    .iter()
                    .filter(|v| !seen.contains(&Key::Variant((*v).clone())))
                    .map(|v| format!("{name}::{v}"))
                    .collect(),
                Type::Bool => [true, false]
                    .into_iter()
                    .filter(|&v| !seen.contains(&Key::Bool(v)))
                    .map(|v| v.to_string())
                    .collect(),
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
    fn pattern(&mut self, pattern: &'a Pattern, matched: &Type) -> Option<Key> {
        let (t, key) = match &pattern.kind {
            PatternKind::Wildcard => return Some(Key::Wildcard),
            PatternKind::Literal(value) => {
                if let ExprKind::Name(name) = &value.kind {
                    let constant = |id| self.result.binding(id).kind == BindingKind::Const;
                    if !self.lookup(name).is_some_and(constant) {
                        self.error(
                            "D14",
                            format!(
                                "'{name}' is not a pattern: use a literal, a constant, an enum \
                                 variant such as '{name}::Variant', or '_'"
                            ),
                            pattern.span,
                        );
                        return None;
                    }
                }
                let t = self.expr(value);
                (t, Key::of(self.known(value).ok()?))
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
                    Key::Variant(variant.clone()),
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
        Some(key)
    }
}
