//! Constants (SEMANTICS.md S21).

use indexmap::IndexMap;

use super::{Checker, Context, a, quote_all};
use crate::numbers::Number;
use crate::semantics::analysis::{BindingId, BindingKind, Default, EnumInfo};
use crate::semantics::constants::{
    Constant, Fault, Known, MAX_ELEMENTS, Unknown, applied, id_count, operator,
};
use crate::semantics::evaluate::{Names, known};
use crate::semantics::layers::Viewer;
use crate::semantics::types::Type;
use crate::source::{Rule, Span};
use crate::syntax::ast::{
    Const, Expr, ExprKind, Function, Item, ItemKind, Length, Struct, TypeKind, member_path,
};
use crate::syntax::parser::ARRAY;
use crate::syntax::printer;
use crate::syntax::tokens::Str;
use crate::syntax::walk::{Node, walk};

impl<'a> Checker<'a> {
    /// Gives each constant its value, those it uses first.
    pub(super) fn collect_constants(&mut self) {
        // Every name first: a constant may use one declared after it.
        let mut declared: IndexMap<BindingId, (&'a Item, &'a Const, bool)> = IndexMap::new();
        for item in self.program.items() {
            let ItemKind::Const(c) = &item.kind else {
                continue;
            };
            self.enter_file(item);
            if let Some(problem) = self.misplaced(c) {
                self.error("D36", problem, item.span);
            } else if self.globals().contains_key(&c.name) {
                self.error("S1", format!("'{}' is already declared", c.name), item.span);
            } else {
                let id = self.global(item, &c.name, Type::Error, BindingKind::Const);
                declared.insert(id, (item, c, true));
            }
        }
        self.pending = declared.keys().copied().collect();
        let mut cycles = Vec::new();
        for n in 0..declared.len() {
            self.settle_constant(n, &declared, &mut cycles);
        }
        self.pending.clear();
        for mut cycle in cycles {
            cycle.sort_unstable();
            let names: Vec<&Str> = cycle.iter().map(|&n| &declared[n].1.name).collect();
            let (first, item) = (names[0], declared[cycle[0]].0);
            let message = if names.len() == 1 {
                format!("constant '{first}' is defined by itself")
            } else {
                format!("constants {} are defined by each other", quote_all(&names))
            };
            self.error("S21", message, item.span);
            for n in cycle {
                declared[n].2 = false;
            }
        }
        self.scopes.clear();
        self.constants = declared
            .into_values()
            .filter(|(.., is_sound)| *is_sound)
            .map(|(item, c, _)| (item, c))
            .collect();
    }

    /// Why a constant can't be in its `impl` block, if it can't.
    fn misplaced(&self, c: &Const) -> Option<String> {
        let owner = c.owner.as_ref()?;
        let name = c.own_name();
        if self.generic.structs.contains_key(owner) || **owner == *ARRAY {
            return Some(format!(
                "'{owner}' is generic, and a constant has one value for all: declare '{name}' \
                 outside of 'impl'"
            ));
        }
        let variants = self.result.enums.get(owner).map(|e| &e.variants);
        if variants.is_some_and(|v| v.contains_key(name)) {
            return Some(format!("'{}' is already a variant", c.name));
        }
        (self.bodies.contains_key(&*c.name)).then(|| format!("'{}' is already a function", c.name))
    }

    /// The constant of a type that `Tank::MAX` names, if it is one (D36).
    pub(super) fn member_constant(&self, owner: &str, name: &str) -> Option<BindingId> {
        // `units::MAX` is one of a module, which has to be imported (D28).
        if self.is_hidden_type(owner) || !self.has_impls(owner) {
            return None;
        }
        self.globals().get(&member_path(owner, name)).copied()
    }

    /// Finds the value of a constant, and before it those that functions it calls need.
    fn settle_constant(
        &mut self,
        n: usize,
        declared: &IndexMap<BindingId, (&'a Item, &'a Const, bool)>,
        cycles: &mut Vec<Vec<usize>>,
    ) {
        let mut stack = vec![n];
        while let Some(&n) = stack.last() {
            let (&id, &(item, c, _)) = declared.get_index(n).expect("a constant");
            if !self.pending.contains(&id) {
                stack.pop();
                continue;
            }
            self.enter_file(item);
            match known(&c.value, &Unchecked(self)) {
                Err(Unknown::Needs(other)) => {
                    let other = declared.get_index_of(&other).expect("a constant");
                    let Some(at) = stack.iter().position(|&k| k == other) else {
                        stack.push(other);
                        continue;
                    };
                    let cycle = stack.split_off(at);
                    for &k in &cycle {
                        self.pending.remove(declared.get_index(k).expect("one").0);
                    }
                    cycles.push(cycle);
                }
                value => {
                    self.pending.remove(&id);
                    if let Ok(value) = value {
                        self.result.bindings[id.0].ty = value.ty();
                        self.result.constants.insert(id, value);
                    }
                    stack.pop();
                }
            }
        }
    }

    /// Gives each constant its type, once the fields of structs have theirs, and reports
    /// those that have no value.
    pub(super) fn check_constants(&mut self) {
        for (item, c) in std::mem::take(&mut self.constants) {
            self.enter_file(item);
            self.scopes = vec![self.globals().clone()];
            let id = self.globals()[&c.name];
            self.ctx = Context::default();
            let declared = c.ty.as_ref().map(|t| self.resolve_type(t, false));
            let found = self.constant_value("S21", "a constant", &c.value, declared.as_ref());
            match found {
                Some((t, value)) => {
                    if self.has_arrays(&t) {
                        // One for all functions, which the entry point makes.
                        self.owners.insert(id, "".into());
                    }
                    self.result.bindings[id.0].ty = declared.unwrap_or(t);
                    self.result.constants.insert(id, value);
                }
                None => {
                    self.result.bindings[id.0].ty = Type::Error;
                    self.result.constants.shift_remove(&id);
                }
            }
        }
        self.scopes.clear();
        self.ctx = Context::default();
    }

    /// Whether a value of this type has an array in it.
    fn has_arrays(&self, ty: &Type) -> bool {
        let mut types = vec![ty];
        while let Some(t) = types.pop() {
            match t {
                Type::Array(..) => return true,
                Type::Struct(name) => types.extend(self.result.structs[name].fields.values()),
                _ => {}
            }
        }
        false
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
        let value = known(expr, &Unchecked(self));
        let problem = match value {
            Err(Unknown::Varies(span)) => {
                let message = format!(
                    "this isn't constant: {what} is a number, a bool, a string, an enum \
                     variant, content, or an array or a struct of them, known when the program \
                     is compiled"
                );
                Some((message, span))
            }
            Err(Unknown::Null(span)) => Some((NO_RESULT.to_owned(), span)),
            Err(Unknown::Fails(span, fault)) => Some((self.failure(fault), span)),
            Ok(_) | Err(Unknown::Wrong | Unknown::Needs(_)) => None,
        };
        if let Some((message, span)) = problem {
            self.error(rule, message, span);
            return None;
        }
        let reported = self.result.errors.len();
        self.hint = declared.cloned();
        let t = self.value(expr);
        if let Some(declared) = declared {
            self.expect(rule, &t, declared, expr.span);
        }
        // One with an error has the error type, and no value.
        let is_right =
            self.result.errors.len() == reported && declared.is_none_or(|t| !t.is_lenient());
        if !is_right || t.is_lenient() {
            return None;
        }
        if value.is_err() {
            let message = "this isn't constant: the compiler can't compute it";
            self.error(rule, message, expr.span);
        }
        Some((t, value.ok()?))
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

    /// The value of an expression, already checked, while compiling.
    pub(super) fn known(&self, expr: &Expr) -> Known {
        known(expr, &Checked(self))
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

    /// The value of the constant `name` of the file at `span`, for a function there.
    fn constant_of(&self, name: &str, span: Span) -> Option<Known> {
        let id = *self.globals[span.file as usize].get(name)?;
        (self.result.binding(id).kind == BindingKind::Const).then(|| self.value_of(id))
    }

    /// The value of a constant. One without has an error, or isn't known yet.
    pub(super) fn value_of(&self, id: BindingId) -> Known {
        let missing = if self.pending.contains(&id) {
            Unknown::Needs(id)
        } else {
            Unknown::Wrong
        };
        self.result.constants.get(&id).cloned().ok_or(missing)
    }

    pub(super) fn number_of(&self, enumeration: &str, variant: &str) -> Option<i64> {
        self.result
            .enums
            .get(enumeration)?
            .variants
            .get(variant)
            .copied()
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
                let found = match other {
                    Constant::Array(_) => "an array".to_owned(),
                    Constant::Struct { .. } | Constant::Made { .. } => "a struct".to_owned(),
                    other => a(&other.ty()),
                };
                let message = format!("an array length must be a number, found {found}");
                (message, span)
            }
            Err(Unknown::Varies(span)) => (
                "an array length must be known when the program is compiled: use a number or a \
                 constant, 'const N = …;'"
                    .to_owned(),
                span,
            ),
            Err(Unknown::Null(span)) => (NO_RESULT.to_owned(), span),
            Err(Unknown::Fails(span, fault)) => (self.failure(fault), span),
            Err(Unknown::Wrong | Unknown::Needs(_)) => return None,
        };
        self.error("S21", message, span);
        None
    }

    /// What a length such as `N * 2 + 1` comes to in a type at `span`, or `None` with an
    /// error (GRAMMAR.md D27).
    pub(super) fn calculated(&mut self, length: &Length, span: Span) -> Option<Number> {
        let known = self.length_value(length, span)?;
        match known {
            Ok(Constant::Number(n)) => Some(n),
            // It isn't a number, or has none: a length says why.
            known => self.length(known, span).map(|n| Number::Int(n.into())),
        }
    }

    fn length_value(&mut self, length: &Length, span: Span) -> Option<Known> {
        let (first, rest) = match length {
            Length::Number(n) => return Some(Ok(Constant::Number(Number::Int(*n)))),
            Length::Name(t) => {
                let name = match &t.kind {
                    TypeKind::Named { name, args } if args.is_empty() => name,
                    _ => {
                        let message = format!("{} is no number", printer::type_text(t));
                        self.error("S21", message, t.span);
                        return None;
                    }
                };
                if let Some(known) = self.outer_constant(name) {
                    return Some(known);
                }
                let size = self.length_named(name, t.span)?;
                return Some(Ok(Constant::Number(Number::Int(size.into()))));
            }
            Length::Chain(first, rest) => (first, rest),
        };
        let mut value = self.length_value(first, span)?;
        for (op, right) in rest {
            let right = self.length_value(right, span)?;
            let kind = operator(*op).expect("an operator of numbers");
            value = match (value, right) {
                (Ok(left), Ok(right)) => applied(kind, &[left, right], span),
                (Err(e), _) | (_, Err(e)) => Err(e),
            };
        }
        Some(value)
    }

    /// The constant that gives the length in a type such as `Array<T, N>`.
    pub(super) fn length_named(&mut self, name: &Str, span: Span) -> Option<u64> {
        if let Some(written) = self.outer_constant(name) {
            return self.length(written, span);
        }
        if let Some(size) = self.values_of(name, span) {
            return size;
        }
        self.error(
            "S21",
            format!("'{name}' isn't a constant: an array length is a number or a constant"),
            span,
        );
        None
    }
}

impl Checker<'_> {
    /// How many values the type `name` has, for an array with an element for each (S49).
    /// `None` if it names no type with numbers of its own; `Some(None)` is an error.
    pub(super) fn values_of(&mut self, name: &Str, span: Span) -> Option<Option<u64>> {
        if self.is_hidden_type(name) {
            return None;
        }
        if let Some(count) = Type::builtin(name).and_then(|t| id_count(&t)) {
            return Some(Some(count));
        }
        let info = self.plain_enum(name)?;
        let numbers = info.variants.values();
        let (least, most) = numbers.clone().min().zip(numbers.max())?;
        if *least < 0 {
            let message = format!("'{name}' has a variant below 0, which is no index");
            self.error("S49", message, span);
            return Some(None);
        }
        Some(u64::try_from(*most + 1).ok())
    }

    /// The enum `name` that the program declares, if its variants hold no values.
    fn plain_enum(&self, name: &Str) -> Option<&EnumInfo> {
        let holds = self.result.structs.contains_key(name);
        let info = self.result.enums.get(name);
        info.filter(|e| e.node.is_some() && !holds)
    }

    /// As [`Checker::values_of`], for a name in a constant.
    fn count_of(&self, name: &Str) -> Known {
        let count = Type::builtin(name).and_then(|t| id_count(&t));
        let most = || {
            let info = self.plain_enum(name)?;
            u64::try_from(info.variants.values().max()? + 1).ok()
        };
        match count.or_else(most) {
            Some(count) => Ok(Constant::Number(Number::Int(count.into()))),
            None => Err(Unknown::Wrong),
        }
    }
}

/// What is around the value of a constant, which is run before anything is checked.
struct Unchecked<'c, 'a>(&'c Checker<'a>);

impl<'a> Names<'a> for Unchecked<'_, 'a> {
    fn named(&self, expr: &Expr) -> Known {
        let ExprKind::Name(name) = &expr.kind else {
            return Err(Unknown::Varies(expr.span));
        };
        match self.0.outer_constant(name) {
            Some(value) => value,
            None if self.0.globals().contains_key(name) => Err(Unknown::Varies(expr.span)),
            // A type as a length, a function's name, or none at all.
            None => self.0.count_of(name),
        }
    }

    fn constant(&self, name: &str, span: Span) -> Option<Known> {
        self.0.constant_of(name, span)
    }

    fn functions(&self, name: &str, span: Span, inside: &str) -> Vec<&'a Function> {
        // In a module, a name without the module's is a built-in one (S30).
        if span.file > 0 && !name.contains("::") {
            return Vec::new();
        }
        let free = self.0.bodies.get(name).filter(|f| f.owner.is_none());
        let mut found: Vec<&Function> = free.copied().into_iter().collect();
        if let Some((owner, name)) = name.rsplit_once("::") {
            let viewer = Viewer {
                file: span.file as usize,
                function: inside,
            };
            let seen = self.0.layers.seen(owner, name, viewer);
            found.extend(seen.into_iter().map(|v| v.function));
            found.extend(self.0.written_out(owner, name).map(|(_, f)| f));
        }
        found
    }

    fn runs(&self) -> bool {
        true
    }

    fn structure(&self, name: &str) -> Option<&'a Struct> {
        self.0.declared_structs.get(name).copied()
    }

    fn number(&self, enumeration: &str, variant: &str) -> Option<i64> {
        self.0.number_of(enumeration, variant)
    }

    fn held(&self, enumeration: &str, variant: &str) -> Option<usize> {
        self.0.held_by(enumeration, variant)
    }
}

/// What is around an expression that is checked. Functions run only in constants: what
/// a program does otherwise with a value it computes is its own choice.
struct Checked<'c, 'a>(&'c Checker<'a>);

impl<'a> Names<'a> for Checked<'_, 'a> {
    fn named(&self, expr: &Expr) -> Known {
        let varies = Err(Unknown::Varies(expr.span));
        if let Some(size) = self.0.array_len(expr) {
            return Ok(Constant::Number(Number::Int(size.into())));
        }
        match self.0.result.named_binding(expr.id) {
            Some(id) if self.0.result.binding(id).kind == BindingKind::Const => self.0.value_of(id),
            Some(_) => varies,
            None if let ExprKind::Name(name) = &expr.kind => self.0.count_of(name),
            None => varies,
        }
    }

    fn constant(&self, name: &str, span: Span) -> Option<Known> {
        self.0.constant_of(name, span)
    }

    fn functions(&self, _: &str, _: Span, _: &str) -> Vec<&'a Function> {
        Vec::new()
    }

    fn runs(&self) -> bool {
        false
    }

    fn structure(&self, name: &str) -> Option<&'a Struct> {
        self.0.declared_structs.get(name).copied()
    }

    fn number(&self, enumeration: &str, variant: &str) -> Option<i64> {
        self.0.number_of(enumeration, variant)
    }

    fn held(&self, enumeration: &str, variant: &str) -> Option<usize> {
        self.0.held_by(enumeration, variant)
    }
}

impl Checker<'_> {
    /// Why a function gives a constant no value.
    fn failure(&self, fault: Fault) -> String {
        let mut library = self.program.library.iter();
        match fault {
            Fault::Varies(at) => match library.find(|(file, _)| *file == at.file) {
                Some((_, name)) => format!(
                    "this call isn't constant: a function that uses the library's '{name}' needs the \
                 program to run"
                ),
                None => format!(
                    "this call isn't constant: what the function does at {}:{} needs the program to \
                 run",
                    at.line, at.column
                ),
            },
            Fault::Endless => "this call doesn't end, or takes too long for a constant".to_owned(),
            Fault::Stops => "this call isn't constant: it stops the program".to_owned(),
            Fault::Index => "this index is outside of the array".to_owned(),
            Fault::Large => too_large(),
        }
    }
}

pub(super) fn too_large() -> String {
    format!(
        "this array is too large: with the elements of the arrays in it, one can have at most \
         {MAX_ELEMENTS}"
    )
}

pub(super) const NO_RESULT: &str = "this calculation has no result: it isn't a finite number";
