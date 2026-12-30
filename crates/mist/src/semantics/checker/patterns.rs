//! Patterns: `match` (SEMANTICS.md §10), and `let` with them (S34).

use rustc_hash::FxHashSet;

use super::coverage::{Interval, Key, Matches, Shape, missing};
use super::{Checker, a, quote_all, settled_by};
use crate::semantics::analysis::{Binding, BindingKind, Resolved};
use crate::semantics::constants::Constant;
use crate::semantics::types::Type;
use crate::source::Span;
use crate::syntax::ast::{
    Destructure, Expr, ExprKind, FieldPattern, MatchArm, MatchForm, Pattern, PatternKind,
    is_unnamed, member_path,
};
use crate::syntax::tokens::Str;
use crate::syntax::walk::{Node, walk};

/// How many of the values that a `match` leaves out an error names.
const MOST_MISSING: usize = 3;

/// What the arms so far match, whatever their conditions say.
struct Seen {
    /// The pattern that matches everything, as it is written.
    wildcard: Option<String>,
    keys: FxHashSet<Key>,
    /// The numbers that no arm matches yet.
    numbers: Vec<Interval>,
    /// Those that take a value apart.
    parts: Vec<Matches>,
}

impl Seen {
    fn has(&self, what: &Matches) -> bool {
        match what {
            Matches::All => self.wildcard.is_some(),
            Matches::One(key) => self.keys.contains(key),
            Matches::Numbers(x) => self.numbers.iter().all(|rest| rest.and(*x).is_empty()),
            Matches::Parts(..) => false,
        }
    }

    fn add(&mut self, what: Matches, text: String) {
        match what {
            Matches::All => self.wildcard = Some(text),
            Matches::One(key) => {
                self.keys.insert(key);
            }
            Matches::Numbers(x) => {
                let rest = self.numbers.iter().flat_map(|rest| rest.without(x));
                self.numbers = rest.collect();
            }
            Matches::Parts(..) => {}
        }
    }
}

/// Where a pattern stands.
#[derive(Default)]
struct Naming {
    /// Whether each name is one for a part, and not of a constant: in a `let` without an
    /// `else`.
    always: bool,
    /// Whether the value is what a reference refers to.
    is_lent: bool,
    /// Whether it is one of several, which can't name anything.
    is_one_of: bool,
    names: Vec<Str>,
}

impl<'a> Checker<'a> {
    pub(super) fn match_(
        &mut self,
        expr: &Expr,
        scrutinee: &'a Expr,
        arms: &'a [MatchArm],
        form: MatchForm,
        hint: Option<Type>,
    ) -> Type {
        let (mut matched, is_lent) = self.matched_value(scrutinee);
        let takes_apart = matches!(matched, Type::Struct(_));
        if !matched.is_lenient() && !matched.is_equatable() && !takes_apart {
            self.error(
                "S14",
                format!("cannot match on {}", a(&matched)),
                scrutinee.span,
            );
            matched = Type::Error;
        }

        let mut seen = Seen {
            wildcard: None,
            keys: FxHashSet::default(),
            numbers: vec![Interval::ALL],
            parts: Vec::new(),
        };
        let mut is_wrong = false;
        let mut types: Vec<(Type, Span)> = Vec::new();
        for (n, arm) in arms.iter().enumerate() {
            self.scopes.push(Default::default());
            let mut naming = Naming {
                is_lent,
                is_one_of: arm.patterns.len() > 1,
                ..Naming::default()
            };
            for pattern in &arm.patterns {
                // One of several is pointed to, and an arm that has only one.
                let span = if arm.patterns.len() > 1 {
                    pattern.span
                } else {
                    arm.span
                };
                let what = self.pattern(pattern, &matched, &mut naming);
                if form != MatchForm::Match && n == 1 {
                    break; // the `_` that stands for the `else`
                }
                if let Some(text) = &seen.wildcard {
                    let message =
                        format!("unreachable arm: an earlier '{text}' matches everything");
                    self.error("S14", message, span);
                    continue;
                }
                let Some(what) = what else {
                    is_wrong = true;
                    continue;
                };
                let is_new = if takes_apart {
                    self.left_out(&seen.parts, &what, &matched).is_some()
                } else {
                    !seen.has(&what)
                };
                if !is_new {
                    self.error(
                        "S14",
                        "unreachable arm: this pattern is already matched",
                        span,
                    );
                }
                // With a condition, it may not be taken.
                if arm.guard.is_none() {
                    if takes_apart {
                        seen.parts.push(what.clone());
                    }
                    let text = match &pattern.kind {
                        PatternKind::Name { name, .. } => written(name),
                        _ => "_".to_owned(),
                    };
                    seen.add(what, text);
                }
            }
            if let Some(guard) = &arm.guard {
                self.condition(guard);
            }
            self.hint = hint.clone().or_else(|| settled_by(&types));
            types.push((self.expr(&arm.body), arm.body.span));
            self.scopes.pop();
        }

        if form != MatchForm::Match {
            let covers_all = !is_wrong
                && !matched.is_lenient()
                && if takes_apart {
                    self.left_out(&seen.parts, &Matches::All, &matched)
                        .is_none()
                } else {
                    seen.wildcard.is_some() || self.missing_keys(&seen, &matched).is_empty()
                };
            if covers_all {
                let message = "this pattern matches every value, so there is nothing to test: \
                               write 'let' alone";
                self.error("D34", message, arms[0].patterns[0].span);
            }
            return self.joined_let(&types, form);
        }
        if seen.wildcard.is_none() && !matched.is_lenient() {
            let missing = if is_wrong {
                Vec::new() // it may be what the wrong one was for (S15)
            } else if !takes_apart {
                self.missing_keys(&seen, &matched)
            } else {
                self.missing_parts(seen.parts, &matched)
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

    /// The type of an `if let` or of a lap of a `while let`, given those of its two
    /// blocks.
    fn joined_let(&mut self, types: &[(Type, Span)], form: MatchForm) -> Type {
        let (what, (t, span)) = match form {
            MatchForm::IfLet(true) => return self.join(types, "'if' and 'else' branches"),
            MatchForm::IfLet(false) => ("an 'if' without 'else' must have type ()", &types[0]),
            _ => ("a loop body must have type ()", &types[0]),
        };
        self.expect_with("SEMANTICS.md §3.3", t, &Type::Unit, *span, || {
            format!("{what}, found {}", a(t))
        });
        Type::Unit
    }

    /// The type of a value that patterns are matched with, and whether it is what a
    /// reference refers to: one to a struct or an enum with values is looked through
    /// (S34).
    fn matched_value(&mut self, value: &'a Expr) -> (Type, bool) {
        let t = self.expr(value);
        match &t {
            Type::Ref { inner, .. } if matches!(**inner, Type::Struct(_)) => {
                ((**inner).clone(), true)
            }
            _ => (self.as_value(value, t), false),
        }
    }

    /// What the arms of a match on a plain value leave out.
    fn missing_keys(&self, seen: &Seen, matched: &Type) -> Vec<String> {
        match matched {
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
        }
    }

    /// The first few values of the type `matched` that none of `seen` matches.
    fn missing_parts(&self, mut seen: Vec<Matches>, matched: &Type) -> Vec<String> {
        let mut found = Vec::new();
        while found.len() < MOST_MISSING
            && let Some(left) = self.left_out(&seen, &Matches::All, matched)
        {
            found.push(self.shown_value(&left, matched));
            seen.push(left);
        }
        found
    }

    /// A value of the type `t` that `pattern` matches and none of `seen` does.
    fn left_out(&self, seen: &[Matches], pattern: &Matches, t: &Type) -> Option<Matches> {
        let rows: Vec<Vec<&Matches>> = seen.iter().map(|m| vec![m]).collect();
        let types = std::slice::from_ref(t);
        missing(&rows, &[pattern], types, &|t| self.shape(t))?.pop()
    }

    fn shape(&self, t: &Type) -> Shape {
        match t {
            Type::Number => Shape::Numbers,
            Type::Bool => Shape::Keys(vec![Key::Bool(true), Key::Bool(false)]),
            Type::Enum(name) => {
                let variants = self.result.enums[name].variants.keys();
                Shape::Keys(variants.map(|v| Key::Variant(v.clone())).collect())
            }
            Type::Struct(name) => {
                let info = &self.result.structs[name];
                let Some(variants) = &info.variants else {
                    return Shape::Parts(vec![(
                        "".into(),
                        info.fields.values().cloned().collect(),
                    )]);
                };
                let kinds = variants.keys().map(|v| (v.clone(), info.values_of(v)));
                Shape::Parts(kinds.collect())
            }
            _ => Shape::Open,
        }
    }

    /// What `value` stands for, as a pattern.
    fn shown_value(&self, value: &Matches, t: &Type) -> String {
        let (name, parts) = match (value, t) {
            (Matches::Parts(name, parts), Type::Struct(_)) => (name, parts),
            (Matches::One(key), t) => {
                return match key {
                    Key::Bool(b) => b.to_string(),
                    Key::Str(text) => format!("{text:?}"),
                    Key::Content(name) => format!("@{name}"),
                    Key::Variant(v) => format!("{t}::{v}"),
                };
            }
            _ => return "_".to_owned(),
        };
        let Type::Struct(own) = t else {
            unreachable!("only a struct has parts");
        };
        let info = &self.result.structs[own];
        let types = match info.variants {
            Some(_) => info.values_of(name),
            None => info.fields.values().cloned().collect(),
        };
        let texts = parts
            .iter()
            .zip(&types)
            .map(|(p, t)| self.shown_value(p, t));
        let own = self.result.declared_struct(own);
        if info.variants.is_none() && !own.starts_with('(') {
            let fields = info.fields.keys().zip(texts);
            let fields: Vec<String> = fields.map(|(f, text)| format!("{f}: {text}")).collect();
            return format!("{own} {{ {} }}", fields.join(", "));
        }
        let texts: Vec<String> = texts.collect();
        let values = if texts.is_empty() {
            String::new()
        } else {
            format!("({})", texts.join(", "))
        };
        match info.variants {
            Some(_) => format!("{own}::{name}{values}"),
            None => values,
        }
    }

    // `let` (S28, S34).

    /// `let (a, b) = value;`, and `let Option::Some(x) = value else { … };`.
    pub(super) fn destructure(&mut self, d: &'a Destructure) {
        let declared = d.ty.as_ref().map(|t| self.resolve_type(t, false));
        self.hint.clone_from(&declared);
        let (mut t, is_lent) = match &declared {
            Some(declared) => {
                let t = self.value(&d.value);
                self.expect("SEMANTICS.md §6", &t, declared, d.value.span);
                (declared.clone(), false)
            }
            None => self.matched_value(&d.value),
        };
        if t == Type::Null {
            t = Type::Error;
        }
        // The `else` sees none of the names.
        if let Some(otherwise) = &d.otherwise {
            let t = self.block(otherwise, false);
            if !t.is_lenient() {
                let message = "the 'else' of a 'let' can't go on after it: end it with 'return', \
                               'break', 'continue' or 'stop()'";
                self.error("D34", message, otherwise.span);
            }
        }
        let mut naming = Naming {
            always: d.otherwise.is_none(),
            is_lent,
            ..Naming::default()
        };
        let Some(what) = self.pattern(&d.pattern, &t, &mut naming) else {
            return;
        };
        if t.is_lenient() {
            return;
        }
        let left = self.left_out(&[what], &Matches::All, &t);
        match (left, &d.otherwise) {
            (Some(left), None) => {
                // Where a loop or a function names what it is given, there is no `else`.
                let is_named = matches!(&d.value.kind, ExprKind::Name(name) if is_unnamed(name));
                let hint = if is_named {
                    "name the value, and take it apart with 'if let' or 'match'"
                } else {
                    "add 'else { … }', which leaves"
                };
                let message = format!(
                    "this pattern doesn't match every value, such as {}: {hint}",
                    self.shown_value(&left, &t)
                );
                self.error("S34", message, d.pattern.span);
            }
            (None, Some(otherwise)) => {
                let message = "this pattern matches every value: leave out the 'else'";
                self.error("D34", message, otherwise.span);
            }
            _ => {}
        }
    }

    // Patterns.

    /// Check a pattern, and declare what it names. What it matches, unless it doesn't fit
    /// the value.
    fn pattern(
        &mut self,
        pattern: &'a Pattern,
        matched: &Type,
        naming: &mut Naming,
    ) -> Option<Matches> {
        let (t, what) = match &pattern.kind {
            PatternKind::Wildcard => return Some(Matches::All),
            PatternKind::Name { name, mutable } => {
                if let Some(bound) = self.name_pattern(pattern, name, *mutable, matched, naming) {
                    return bound;
                }
                let (t, value) = self.pattern_value(name, matched)?;
                (t, Matches::of(value))
            }
            PatternKind::Tuple(parts) => {
                return self.tuple_pattern(pattern, parts, matched, naming);
            }
            PatternKind::Struct {
                name,
                fields,
                is_open,
            } => return self.struct_pattern(pattern, (name, fields, *is_open), matched, naming),
            PatternKind::Literal(value) => {
                let (t, value) = self.pattern_value(value, matched)?;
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
                values,
            } => {
                if let Some(id) = self.member_constant(enumeration, variant) {
                    self.result.names.insert(pattern.id, Resolved::Binding(id));
                    if let Some(values) = values {
                        let path = member_path(enumeration, variant);
                        let message = format!("'{path}' is a constant: leave out the '(…)'");
                        self.error("D36", message, pattern.span);
                        self.name_wrong(values, naming);
                        return None;
                    }
                    let t = self.result.binding(id).ty.clone();
                    let value = self.constant_pattern(self.value_of(id).ok()?, pattern.span)?;
                    (t, Matches::of(value))
                } else {
                    let is_known = self.variant(enumeration, variant, pattern.span);
                    let holds = self.held_by(enumeration, variant).filter(|_| is_known);
                    if let Some(holds) = holds {
                        let variant = (enumeration, variant, holds);
                        let values = values.as_deref();
                        return self.values_pattern(pattern, variant, values, matched, naming);
                    }
                    if let Some(values) = values {
                        if is_known {
                            let path = member_path(enumeration, variant);
                            let message = format!("'{path}' holds no values: leave out the '(…)'");
                            self.error("S33", message, pattern.span);
                        }
                        self.name_wrong(values, naming);
                        return None;
                    }
                    if !is_known {
                        return None;
                    }
                    (
                        Type::Enum(enumeration.clone()),
                        Matches::One(Key::Variant(variant.clone())),
                    )
                }
            }
        };
        if !t.is_lenient() && !matched.is_lenient() && t != *matched {
            self.misfit(&a(&t), matched, pattern.span);
            return None;
        }
        Some(what)
    }

    fn misfit(&mut self, pattern: &str, matched: &Type, span: Span) {
        let message = format!(
            "this pattern is {pattern}, but the value matched is {}",
            a(matched)
        );
        self.error("S14", message, span);
    }

    /// Declares the names in patterns that don't fit, so that their uses aren't errors
    /// too (S15).
    fn name_wrong(&mut self, patterns: &'a [Pattern], naming: &mut Naming) {
        for pattern in patterns {
            self.pattern(pattern, &Type::Error, naming);
        }
    }

    /// Declares the name that `pattern` gives the value matched. `None` if it is that of a
    /// constant, or can only be.
    fn name_pattern(
        &mut self,
        pattern: &Pattern,
        name: &Expr,
        mutable: bool,
        matched: &Type,
        naming: &mut Naming,
    ) -> Option<Option<Matches>> {
        let ExprKind::Name(text) = &name.kind else {
            unreachable!("a name");
        };
        let is_constant = |id| self.result.binding(id).kind == BindingKind::Const;
        // One in capitals that isn't known is a mistake, not a name for everything.
        let is_upper = text.contains("::") || text.starts_with(char::is_uppercase);
        let is_known = is_upper || self.lookup(text).is_some_and(is_constant);
        if !naming.always && !mutable && is_known {
            return None;
        }
        if naming.is_one_of {
            let message = format!(
                "'{text}' can't name what is matched next to a '|': give it an arm of its own, or \
                 write '_'"
            );
            self.error("S34", message, pattern.span);
        }
        if naming.names.contains(text) {
            self.error("S28", format!("'{text}' names two parts"), pattern.span);
        }
        naming.names.push(text.clone());
        let mut ty = matched.clone();
        if naming.is_lent && !ty.is_copy() {
            let message = format!(
                "'{text}' would take {} out of a reference; match 'copy(…)' of it instead",
                a(&ty)
            );
            self.error("S12", message, pattern.span);
            ty = Type::Error;
        }
        if ty == Type::Never {
            ty = Type::Error;
        }
        self.declare(
            pattern.id,
            Binding {
                name: text.clone(),
                ty,
                kind: BindingKind::Let,
                mutable,
                declared_without_value: false,
                node: pattern.id,
                span: pattern.span,
            },
        );
        Some(Some(Matches::All))
    }

    /// `(p, q)` (S28).
    fn tuple_pattern(
        &mut self,
        pattern: &Pattern,
        parts: &'a [Pattern],
        matched: &Type,
        naming: &mut Naming,
    ) -> Option<Matches> {
        let types = self.parts_of(matched);
        let problem = match &types {
            Some(types) if types.len() == parts.len() => None,
            Some(types) => Some(format!(
                "{} has {} parts, but {} are named",
                a(matched),
                types.len(),
                parts.len()
            )),
            None => Some(format!(
                "expected a tuple of {} parts, found {}",
                parts.len(),
                a(matched)
            )),
        };
        if let Some(problem) = problem {
            if !matched.is_lenient() {
                self.error("S28", problem, pattern.span);
            }
            self.name_wrong(parts, naming);
            return None;
        }
        let types = types.expect("a tuple");
        self.parts_pattern("".into(), parts.iter().zip(types), naming)
    }

    /// Each of `parts` with the type of what it matches.
    fn parts_pattern(
        &mut self,
        name: Str,
        parts: impl Iterator<Item = (&'a Pattern, Type)>,
        naming: &mut Naming,
    ) -> Option<Matches> {
        let parts: Vec<Option<Matches>> = parts
            .map(|(pattern, t)| self.pattern(pattern, &t, naming))
            .collect();
        let parts: Option<Vec<Matches>> = parts.into_iter().collect();
        Some(Matches::Parts(name, parts?))
    }

    /// `Shape::Circle(p)`, of an enum whose variants hold values: this one `holds` some
    /// number of them (S33).
    fn values_pattern(
        &mut self,
        pattern: &Pattern,
        (enumeration, variant, holds): (&Str, &Str, usize),
        values: Option<&'a [Pattern]>,
        matched: &Type,
        naming: &mut Naming,
    ) -> Option<Matches> {
        let own = match matched {
            Type::Struct(own) if self.result.declared_struct(own) == enumeration => Some(own),
            _ => None,
        };
        let given = values.unwrap_or_default();
        let path = member_path(enumeration, variant);
        if own.is_none() && !matched.is_lenient() {
            self.misfit(
                &a(&Type::Struct(enumeration.clone())),
                matched,
                pattern.span,
            );
        } else if values.is_some() && holds == 0 {
            let message = format!("'{path}' holds no values: leave out the '(…)'");
            self.error("S33", message, pattern.span);
        } else if values.is_none() && holds > 0 {
            let blanks = vec!["_"; holds].join(", ");
            let message = format!("'{path}' holds {holds} value(s): write '{path}({blanks})'");
            self.error("S33", message, pattern.span);
        } else if given.len() != holds {
            let message = format!(
                "'{path}' holds {holds} value(s), but {} are named",
                given.len()
            );
            self.error("S33", message, pattern.span);
        } else if let Some(own) = own {
            let types = self.result.structs[own].values_of(variant);
            return self.parts_pattern(variant.clone(), given.iter().zip(types), naming);
        }
        self.name_wrong(given, naming);
        None
    }

    /// `Point { x, y: p, .. }` (S34).
    fn struct_pattern(
        &mut self,
        pattern: &Pattern,
        (name, fields, is_open): (&Str, &'a [FieldPattern], bool),
        matched: &Type,
        naming: &mut Naming,
    ) -> Option<Matches> {
        let is_struct = (self.result.structs.get(name)).is_some_and(|s| s.variants.is_none())
            || (self.generic.structs.get(name)).is_some_and(|(_, s)| s.variants.is_empty());
        let own = match matched {
            Type::Struct(own) if self.result.declared_struct(own) == name => Some(own.clone()),
            _ => None,
        };
        let mut is_wrong = true;
        if !is_struct || self.is_hidden_type(name) {
            let message = format!("unknown struct '{name}'");
            self.error_about(name, "S34", message, pattern.span);
        } else if let Some(collection) = self.is_opaque(matched) {
            self.error(collection.rule(), collection.reached(), pattern.span);
        } else if own.is_none() && !matched.is_lenient() {
            self.misfit(&a(&Type::Struct(name.clone())), matched, pattern.span);
        } else {
            is_wrong = own.is_none();
        }
        let declared = match own.filter(|_| !is_wrong) {
            Some(own) => self.result.structs[&own].fields.clone(),
            None => {
                for f in fields {
                    self.pattern(&f.pattern, &Type::Error, naming);
                }
                return None;
            }
        };
        let mut parts: Vec<Option<Matches>> = vec![None; declared.len()];
        for f in fields {
            let at = declared.get_index_of(&f.name);
            let problem = match at {
                None => Some(format!("struct '{name}' has no field '{}'", f.name)),
                Some(at) if parts[at].is_some() => {
                    Some(format!("field '{}' is named twice", f.name))
                }
                Some(_) => None,
            };
            if let Some(problem) = problem {
                self.error("S34", problem, f.span);
                self.pattern(&f.pattern, &Type::Error, naming);
                is_wrong = true;
                continue;
            }
            let at = at.expect("a field");
            let what = self.pattern(&f.pattern, &declared[at], naming);
            is_wrong |= what.is_none();
            parts[at] = Some(what.unwrap_or(Matches::All));
        }
        let missing = declared.keys().zip(&parts).filter(|(_, p)| p.is_none());
        let missing: Vec<&Str> = missing.map(|(name, _)| name).collect();
        if !missing.is_empty() && !is_open && !is_wrong {
            let message = format!(
                "missing field(s) {} of '{name}': name them, or end with '..'",
                quote_all(&missing)
            );
            self.error("S34", message, pattern.span);
        }
        let parts = parts.into_iter().map(|p| p.unwrap_or(Matches::All));
        (!is_wrong).then(|| Matches::Parts("".into(), parts.collect()))
    }

    /// The number at an end of a range.
    fn range_end(&mut self, value: &'a Expr) -> Option<f64> {
        let (t, known) = self.pattern_value(value, &Type::Number)?;
        if let Constant::Number(n) = known {
            return Some(n.to_f64());
        }
        self.expect_with("D14", &t, &Type::Number, value.span, || {
            format!("a range pattern goes between numbers, found {}", a(&t))
        });
        None
    }

    /// The value of a constant that is a pattern.
    fn constant_pattern(&mut self, value: Constant, span: Span) -> Option<Constant> {
        if value.has_parts() {
            let message = "a constant with parts isn't a pattern: name its parts instead";
            self.error("D14", message, span);
            return None;
        }
        Some(value)
    }

    /// The enum that `name` is a variant of: that of the value `matched`, or else one of
    /// this file.
    fn matched_variant(&self, name: &str, matched: &Type) -> Option<String> {
        if let Type::Enum(own) = matched
            && self.result.enums[own].variants.contains_key(name)
        {
            return Some(own.to_string());
        }
        self.variant_owner(name).map(str::to_owned)
    }

    /// A literal or a constant in a pattern.
    fn pattern_value(&mut self, value: &'a Expr, matched: &Type) -> Option<(Type, Constant)> {
        if let ExprKind::Name(name) = &value.kind {
            let constant = |id| self.result.binding(id).kind == BindingKind::Const;
            if !self.lookup(name).is_some_and(constant) {
                let message = match self.matched_variant(name, matched) {
                    Some(owner) => {
                        format!("'{name}' is a variant of '{owner}': write '{owner}::{name}'")
                    }
                    None => format!(
                        "'{name}' is not a pattern: use a literal, a constant, an enum \
                         variant such as '{name}::Variant', or '_'"
                    ),
                };
                self.error("D14", message, value.span);
                return None;
            }
        }
        let t = self.expr(value);
        let known = self.known(value).ok()?;
        Some((t, self.constant_pattern(known, value.span)?))
    }
}

/// A name, as a pattern has it.
fn written(name: &Expr) -> String {
    match &name.kind {
        ExprKind::Name(name) => name.to_string(),
        _ => "_".to_owned(),
    }
}

/// The nodes of a pattern that may name a part of the value.
pub(in crate::semantics) fn names_in(pattern: &Pattern) -> impl Iterator<Item = &Pattern> {
    walk(Node::Pattern(pattern)).filter_map(|node| match node {
        Node::Pattern(p) if matches!(p.kind, PatternKind::Name { .. }) => Some(p),
        _ => None,
    })
}
