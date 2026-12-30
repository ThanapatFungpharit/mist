//! Expressions (SEMANTICS.md §3).

use indexmap::IndexSet;

use super::calls::Site;
use super::collections::Collection;
use super::constants::NO_RESULT;
use super::{Around, Checker, Gives, a, quote_all, settled_by};
use crate::numbers::short_text;
use crate::semantics::analysis::{
    Binding, BindingId, BindingKind, Resolved, StructInfo, TypeArgument,
};
use crate::semantics::catalog::{CONSTANTS, is_world_constant, property, renamed};
use crate::semantics::constants::{Constant, Unknown, id_count, id_of, index_of};
use crate::semantics::types::Type;
use crate::source::Span;
use crate::syntax::ast::{
    BinaryOp, Block, Expr, ExprKind, FieldInit, For, If, ItemKind, Label, NEGATE, NEXT, NOTHING,
    PatternKind, StmtKind, TopLevel, UnaryOp, member_path, operator_function, unary_function,
};
use crate::syntax::parser::{
    MAP, MATH, MATH_CONSTANTS, MATH_MODULE, MAX_EXPRESSION_DEPTH, NUMBER_CONSTANTS, OPTION, RANGE,
    VEC,
};
use crate::syntax::tokens::Str;
use crate::syntax::walk::{Node, walk};

impl<'a> Checker<'a> {
    /// Check an expression used as a value: references aren't values (S11).
    pub(super) fn value(&mut self, expr: &'a Expr) -> Type {
        let t = self.expr(expr);
        self.as_value(expr, t)
    }

    /// `expr`, already checked to be of type `t`, used as a value.
    pub(super) fn as_value(&mut self, expr: &Expr, t: Type) -> Type {
        if matches!(t, Type::Ref { .. }) {
            self.loose_reference(expr, &t);
            return Type::Error;
        }
        if matches!(t, Type::Closure(_)) {
            let message = "which function is called is known when the program is compiled: a \
                           function can only be called, kept with 'let', or given to another \
                           function";
            self.error("S32", message, expr.span);
            return Type::Error;
        }
        if t == Type::Canvas {
            let message = "a Canvas is there only while its 'draw' block runs: it can be drawn on, \
                           or given to a function that takes a Canvas, but not kept";
            self.error("W12", message, expr.span);
            return Type::Error;
        }
        t
    }

    /// Check a function's result: a value, except that a reference is not
    /// reported again when the return type was already rejected for being
    /// one.
    pub(super) fn returned(&mut self, expr: &'a Expr) -> Type {
        let returns = self.ctx.function.as_ref().map(|f| &f.returns);
        if let Some(Type::Closure(result)) = returns {
            let result = result.clone();
            return self.returned_function(expr, result);
        }
        if !self.ctx.ref_return {
            return self.value(expr);
        }
        match self.expr(expr) {
            Type::Ref { .. } => Type::Error,
            t => t,
        }
    }

    /// Whether what is checked is in a function declared inside another (D41).
    fn is_inner(&self) -> bool {
        let Some(function) = &self.ctx.function else {
            return false;
        };
        let name = self.result.declared_function(&function.name);
        let mut nested = self.program.files[self.file].nested.iter();
        nested.any(|n| n.full == *name)
    }

    /// The binding a name used as a value refers to.
    pub(super) fn resolve_value(&mut self, expr: &Expr, name: &Str) -> Option<BindingId> {
        if let Some(id) = self.lookup(name) {
            self.result.names.insert(expr.id, Resolved::Binding(id));
            self.capture(id, false);
            return Some(id);
        }
        let is_declared =
            self.result.signature(name).is_some() || self.generic.functions.contains_key(name);
        let is_function = is_declared && !self.is_hidden_function(name);
        let message = if is_function {
            only_called(name)
        } else if let Some(t) = self.ctx.ended.get(name) {
            let why = match t {
                Type::Canvas => "it is drawn on only inside its 'draw' block",
                _ => "a unit is bound only inside its 'ubind' block",
            };
            format!("'{name}' is out of scope: {why}")
        } else {
            let around = if self.is_inner() {
                "; a function in another sees nothing of the variables around it".to_owned()
            } else {
                self.outside(name).unwrap_or_default()
            };
            match name.rsplit_once("::") {
                Some((MATH_MODULE, own)) => {
                    let hint = constant_hint(own, &MATH_CONSTANTS);
                    format!("'{MATH}' has no constant '{own}': {hint}")
                }
                _ => format!("unknown name '{name}'{around}"),
            }
        };
        self.error_about(name, "SEMANTICS.md §1.2", message, expr.span);
        None
    }

    /// What `name`, which means nothing here, is elsewhere: a variable of the program,
    /// which functions don't see (S2), or a variant without its enum (GRAMMAR.md D12).
    fn outside(&self, name: &Str) -> Option<String> {
        if self.ctx.function.is_some()
            && self.file == 0
            && let Some(mutable) = self.program_variable(name)
        {
            let give = "; a function doesn't see the program's variables: give it";
            return Some(match mutable {
                true => format!("{give} '{name}' as an argument, or '&mut {name}' to change it"),
                false => format!("{give} '{name}' as an argument, or make it a 'const'"),
            });
        }
        let owner = self.variant_owner(name)?;
        Some(is_variant(name, owner))
    }

    /// Whether the variable `name` of the program itself is mutable, if there is one.
    fn program_variable(&self, name: &Str) -> Option<bool> {
        self.program.body.iter().find_map(|node| {
            let TopLevel::Stmt(stmt) = node else {
                return None;
            };
            match &stmt.kind {
                StmtKind::Let(l) => (l.name == *name).then_some(l.mutable),
                StmtKind::Destructure(d) => walk(Node::Pattern(&d.pattern)).find_map(|node| {
                    let Node::Pattern(pattern) = node else {
                        return None;
                    };
                    match &pattern.kind {
                        PatternKind::Name { name: own, mutable } => match &own.kind {
                            ExprKind::Name(own) => (own == name).then_some(*mutable),
                            _ => None,
                        },
                        _ => None,
                    }
                }),
                _ => None,
            }
        })
    }

    /// The enum of this file that has the variant `name`.
    pub(super) fn variant_owner(&self, name: &str) -> Option<&'a str> {
        let own = self
            .program
            .items()
            .filter(|item| item.span.file as usize == self.file);
        own.filter_map(|item| match &item.kind {
            ItemKind::Enum(e) => Some(e),
            _ => None,
        })
        .find(|e| e.variants.iter().any(|v| *v.name == *name))
        .map(|e| e.name.rsplit("::").next().unwrap_or(&e.name))
    }

    /// Whether `name` is that of nothing at all.
    pub(super) fn is_unknown(&self, name: &Str) -> bool {
        self.lookup(name).is_none()
            && self.result.signature(name).is_none()
            && !self.generic.functions.contains_key(name)
            && !self.ctx.ended.contains_key(name)
    }

    /// Check an expression used as a value of the type `expected`, which the
    /// types it leaves out may come from. Whether it has that type is still for
    /// the caller to check.
    pub(super) fn value_for(&mut self, expr: &'a Expr, expected: &Type) -> Type {
        self.hint = Some(expected.clone());
        self.value(expr)
    }

    pub(super) fn expr(&mut self, expr: &'a Expr) -> Type {
        let hint = self.hint.take();
        let t = self.expr_type(expr, hint);
        self.record(expr.id, t)
    }

    fn expr_type(&mut self, expr: &'a Expr, hint: Option<Type>) -> Type {
        match &expr.kind {
            ExprKind::Number(_) => Type::Number,
            ExprKind::Named { name, value } => {
                let message = format!(
                    "'{name}:' names a parameter, which only a function that the program declares \
                     has: give the values in order"
                );
                self.error("S40", message, expr.span);
                self.check_all(std::slice::from_ref(value));
                Type::Error
            }
            ExprKind::Str(_) => Type::Str,
            ExprKind::Bool(_) => Type::Bool,
            ExprKind::Null => Type::Null,
            ExprKind::Unit => Type::Unit,
            ExprKind::Constant(name) => self.constant(name, expr.span),
            ExprKind::Name(name) => match self.resolve_value(expr, name) {
                Some(id) => self.result.binding(id).ty.clone(),
                None => Type::Error,
            },
            ExprKind::Variant {
                enumeration,
                variant,
            } => {
                if let Some(id) = self.member_constant(enumeration, variant) {
                    self.result.names.insert(expr.id, Resolved::Binding(id));
                    self.capture(id, false);
                    self.result.binding(id).ty.clone()
                } else if let Some(holds) = self.held_by(enumeration, variant) {
                    let made = (enumeration, None, variant, holds);
                    self.values(expr, made, None, hint)
                } else if self.variant(enumeration, variant, expr.span) {
                    Type::Enum(enumeration.clone())
                } else {
                    Type::Error
                }
            }
            ExprKind::Struct { name, fields, base } => {
                self.struct_literal(expr, name, (fields, base.as_deref()), hint)
            }
            ExprKind::Path(path) => {
                if let Some(t) = self.variant_path(expr, path, None, hint) {
                    return t;
                }
                self.error("S29", only_called(&path.name), expr.span);
                Type::Error
            }
            ExprKind::Tuple(parts) => self.tuple(parts, hint),
            ExprKind::Array(elements) => {
                let expected = element_of(hint);
                let mut types = Vec::new();
                for e in elements {
                    self.hint = expected.clone().or_else(|| settled_by(&types));
                    types.push((self.value(e), e.span));
                }
                let element = self.join(&types, "array elements");
                if element == Type::Error {
                    return element;
                }
                self.array_of(element_type(element), elements.len() as u64, expr.span)
            }
            ExprKind::Format(_) => {
                let message = "an f-string can only be printed, as in 'print(f\"…\")': the \
                               processor can't keep a text that it puts together";
                self.error("S36", message, expr.span);
                self.printed(expr);
                Type::Error
            }
            ExprKind::ArrayRepeat { value, count } => {
                self.hint = element_of(hint);
                let t = self.value(value);
                let size = match &count.kind {
                    ExprKind::Name(name) if self.lookup(name).is_none() => {
                        self.values_of(name, count.span)
                    }
                    _ => None,
                };
                let size = size.unwrap_or_else(|| {
                    self.value(count);
                    self.length(self.known(count), count.span)
                });
                match size {
                    Some(size) => self.array_of(element_type(t), size, expr.span),
                    None => Type::Error,
                }
            }
            ExprKind::Unary { op, operand } => self.unary(expr, *op, operand),
            ExprKind::Binary { .. } => self.binary(expr),
            ExprKind::Call { callee, args } if !matches!(callee.kind, ExprKind::Field { .. }) => {
                self.hint = hint;
                self.call(expr, callee, args)
            }
            ExprKind::Call { .. } | ExprKind::Field { .. } | ExprKind::Index { .. } => {
                self.postfix(expr)
            }
            ExprKind::Slice {
                target,
                ends,
                is_inclusive,
            } => self.slice(expr, target, ends, *is_inclusive),
            ExprKind::Closure(c) => self.loose_closure(expr, c),
            ExprKind::Block(b) => {
                self.hint = hint;
                self.block(b, false)
            }
            ExprKind::If(i) => self.if_(i, hint),
            ExprKind::Bind(b) => self.bind_unit(expr, b),
            ExprKind::Draw(d) => self.draw(expr, d),
            ExprKind::While {
                label,
                condition,
                body,
            } => {
                self.condition(condition);
                self.loop_body(expr, label.as_ref(), None, (body, None));
                Type::Unit
            }
            ExprKind::Loop { label, body } => {
                let gives = Some((hint, Vec::new()));
                let given = self.loop_body(expr, label.as_ref(), gives, (body, None));
                // Without a `break` it never ends.
                match &given[..] {
                    [] => Type::Never,
                    [(t, _)] => t.clone(),
                    given => self.join(given, "the values of a 'loop'"),
                }
            }
            ExprKind::Repeat {
                label,
                body,
                condition,
            } => {
                self.loop_body(expr, label.as_ref(), None, (body, Some(condition)));
                Type::Unit
            }
            ExprKind::For(node) => self.for_(expr, node),
            ExprKind::Match {
                scrutinee,
                arms,
                form,
            } => self.match_(expr, scrutinee, arms, *form, hint),
        }
    }

    fn constant(&mut self, name: &Str, span: Span) -> Type {
        if let Some(t) = CONSTANTS.get(&**name) {
            if is_world_constant(name) && !self.result.world {
                self.only_world(&format!("@{name}"), span);
            }
            return t.clone();
        }
        let message = if property(name).is_some() {
            format!("'@{name}' is a property: it can only be sensed, as in 'b.sensor(@{name})'")
        } else {
            // `-` is a part of the names of content, so `@links-1` is one name (D4).
            let is_number = |at: &usize| CONSTANTS.get(&name[..*at]) == Some(&Type::Number);
            let dashes = name.rmatch_indices('-').map(|(at, _)| at);
            let hint = dashes.filter(|&at| at + 1 < name.len()).find(is_number);
            let hint = hint.map_or_else(String::new, |at| {
                let (left, right) = (&name[..at], &name[at + 1..]);
                format!("; to subtract, put a space before the '-': '@{left} - {right}'")
            });
            let now = renamed(&format!("@{name}"), None);
            format!("unknown constant '@{name}'{hint}{now}")
        };
        self.error("S4", message, span);
        Type::Error
    }

    /// Report a variant that doesn't exist. Whether it does.
    pub(super) fn variant(&mut self, enumeration: &Str, variant: &Str, span: Span) -> bool {
        if self.is_not_imported(enumeration, span) {
            return false;
        }
        let path = member_path(enumeration, variant);
        let unknown = || format!("unknown enum '{enumeration}'{}", renamed(enumeration, None));
        let message = match self.result.enums.get(enumeration) {
            _ if self.is_hidden_type(enumeration) => unknown(),
            Some(info) if info.variants.contains_key(variant) => return true,
            _ if !self.versions(enumeration, None, variant).is_empty() => only_called(&path),
            None if self.result.structs.contains_key(enumeration) => {
                format!(
                    "'{enumeration}' is a struct, which has no variants, and no constant '{variant}'"
                )
            }
            None if &**enumeration == "number" => {
                let hint = constant_hint(variant, &NUMBER_CONSTANTS);
                format!("'number' has no constant '{variant}': {hint}")
            }
            None if Type::builtin(enumeration).is_some() => {
                format!("'{enumeration}' has no constant '{variant}'")
            }
            None if &**enumeration == "Math"
                && let Some(near) = near_constant(variant) =>
            {
                format!("{}: write '{near}'", unknown())
            }
            None => unknown(),
            Some(_) => format!("enum '{enumeration}' has no variant '{variant}'"),
        };
        self.error_about(enumeration, "D12", message, span);
        false
    }

    pub(super) fn condition(&mut self, expr: &'a Expr) {
        let t = self.value(expr);
        self.expect_with("SEMANTICS.md §3.2", &t, &Type::Bool, expr.span, || {
            format!("a condition must be a bool, found {}", a(&t))
        });
    }

    /// Checks the body of a loop. What each `break` gives, if it `gives` a value (S39).
    fn loop_body(
        &mut self,
        node: &Expr,
        label: Option<&Label>,
        gives: Option<Gives>,
        // With the condition of a `repeat`.
        (body, until): (&'a Block, Option<&'a Expr>),
    ) -> Vec<(Type, Span)> {
        let name = label.map(|l| l.name.clone());
        if let Some(Label { name, span }) = label
            && (self.ctx.loops.iter()).any(|l| l.label.as_ref() == Some(name))
        {
            self.error(
                "D22",
                format!("a loop around this has the label '{name}' too"),
                *span,
            );
        }
        self.ctx.loops.push(Around {
            label: name,
            node: node.id,
            gives,
        });
        let t = self.block_until(body, false, until);
        let left = self.ctx.loops.pop();
        self.expect_with(
            "SEMANTICS.md §3.3",
            &t,
            &Type::Unit,
            result_span(body),
            || format!("a loop body must have type (), found {}", a(&t)),
        );
        left.and_then(|l| l.gives)
            .map_or_else(Vec::new, |(_, given)| given)
    }

    fn struct_literal(
        &mut self,
        expr: &Expr,
        name: &Str,
        (fields, base): (&'a [FieldInit], Option<&'a Expr>),
        hint: Option<Type>,
    ) -> Type {
        let base = base.map(|b| {
            self.hint = hint.clone();
            (self.value(b), b.span)
        });
        let rest = base.as_ref().map(|(t, _)| t).filter(|t| !t.is_lenient());
        let is_library = self.program.is_library(self.file as u32);
        let made = match &**name {
            VEC => Some(Collection::Vec),
            MAP if self.program.is_library_type(MAP) => Some(Collection::Map),
            _ => None,
        };
        if let Some(made) = made.filter(|_| !is_library) {
            self.error(made.rule(), made.made(), expr.span);
            for f in fields {
                self.value(&f.value);
            }
            return Type::Error;
        }
        let is_hidden = self.is_hidden_type(name);
        if self.generic.structs.contains_key(name) && !is_hidden && !self.is_values_enum(name) {
            return match self.literal_instance(expr, name, (fields, rest), hint.as_ref()) {
                Ok(own) => {
                    self.check_fields(expr, &own, (fields, base), None);
                    Type::Struct(own)
                }
                Err(t) => t,
            };
        }
        if !self.result.structs.contains_key(name) || is_hidden || self.is_values_enum(name) {
            let message = if self.result.enums.contains_key(name) && !is_hidden {
                format!("'{name}' is an enum, not a struct")
            } else {
                format!("unknown struct '{name}'")
            };
            self.error_about(name, "SEMANTICS.md §3.6", message, expr.span);
            for f in fields {
                self.value(&f.value);
            }
            return Type::Error;
        }
        self.check_fields(expr, name, (fields, base), None);
        Type::Struct(name.clone())
    }

    /// Check the fields given for the struct `name`. Their values have the `types`,
    /// if they are checked already.
    pub(super) fn check_fields(
        &mut self,
        expr: &Expr,
        name: &Str,
        (fields, base): (&'a [FieldInit], Option<(Type, Span)>),
        types: Option<&[Type]>,
    ) {
        let declared = self.result.structs[name].fields.clone();
        let mut given: IndexSet<&str> = IndexSet::new();
        for (n, f) in fields.iter().enumerate() {
            let t = match (types, declared.get(&f.name)) {
                (Some(types), _) => types[n].clone(),
                (None, Some(expected)) => self.value_for(&f.value, expected),
                (None, None) => self.value(&f.value),
            };
            if !given.insert(&f.name) {
                self.error(
                    "SEMANTICS.md §3.6",
                    format!("field '{}' is given twice", f.name),
                    f.span,
                );
            } else if let Some(expected) = declared.get(&f.name) {
                self.expect("SEMANTICS.md §3.6", &t, expected, f.value.span);
            } else {
                self.error(
                    "SEMANTICS.md §3.6",
                    format!("struct '{name}' has no field '{}'", f.name),
                    f.span,
                );
            }
        }
        if let Some((t, span)) = base {
            let own = Type::Struct(name.clone());
            return self.expect_with("D37", &t, &own, span, || {
                format!(
                    "'..' takes the other fields from {}, found {}",
                    a(&own),
                    a(&t)
                )
            });
        }
        let defaults = &self.result.structs[name].defaults;
        let missing = declared.keys().filter(|n| !given.contains(&***n));
        let missing: Vec<&Str> = missing.filter(|n| !defaults.contains_key(*n)).collect();
        if !missing.is_empty() {
            self.error(
                "SEMANTICS.md §3.6",
                format!("missing field(s) {} in '{name}'", quote_all(&missing)),
                expr.span,
            );
        }
    }

    /// `(a, b)` (S28).
    fn tuple(&mut self, parts: &'a [Expr], hint: Option<Type>) -> Type {
        let expected: Vec<Type> = match hint.as_ref().and_then(|t| self.parts_of(t)) {
            Some(expected) if expected.len() == parts.len() => expected,
            _ => Vec::new(),
        };
        let mut types = Vec::new();
        for (k, part) in parts.iter().enumerate() {
            let mut t = match expected.get(k) {
                Some(t) => self.value_for(part, t),
                None => self.value(part),
            };
            if t == Type::Null {
                match expected.get(k).filter(|t| t.is_nullable()) {
                    Some(expected) => t = expected.clone(),
                    None => {
                        let message = "the type of this 'null' isn't known; name it, as in \
                                       'let t: (Unit, number) = (null, 1);'";
                        self.error("S19", message, part.span);
                        t = Type::Error;
                    }
                }
            }
            types.push(element_type(t));
        }
        self.tuple_type(types)
    }

    /// The type of tuples with these parts: a struct whose name is how the type is
    /// written, and its fields the numbers of the parts (S28).
    pub(super) fn tuple_type(&mut self, parts: Vec<Type>) -> Type {
        if parts.contains(&Type::Error) {
            return Type::Error;
        }
        let texts: Vec<String> = parts.iter().map(Type::to_string).collect();
        let name: Str = format!("({})", texts.join(", ")).into();
        let fields = (0..).map(|k: usize| k.to_string().into()).zip(parts);
        self.result
            .structs
            .entry(name.clone())
            .or_insert_with(|| StructInfo {
                fields: fields.collect(),
                node: None,
                origin: None,
                variants: None,
                defaults: indexmap::IndexMap::new(),
            });
        Type::Struct(name)
    }

    /// The types of the parts of a tuple.
    pub(super) fn parts_of(&self, t: &Type) -> Option<Vec<Type>> {
        let Type::Struct(name) = t else {
            return None;
        };
        let info = &self.result.structs[name];
        is_tuple(name).then(|| info.fields.values().cloned().collect())
    }

    pub(super) fn field_type(&mut self, base: &Type, name: &Str, span: Span) -> Type {
        if base.is_lenient() {
            return Type::Error;
        }
        let message = match base {
            _ if let Some(collection) = self.is_opaque(base)
                && collection.hides(name) =>
            {
                collection.reached().to_owned()
            }
            Type::Struct(s) if self.result.structs[s].variants.is_some() => {
                if self.has_function(base, name) {
                    only_called(&member_path(s, name))
                } else {
                    format!(
                        "{} has no fields: 'match' gives the values it holds",
                        a(base)
                    )
                }
            }
            Type::Struct(s) => match self.result.structs[s].fields.get(name) {
                Some(t) => return t.clone(),
                None if self.has_function(base, name) => only_called(&member_path(s, name)),
                None if is_tuple(s) => format!("{} has no part '{name}'", a(base)),
                None => format!("struct '{s}' has no field '{name}'"),
            },
            Type::Array(..) if &**name == "len" => return Type::Number,
            Type::Array(..) => format!("{} has no field '{name}', only 'len'", a(base)),
            _ => format!("{} has no fields", a(base)),
        };
        self.error("SEMANTICS.md §3.6", message, span);
        Type::Error
    }

    pub(super) fn index_type(&mut self, base: &Type, index: &'a Expr, span: Span) -> Type {
        let t = self.value(index);
        // Content and enums stand for their numbers (S49).
        let is_index = match &t {
            Type::Enum(name) => self.result.enums[name].node.is_some(),
            t => *t == Type::Number || t.is_lenient() || id_count(t).is_some(),
        };
        if !is_index {
            let message = format!(
                "an index must be a number, content or a variant, found {}",
                a(&t)
            );
            self.error("S49", message, index.span);
        }
        if base.is_lenient() {
            return Type::Error;
        }
        let parts = match base {
            Type::Array(element, size) => Some((&**element, *size)),
            _ => self.result.vec_parts(base),
        };
        let Some((element, size)) = parts.map(|(element, size)| (element.clone(), size)) else {
            self.error(
                "SEMANTICS.md §3.6",
                format!("cannot index {}", a(base)),
                span,
            );
            return Type::Error;
        };
        let known = self.known(index).ok();
        if let Some(Constant::Content(name)) = &known
            && id_of(name).is_none()
        {
            let message = format!("'@{name}' has no id, so it is no index");
            self.error("S49", message, index.span);
        }
        let number = known.and_then(|c| index_of(&c, |e, v| self.number_of(e, v)));
        if let Some(n) = number
            && !self.ctx.is_unused
            && !(n.is_integer() && (0..i128::from(size)).contains(&n.trunc()))
        {
            self.error(
                "SEMANTICS.md §3.6",
                format!(
                    "index {} is out of range for {base} (valid: 0 to {})",
                    short_text(n.to_f64()),
                    size - 1
                ),
                index.span,
            );
        }
        element
    }

    fn unary(&mut self, expr: &'a Expr, op: UnaryOp, operand: &'a Expr) -> Type {
        let expected = match op {
            UnaryOp::Borrow | UnaryOp::BorrowMut => {
                self.error(
                    "S11",
                    "'&' and '&mut' can only be used on a call argument",
                    expr.span,
                );
                self.expr(operand);
                return Type::Error;
            }
            UnaryOp::Deref => {
                let t = self.expr(operand);
                if let Type::Ref { inner, .. } = &t {
                    return (**inner).clone();
                }
                if !t.is_lenient() {
                    self.error("S11", format!("cannot dereference {}", a(&t)), expr.span);
                }
                return Type::Error;
            }
            UnaryOp::Not => Type::Bool,
            UnaryOp::Neg | UnaryOp::BitNot => Type::Number,
        };
        let t = self.expr(operand);
        let function = unary_function(op);
        if let Some(function) = function
            && let Some(t) = self.operator(Site::of(expr, expr), function, (operand, &t), None)
        {
            return t;
        }
        let t = self.as_value(operand, t);
        if let Some(function) = function {
            let needs = format!("'{}' needs a number", op.text());
            if self.lacks_operator(&t, function, &needs, operand.span) || t == Type::Error {
                return Type::Error;
            }
        }
        self.expect_with("SEMANTICS.md §3.1", &t, &expected, operand.span, || {
            format!("'{}' needs {}, found {}", op.text(), a(&expected), a(&t))
        });
        expected
    }

    /// Check a binary operator and the left-associative chain under it, such
    /// as `a + b + c + …`, without recursing down the chain: a chain is one
    /// nesting level however long it is (GRAMMAR.md D16). Each node is
    /// checked as recursion would check it, in the same order.
    fn binary(&mut self, expr: &'a Expr) -> Type {
        let mut spine = Vec::new();
        let mut first = expr;
        while let ExprKind::Binary { op, left, right } = &first.kind {
            spine.push((first, *op, &**left, &**right));
            first = left;
        }
        let mut t = self.expr(first);
        for (node, op, left, right) in spine.into_iter().rev() {
            let called = operator_function(op).and_then(|name| {
                self.operator(Site::of(node, node), name, (left, &t), Some(right))
            });
            t = if let Some(t) = called {
                t
            } else {
                let left_type = self.as_value(left, t);
                self.binary_node(node, op, (left, left_type), right)
            };
            self.record(node.id, t.clone());
        }
        t
    }

    /// A range that is a value (S41).
    fn range_value(&mut self, span: Span, op: BinaryOp, sides: [(&Expr, Type); 2]) -> Type {
        for (side, t) in &sides {
            self.expect_with("S41", t, &Type::Number, side.span, || {
                format!("a range needs numbers, found {}", a(t))
            });
        }
        let message = if op == BinaryOp::RangeInclusive {
            "a range that is a value leaves out its end: write 'a..b', with the first number after"
        } else if !self.program.is_library_type(RANGE) {
            "a range is a 'Range' of the library, and this program has its own type of that name"
        } else {
            return Type::Struct(RANGE.into());
        };
        self.error("S41", message, span);
        Type::Error
    }

    /// `a[1..4]`, a copy of a part of an array (S42).
    fn slice(
        &mut self,
        expr: &'a Expr,
        target: &'a Expr,
        ends: &'a [Option<Box<Expr>>; 2],
        is_inclusive: bool,
    ) -> Type {
        let t = self.expr(target);
        let mut is_known = true;
        let mut at = [None, None];
        for (end, at) in ends.iter().zip(&mut at) {
            if let Some(end) = end {
                *at = self.slice_end(end);
                is_known &= at.is_some();
            }
        }
        let (element, size) = match t.referent() {
            Type::Array(element, size) => (element.clone(), *size),
            t if t.is_lenient() => return Type::Error,
            t => {
                let message = format!("only an array has parts such as 'a[1..4]', found {}", a(t));
                self.error("S42", message, target.span);
                return Type::Error;
            }
        };
        if !is_known {
            return Type::Error;
        }
        let first = at[0].unwrap_or(0);
        let end = at[1].map_or(size, |n| n.saturating_add(u64::from(is_inclusive)));
        let message = if end > size {
            format!("this goes up to {end}, but the array has {size} element(s)")
        } else if first >= end {
            format!("there is no element from {first} up to {end}, and no array is empty")
        } else {
            self.result.slices.insert(expr.id, first);
            return Type::Array(element, end - first);
        };
        self.error("S42", message, expr.span);
        Type::Error
    }

    fn slice_end(&mut self, end: &'a Expr) -> Option<u64> {
        let t = self.value(end);
        self.expect_with("S42", &t, &Type::Number, end.span, || {
            format!(
                "the ends of a part of an array are numbers, found {}",
                a(&t)
            )
        });
        let (message, span) = match self.known(end) {
            Ok(Constant::Number(n)) if n.is_integer() && n.to_f64() >= 0.0 => {
                return Some(u64::try_from(n.trunc()).unwrap_or(u64::MAX));
            }
            Ok(Constant::Number(_)) => (
                "the ends of a part of an array are whole numbers of at least 0",
                end.span,
            ),
            Err(Unknown::Varies(span)) => (
                "the ends of a part of an array must be known when the program is compiled, as \
                 its length is a part of its type: use numbers or constants",
                span,
            ),
            Err(Unknown::Null(span)) => (NO_RESULT, span),
            Ok(_) | Err(Unknown::Wrong | Unknown::Fails(..) | Unknown::Needs(_)) => return None,
        };
        self.error("S42", message, span);
        None
    }

    /// Check a binary operator whose left operand is already checked.
    fn binary_node(
        &mut self,
        expr: &Expr,
        op: BinaryOp,
        (left_expr, left): (&Expr, Type),
        right_expr: &'a Expr,
    ) -> Type {
        use BinaryOp::*;
        // What it is compared with says what `Option::None` is.
        let is_compared = matches!(op, Eq | Ne) && !left.is_copy();
        self.hint = is_compared.then(|| left.clone());
        let right = self.value(right_expr);
        let (operands, needs, result) = match op {
            Range | RangeInclusive => {
                let sides = [(left_expr, left), (right_expr, right)];
                return self.range_value(expr.span, op, sides);
            }
            Add | Sub | Mul | Div | Mod | Pow | BitOr | BitXor | BitAnd | Shl | Shr => {
                (Type::Number, "numbers", Type::Number)
            }
            Lt | Le | Gt | Ge => (Type::Number, "numbers", Type::Bool),
            And | Or => (Type::Bool, "bools", Type::Bool),
            Eq | Ne => {
                self.equality(expr, op, &left, &right);
                return Type::Bool;
            }
        };
        if let Some(function) = operator_function(op) {
            let sides = [(&left, left_expr.span), (&right, right_expr.span)];
            // What an operator of a wrong value gives isn't known (S15).
            if self.lacks_operands((op.text(), needs), function, sides) || left == Type::Error {
                return Type::Error;
            }
        }
        for (t, side) in [(&left, left_expr), (&right, right_expr)] {
            self.expect_with("SEMANTICS.md §3.1", t, &operands, side.span, || {
                format!("'{}' needs {needs}, found {}", op.text(), a(t))
            });
        }
        result
    }

    /// Whether an operator between numbers, written as `symbol`, has a type of the program
    /// on one of its sides, which is reported (S45): that type has no such operator.
    pub(super) fn lacks_operands(
        &mut self,
        (symbol, needs): (&str, &str),
        function: &str,
        [(left, at), (right, right_at)]: [(&Type, Span); 2],
    ) -> bool {
        let needs = format!("'{symbol}' needs {needs}");
        if *left != Type::Number {
            return self.lacks_operator(left, function, &needs, at);
        }
        let is_own =
            matches!(right, Type::Struct(name) if self.result.structs[name].node.is_some());
        if is_own {
            let message = format!(
                "{needs}, found {}, which has no 'operator {function}' with a number on its left",
                a(right)
            );
            self.lacks_function("S45", message, right_at);
        }
        is_own
    }

    /// Whether `t` is a type of the program without the operator `function` that goes with
    /// it, which is reported (S45).
    fn lacks_operator(&mut self, t: &Type, function: &str, needs: &str, span: Span) -> bool {
        // What declared them before they had their symbols.
        let old = match function {
            "+" => "add",
            "-" => "sub",
            "*" => "mul",
            "/" => "div",
            "%" => "rem",
            NEGATE => "neg",
            name => name,
        };
        let symbol = if function == NEGATE { "-" } else { function };
        let base = self.base_name(t);
        let hint = if self.versions(&base, Some(t), old).is_empty() {
            self.import_hint(&base, function)
        } else {
            format!(": write 'operator {symbol}' for its 'func {old}'")
        };
        let is_own = matches!(t, Type::Struct(name) if self.result.structs[name].node.is_some());
        if !is_own && hint.is_empty() {
            return false;
        }
        let side = if self.operators(t, function, true).is_empty() {
            ""
        } else {
            " with it on the left"
        };
        let found = format!(
            "found {}, which has no 'operator {symbol}'{side}{hint}",
            a(t)
        );
        self.lacks_function("S45", format!("{needs}, {found}"), span);
        true
    }

    fn equality(&mut self, expr: &Expr, op: BinaryOp, left: &Type, right: &Type) {
        if left.is_lenient()
            || right.is_lenient()
            || (*left == Type::Null && right.is_nullable())
            || (*right == Type::Null && left.is_nullable())
        {
            return;
        }
        if left != right {
            self.error(
                "S5",
                format!("cannot compare {} with {}", a(left), a(right)),
                expr.span,
            );
        } else if let Some(part) = self.incomparable(left) {
            let holds = if part == *left {
                String::new()
            } else {
                format!(": it holds {}", a(&part))
            };
            self.error(
                "S5",
                format!(
                    "values of type {left} cannot be compared with '{}'{holds}",
                    op.text()
                ),
                expr.span,
            );
        }
    }

    /// The first type in `t` whose values can't be compared, if there is one (S5).
    fn incomparable(&self, t: &Type) -> Option<Type> {
        let mut types = vec![t];
        while let Some(t) = types.pop() {
            match t {
                Type::Array(element, _) => types.push(element),
                // What is in a collection past its length is no part of its value.
                Type::Struct(name) if self.collection(t).is_none() => {
                    types.extend(self.result.structs[name].fields.values().rev());
                }
                t if t.is_equatable() || t.is_lenient() => {}
                t => return Some(t.clone()),
            }
        }
        None
    }

    fn if_(&mut self, i: &'a If, hint: Option<Type>) -> Type {
        self.condition(&i.condition);
        self.hint.clone_from(&hint);
        // An instance may have branches that are for others, such as longer arrays (S29).
        let known = (self.is_of_instance(&i.condition)).then(|| self.known(&i.condition));
        let chosen = match known {
            Some(Ok(Constant::Bool(chosen))) => Some(chosen),
            _ => None,
        };
        let is_unused = self.ctx.is_unused;
        self.ctx.is_unused |= chosen == Some(false);
        let then = self.block(&i.then, false);
        self.ctx.is_unused = is_unused;
        let Some(otherwise) = &i.otherwise else {
            self.expect_with(
                "SEMANTICS.md §3.3",
                &then,
                &Type::Unit,
                result_span(&i.then),
                || {
                    format!(
                        "an 'if' without 'else' must have type (), found {}",
                        a(&then)
                    )
                },
            );
            return Type::Unit;
        };
        let first = [(then.clone(), result_span(&i.then))];
        self.hint = hint.or_else(|| settled_by(&first));
        self.ctx.is_unused |= chosen == Some(true);
        let other = self.expr(otherwise);
        self.ctx.is_unused = is_unused;
        self.join(
            &[(then, i.then.span), (other, otherwise.span)],
            "'if' and 'else' branches",
        )
    }

    fn for_(&mut self, expr: &'a Expr, node: &'a For) -> Type {
        let iterable = &*node.iterable;
        let mut iterated = None;
        let mut is_search = false;
        let step = node.step.as_deref().map(|s| (s, self.step(expr, s)));
        let ty = if let Some((first, last, _)) = node.range() {
            for side in [first, last] {
                let t = self.value(side);
                self.expect_with("S23", &t, &Type::Number, side.span, || {
                    format!("a range needs numbers, found {}", a(&t))
                });
            }
            self.record(iterable.id, Type::Unit);
            if let Some(index) = &node.index {
                self.error("D13", NO_INDEX, index.span);
            }
            // For a short array, a loop over a part of it may be empty (S29).
            if !self.is_of_instance(first) && !self.is_of_instance(last) {
                let step = step.map_or(Some(1.0), |(_, by)| by);
                self.check_direction(iterable, (first, last), step);
            }
            Type::Number
        } else {
            self.walked = Some(iterable.id);
            let t = self.expr(iterable);
            let op = self.result.operations.get(&iterable.id);
            // What the game counts (MINDUSTRY.md W14).
            let counted = op.and_then(|op| Some((op.searches(), op.walk()?.1.returns.clone())));
            is_search = counted.as_ref().is_some_and(|(searches, _)| *searches);
            let is_counted = counted.is_some();
            let next = match counted {
                Some((_, item)) => Some(item),
                None => self.next_of(expr, iterable, &t),
            };
            let is_range = next.is_none() && self.is_range(t.referent());
            // The ends of a range are read once, before the loop.
            if !is_range && next.is_none() {
                iterated = self.borrowed_place(iterable);
            }
            if let Some(index) = &node.index {
                if is_range {
                    self.error("D13", NO_INDEX, index.span);
                } else if next.is_some() && !is_counted {
                    let message = "only an array gives the index of each element: count in a \
                                   variable";
                    self.error("S46", message, index.span);
                }
            }
            if let Some((step, _)) = step
                && (is_counted || !(t.is_lenient() || is_range))
            {
                self.error("S23", "'step' needs a range, such as 'a..b'", step.span);
            }
            next.unwrap_or_else(|| self.iterated_element(iterable, t.referent()))
        };
        self.scopes.push(Default::default());
        let mut declare = |name: &Str, ty, node, span| {
            let binding = Binding {
                name: name.clone(),
                ty,
                kind: BindingKind::For,
                mutable: false,
                declared_without_value: false,
                node,
                span,
            };
            self.declare(node, binding)
        };
        let element = declare(&node.var, ty, expr.id, expr.span);
        if let Some(index) = &node.index {
            declare(&index.name, Type::Number, index.id, index.span);
            if index.name == node.var && *node.var != *NOTHING {
                let message = format!("the index and the element are both named '{}'", node.var);
                self.error("D13", message, index.span);
            }
            if *index.name != *NOTHING {
                self.counted.insert(element, index.name.clone());
            }
        }
        let outer = self.ctx.iterated.len();
        self.ctx.iterated.extend(iterated);
        let searching = self.ctx.searching;
        self.ctx.searching |= is_search;
        self.loop_body(expr, node.label.as_ref(), None, (&node.body, None));
        self.ctx.searching = searching;
        self.ctx.iterated.truncate(outer);
        self.scopes.pop();
        Type::Unit
    }

    /// What the loop `expr` goes over if `iterable`, of the type `t`, has a method `next`
    /// (S46): the type of the values that this gives. The loop keeps `iterable` in a
    /// variable of its own.
    fn next_of(&mut self, expr: &Expr, iterable: &Expr, t: &Type) -> Option<Type> {
        let own = t.referent();
        let is_array = matches!(own, Type::Array(..)) || self.result.vec_parts(own).is_some();
        if is_array || own.is_lenient() || !self.has_function(own, NEXT) {
            return None;
        }
        if matches!(t, Type::Ref { .. }) {
            let message = format!(
                "'for' takes what it goes over, which a reference to {} doesn't give away: call \
                 '{NEXT}' in a 'while let', or give the loop a copy",
                a(own)
            );
            self.error("S46", message, iterable.span);
            return Some(Type::Error);
        }
        let sig = self.method_of(own, NEXT, iterable.span)?;
        let element = match &sig.returns {
            Type::Struct(name) if self.program.is_library_type(OPTION) => {
                let origin = self.result.structs[name].origin.as_ref();
                origin
                    .filter(|o| *o.name == *OPTION)
                    .map(|o| o.args.clone())
            }
            _ => None,
        };
        let is_lent = matches!(&sig.params[..], [(_, Type::Ref { .. })]);
        let Some([TypeArgument::Type(element)]) = element.as_deref().filter(|_| is_lent) else {
            let message = format!(
                "'for' goes over a type whose method '{NEXT}' is 'func next(&mut self) -> \
                 Option<…>', and '{}' isn't",
                sig.name
            );
            self.error("S46", message, iterable.span);
            return Some(Type::Error);
        };
        let site = Site {
            id: expr.id,
            callee: expr.id,
            span: iterable.span,
        };
        self.finish_call(site, &sig, (None, &[]), &[]);
        let id = self.bind(Binding {
            name: "it".into(),
            ty: t.clone(),
            kind: BindingKind::Let,
            mutable: true,
            declared_without_value: false,
            node: iterable.id,
            span: iterable.span,
        });
        self.result.declared.insert(iterable.id, id);
        Some(element.clone())
    }

    /// The step of the loop `node` (SEMANTICS.md S23), if it has no error.
    fn step(&mut self, node: &Expr, step: &'a Expr) -> Option<f64> {
        let t = self.value(step);
        self.expect_with("S23", &t, &Type::Number, step.span, || {
            format!("a step must be a number, found {}", a(&t))
        });
        let (message, span) = match self.known(step) {
            Ok(Constant::Number(by)) if by.to_f64() != 0.0 => {
                self.result.steps.insert(node.id, by);
                return Some(by.to_f64());
            }
            Ok(Constant::Number(_)) => ("a step can't be 0: the loop would never end", step.span),
            Err(Unknown::Varies(span)) => (
                "a step must be known when the program is compiled: use a number or a constant",
                span,
            ),
            Err(Unknown::Null(span)) => (NO_RESULT, span),
            // An index out of range is reported where it is checked (S20).
            Ok(_) | Err(Unknown::Wrong | Unknown::Fails(..) | Unknown::Needs(_)) => return None,
        };
        self.error("S23", message, span);
        None
    }

    /// Whether the value of `expr`, which is known, may differ between the instances of
    /// the generic function being checked: it has a number parameter or the length of
    /// an array in it.
    fn is_of_instance(&self, expr: &Expr) -> bool {
        self.env.instance.is_some()
            && walk(Node::Expr(expr)).any(|node| match node {
                Node::Expr(e) => match &e.kind {
                    ExprKind::Name(_) => (self.result.named_binding(e.id))
                        .is_some_and(|id| self.env.scope.values().any(|of| *of == id)),
                    ExprKind::Field { name, .. } => &**name == "len",
                    _ => false,
                },
                _ => false,
            })
    }

    /// A range that is plainly empty counts the wrong way (S23).
    fn check_direction(&mut self, range: &Expr, ends: (&Expr, &Expr), step: Option<f64>) {
        let (Ok(Constant::Number(first)), Ok(Constant::Number(last)), Some(step)) =
            (self.known(ends.0), self.known(ends.1), step)
        else {
            return;
        };
        let (way, hint) = if step > 0.0 && first.to_f64() > last.to_f64() {
            ("up", "; to count down, add 'step -1' after it")
        } else if step < 0.0 && first.to_f64() < last.to_f64() {
            ("down", "")
        } else {
            return;
        };
        self.error(
            "S23",
            format!(
                "this loop never runs: it counts {way} from {} to {}{hint}",
                short_text(first.to_f64()),
                short_text(last.to_f64())
            ),
            range.span,
        );
    }

    /// Whether `t` is the library's `Range` (S41).
    fn is_range(&self, t: &Type) -> bool {
        matches!(t, Type::Struct(name) if **name == *RANGE) && self.program.is_library_type(RANGE)
    }

    /// The type of the variable that goes over an array: a copy of each
    /// element, or a reference to one that can't be copied (S17).
    fn iterated_element(&mut self, iterable: &Expr, t: &Type) -> Type {
        if t.is_lenient() {
            return Type::Error;
        }
        let element = match t {
            Type::Array(element, _) => Some(&**element),
            t if self.is_range(t) => return Type::Number,
            _ => self.result.vec_parts(t).map(|(element, _)| element),
        };
        let Some(element) = element.cloned() else {
            self.error(
                "D13",
                format!(
                    "'for' iterates over a range 'a..b' or an array, found {}",
                    a(t)
                ),
                iterable.span,
            );
            return Type::Error;
        };
        if element.is_copy() {
            return element;
        }
        Type::Ref {
            inner: element.into(),
            mutable: false,
        }
    }

    /// A field access, an index or a method call, and the chain of them
    /// under it, such as `a.b[0].c.d()`, without recursing down the chain
    /// (GRAMMAR.md D16). The innermost operand is checked first, then each
    /// link outwards, as recursion would.
    fn postfix(&mut self, expr: &'a Expr) -> Type {
        let mut spine = Vec::new();
        let mut base = expr;
        while let Some(operand) = postfix_operand(base) {
            spine.push((base, operand));
            base = operand;
        }
        // Lowering goes from a method call down to what it is called on, as to
        // an argument, so together with those around it they may only nest so
        // deep (D16).
        let around = self.ctx.method_depth;
        let is_call = |link: &Expr| matches!(link.kind, ExprKind::Call { .. });
        self.ctx.method_depth += spine.iter().filter(|(link, _)| is_call(link)).count();
        let mut t = self.expr(base);
        for (link, operand) in spine.into_iter().rev() {
            t = match &link.kind {
                ExprKind::Call { callee, args } if self.has_methods(t.referent(), callee) => {
                    self.own_method(link, callee, operand, args, &t)
                }
                ExprKind::Call { callee, args } => {
                    let receiver = match t {
                        Type::Canvas => t,
                        // The game's take a value, which a reference has (S11).
                        Type::Ref { inner, .. } => (*inner).clone(),
                        t => self.as_value(operand, t),
                    };
                    self.method_call(link, callee, args, &receiver)
                }
                ExprKind::Field { name, .. } => match self.remote_field(operand, name, link.span) {
                    Some(t) => t,
                    None => self.field_type(t.referent(), name, link.span),
                },
                ExprKind::Index { index, .. } => self.index_type(t.referent(), index, link.span),
                _ => unreachable!("a link of a postfix chain"),
            };
            if is_call(link) && self.ctx.method_depth > MAX_EXPRESSION_DEPTH && !t.is_lenient() {
                let message = format!(
                    "too many method calls in one chain: the limit is {MAX_EXPRESSION_DEPTH}; \
                     put a part of it in a variable"
                );
                self.error("D16", message, link.span);
                t = Type::Error;
            }
            self.record(link.id, t.clone());
            self.ctx.method_depth -= usize::from(is_call(link));
        }
        debug_assert_eq!(self.ctx.method_depth, around);
        t
    }
}

/// The end of an error about `name`, which is a variant of `owner`.
pub(super) fn is_variant(name: &str, owner: &str) -> String {
    format!("; it is a variant of '{owner}': write '{owner}::{name}'")
}

/// Whether the struct of this name is a tuple (S28).
pub(super) fn is_tuple(name: &str) -> bool {
    name.starts_with('(')
}

const NO_INDEX: &str = "a range has no index: only a loop over an array takes two variables";

pub(super) const ONLY_CALLED: &str = "a function; functions can only be called";

fn only_called(name: &str) -> String {
    format!("'{name}' is {ONLY_CALLED}")
}

/// The operand of a field access, an index or a method call: the next link
/// down a postfix chain such as `a.b[0].c()`. `None` for any other
/// expression.
fn postfix_operand(expr: &Expr) -> Option<&Expr> {
    match &expr.kind {
        ExprKind::Field { target, .. } | ExprKind::Index { target, .. } => Some(target),
        ExprKind::Call { callee, .. } => match &callee.kind {
            ExprKind::Field { target, .. } => Some(target),
            _ => None,
        },
        _ => None,
    }
}

/// Where a block's value is written.
fn result_span(block: &Block) -> Span {
    block.tail.as_ref().map_or(block.span, |t| t.span)
}

/// An array has no elements of code that never finishes.
fn element_type(t: Type) -> Type {
    if t == Type::Never { Type::Error } else { t }
}

/// What an array of the type that is expected holds.
fn element_of(hint: Option<Type>) -> Option<Type> {
    match hint? {
        Type::Array(element, _) => Some((*element).clone()),
        _ => None,
    }
}

/// What to write instead of the constant `name`, where there are only `all`.
fn constant_hint(name: &str, all: &[&str]) -> String {
    match near_constant(name) {
        Some(near) => format!("write '{near}'"),
        None => format!("it has '{}'", all.join("', '")),
    }
}

/// The library's constant that `name` may be meant for: `math::PI` for `pi` (S51).
fn near_constant(name: &str) -> Option<String> {
    let of = |owner: &str, all: &[&str]| {
        let near = all.iter().find(|n| n.eq_ignore_ascii_case(name))?;
        Some(format!("{owner}::{near}"))
    };
    of("number", &NUMBER_CONSTANTS).or_else(|| of(MATH, &MATH_CONSTANTS))
}
