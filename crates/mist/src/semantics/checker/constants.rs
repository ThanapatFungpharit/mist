//! Constants (SEMANTICS.md S21).

use indexmap::IndexMap;

use super::{Checker, a, quote_all};
use crate::graph::components;
use crate::numbers::Number;
use crate::semantics::analysis::{BindingId, BindingKind, Default};
use crate::semantics::constants::{Constant, Known, Unknown, known};
use crate::semantics::types::Type;
use crate::source::{Rule, Span};
use crate::syntax::ast::{Const, Expr, ExprKind, Item, ItemKind};
use crate::syntax::tokens::Str;
use crate::syntax::walk::{Node, walk};

impl<'a> Checker<'a> {
    /// Gives each constant its type and value, those it uses first.
    pub(super) fn collect_constants(&mut self) {
        // Every name first: a constant may use one declared after it.
        let mut declared: IndexMap<BindingId, (&'a Item, &'a Const)> = IndexMap::new();
        for item in self.program.items() {
            let ItemKind::Const(c) = &item.kind else {
                continue;
            };
            self.enter_file(item);
            if self.globals().contains_key(&c.name) {
                self.error("S1", format!("'{}' is already declared", c.name), item.span);
            } else {
                let id = self.global(item, &c.name, Type::Error, BindingKind::Const);
                declared.insert(id, (item, c));
            }
        }
        let uses: Vec<Vec<usize>> = (declared.values())
            .map(|(item, c)| {
                let globals = &self.globals[item.span.file as usize];
                walk(Node::Expr(&c.value))
                    .filter_map(|node| match node {
                        Node::Expr(e) => match &e.kind {
                            ExprKind::Name(name) => declared.get_index_of(globals.get(name)?),
                            _ => None,
                        },
                        _ => None,
                    })
                    .collect()
            })
            .collect();
        for component in components(&uses) {
            if component.len() == 1 && !uses[component[0]].contains(&component[0]) {
                let (&id, &(item, c)) = declared.get_index(component[0]).expect("a constant");
                self.enter_file(item);
                self.scopes = vec![self.globals().clone()];
                self.constant_declaration(id, c);
                continue;
            }
            let mut cycle = component;
            cycle.sort_unstable();
            let names: Vec<&Str> = cycle.iter().map(|&n| &declared[n].1.name).collect();
            let (first, item) = (names[0], declared[cycle[0]].0);
            let message = if names.len() == 1 {
                format!("constant '{first}' is defined by itself")
            } else {
                format!("constants {} are defined by each other", quote_all(&names))
            };
            self.error("S21", message, item.span);
        }
        self.scopes.clear();
    }

    fn constant_declaration(&mut self, id: BindingId, c: &'a Const) {
        let declared = c.ty.as_ref().map(|t| self.resolve_type(t, false));
        let what = "a constant";
        if let Some((t, value)) = self.constant_value("S21", what, &c.value, declared.as_ref()) {
            self.result.bindings[id.0].ty = t;
            self.result.constants.insert(id, value);
        }
    }

    /// Checks an expression that must be constant, of the type `declared` if it
    /// is given, seeing only constants. `None` if it has an error.
    fn constant_value(
        &mut self,
        rule: Rule,
        what: &str,
        expr: &'a Expr,
        declared: Option<&Type>,
    ) -> Option<(Type, Constant)> {
        let value = known(expr, &|e| self.global_constant(e));
        let problem = match value {
            Err(Unknown::Varies(span)) => {
                let message = format!(
                    "this isn't constant: {what} is a number, a bool, a string, an enum \
                     variant or content, known when the program is compiled"
                );
                Some((message, span))
            }
            Err(Unknown::Null(span)) => Some((NO_RESULT.to_owned(), span)),
            Ok(_) | Err(Unknown::Wrong) => None,
        };
        if let Some((message, span)) = problem {
            self.error(rule, message, span);
            return None;
        }
        let reported = self.result.errors.len();
        let t = self.value(expr);
        if let Some(declared) = declared {
            self.expect(rule, &t, declared, expr.span);
        }
        // One with an error has the error type, and no value.
        let is_right =
            self.result.errors.len() == reported && declared.is_none_or(|t| !t.is_lenient());
        is_right.then_some((t, value.ok()?))
    }

    /// What a call that leaves out a parameter of the type `ty` passes (S27).
    pub(super) fn default_value(&mut self, expr: &'a Expr, ty: &Type) -> Default {
        if matches!(ty, Type::Ref { .. }) {
            let message = "a reference parameter can't have a default: it needs something to \
                           refer to";
            self.error("S27", message, expr.span);
            return Default::Wrong;
        }
        self.scopes = vec![self.outer_scope()];
        let found = if matches!(expr.kind, ExprKind::Null) {
            let t = self.value(expr);
            self.expect("S27", &t, ty, expr.span);
            Some(Default::Null)
        } else {
            let value = self.constant_value("S27", "a default", expr, Some(ty));
            value.map(|(_, value)| Default::Constant(value))
        };
        self.scopes.clear();
        found.unwrap_or(Default::Wrong)
    }

    /// The value of a name in a constant's value, before it is checked.
    fn global_constant(&self, expr: &Expr) -> Known {
        if let ExprKind::Call { args, .. } = &expr.kind {
            return self.number_of(args, &|e| self.global_constant(e));
        }
        let ExprKind::Name(name) = &expr.kind else {
            return Err(self.unnamed(expr));
        };
        match self.outer_constant(name) {
            Some(value) => value,
            None if self.globals().contains_key(name) => Err(Unknown::Varies(expr.span)),
            // A function's name, or none at all.
            None => Err(Unknown::Wrong),
        }
    }

    /// Why an expression that isn't a name has no value of its own: it varies, but for a
    /// variant without values, whose value is itself.
    fn unnamed(&self, expr: &Expr) -> Unknown {
        match &expr.kind {
            ExprKind::Variant { enumeration, .. } if !self.is_values_enum(enumeration) => {
                Unknown::Wrong
            }
            _ => Unknown::Varies(expr.span),
        }
    }

    /// `number(e)` (S25).
    fn number_of(&self, args: &[Expr], named: &impl Fn(&Expr) -> Known) -> Known {
        let [arg] = args else {
            return Err(Unknown::Wrong);
        };
        let number = match known(arg, named)? {
            Constant::Bool(b) => i128::from(b),
            Constant::Variant {
                enumeration,
                variant,
            } => {
                let info = self.result.enums.get(&enumeration);
                (*info
                    .and_then(|e| e.variants.get(&variant))
                    .ok_or(Unknown::Wrong)?)
                .into()
            }
            _ => return Err(Unknown::Wrong),
        };
        Ok(Constant::Number(Number::Int(number)))
    }

    /// The value of an expression, already checked, while compiling.
    pub(super) fn known(&self, expr: &Expr) -> Known {
        known(expr, &|e| {
            if let ExprKind::Call { args, .. } = &e.kind {
                return self.number_of(args, &|e| self.known(e));
            }
            if let Some(size) = self.array_len(e) {
                return Ok(Constant::Number(Number::Int(size.into())));
            }
            self.named_constant(e)
        })
    }

    /// `a.len`, where `a` is a place: nothing has to run for it (S22).
    fn array_len(&self, expr: &Expr) -> Option<u64> {
        let ExprKind::Field { target, name } = &expr.kind else {
            return None;
        };
        let runs = |node| {
            matches!(node, Node::Expr(e)
                if matches!(e.kind, ExprKind::Call { .. } | ExprKind::Block(_)))
        };
        if &**name != "len" || !target.is_place() || walk(Node::Expr(target)).any(runs) {
            return None;
        }
        self.result.types.get(&target.id)?.array_len()
    }

    fn named_constant(&self, e: &Expr) -> Known {
        match self.result.named_binding(e.id) {
            Some(id) => {
                let binding = self.result.binding(id);
                if binding.kind == BindingKind::Const {
                    // One without a value has an error.
                    (self.result.constants.get(&id).cloned()).ok_or(Unknown::Wrong)
                } else {
                    Err(Unknown::Varies(e.span))
                }
            }
            None if matches!(e.kind, ExprKind::Name(_)) => Err(Unknown::Wrong),
            None => Err(self.unnamed(e)),
        }
    }

    /// The length of an array, written at `span`.
    pub(super) fn length(&mut self, written: Known, span: Span) -> Option<u64> {
        let (message, span) = match written {
            Ok(Constant::Number(n)) if n.is_integer() && n.to_f64() >= 1.0 => {
                // One too large to count fits nowhere anyway.
                return Some(u64::try_from(n.trunc()).unwrap_or(u64::MAX));
            }
            Ok(Constant::Number(_)) => (
                "an array length must be a whole number of at least 1".to_owned(),
                span,
            ),
            Ok(other) => {
                let message = format!("an array length must be a number, found {}", a(&other.ty()));
                (message, span)
            }
            Err(Unknown::Varies(span)) => (
                "an array length must be known when the program is compiled: use a number or a \
                 constant, 'const N = …;'"
                    .to_owned(),
                span,
            ),
            Err(Unknown::Null(span)) => (NO_RESULT.to_owned(), span),
            Err(Unknown::Wrong) => return None,
        };
        self.error("S21", message, span);
        None
    }

    /// The constant that gives the length in a type such as `Array<T, N>`.
    pub(super) fn length_named(&mut self, name: &Str, span: Span) -> Option<u64> {
        if let Some(written) = self.outer_constant(name) {
            return self.length(written, span);
        }
        self.error(
            "S21",
            format!("'{name}' isn't a constant: an array length is a number or a constant"),
            span,
        );
        None
    }
}

pub(super) const NO_RESULT: &str = "this calculation has no result: it isn't a finite number";
