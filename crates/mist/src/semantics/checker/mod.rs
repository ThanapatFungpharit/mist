//! Semantic checker (SEMANTICS.md).
//!
//! This pass covers names and scopes (§1), types (§2–§3), functions (§4),
//! mutability (§5), references (§7.1), call-local borrow checking (§7.2),
//! built-ins (§9), `match` (§10) and recursion with `inline` (§4.1).
//!
//! Definite assignment (§6) and moves (§8) are flow analyses that build on
//! the tables produced here ([`super::flow`]).

mod calls;
mod closures;
mod collections;
mod constants;
mod coverage;
mod declarations;
mod expressions;
mod generics;
mod overloads;
mod patterns;
mod places;
mod statements;
mod traits;
mod units;

use std::collections::VecDeque;
use std::rc::Rc;

use indexmap::{IndexMap, IndexSet};
use rustc_hash::{FxHashMap, FxHashSet};

use self::expressions::ONLY_CALLED;
pub(super) use self::generics::shortened;
use self::generics::{Env, Generics};
pub(super) use self::patterns::names_in;
use self::places::Place;
use self::traits::Traits;
use self::units::UnitCall;
use super::analysis::{Analysis, Binding, BindingId, BindingKind, Captures};
use super::flow::check_flow;
use super::layers::Layers;
use super::types::Type;
use crate::graph::components;
use crate::source::{Diagnostic, Rule, Span};
use crate::syntax::ast::{
    Const, Expr, ExprKind, Function, Item, ItemKind, NodeId, Program, Struct, TypeKind, Unmarked,
};
use crate::syntax::tokens::Str;

/// Check a parsed program. Errors are collected in [`Analysis::errors`].
pub fn check(program: &Program) -> Analysis {
    let mut checker = Checker {
        program,
        result: Analysis::default(),
        scopes: Vec::new(),
        ctx: Context::default(),
        call_graph: IndexMap::new(),
        globals: vec![Scope::default(); program.files.len()],
        file: 0,
        unit_calls: Vec::new(),
        unit_bodies: IndexMap::new(),
        hint: None,
        walked: None,
        lent: None,
        env: Rc::default(),
        generic: Generics::default(),
        traits: Traits::default(),
        queue: VecDeque::new(),
        nodes: program.nodes,
        instances: 0,
        is_endless: false,
        is_collected: false,
        unsized_arrays: Vec::new(),
        element_counts: FxHashMap::default(),
        reported: FxHashSet::default(),
        continued: Vec::new(),
        owners: FxHashMap::default(),
        pending: FxHashSet::default(),
        open_defaults: VecDeque::new(),
        constants: Vec::new(),
        declared_structs: (program.items())
            .filter_map(|item| match &item.kind {
                ItemKind::Struct(s) => Some((&*s.name, s)),
                ItemKind::Enum(e) => e.data.as_ref().map(|s| (&*s.name, s)),
                _ => None,
            })
            .collect(),
        layers: Layers::of(program),
        body: "".into(),
        trying: 0,
        has_tried_error: false,
        warned: FxHashSet::default(),
        counted: FxHashMap::default(),
        chosen: FxHashMap::default(),
        on_right: FxHashMap::default(),
        bodies: (program.items())
            .filter_map(|item| match &item.kind {
                ItemKind::Function(f) => Some((&*f.name, f)),
                _ => None,
            })
            .collect(),
    };
    checker.program();
    checker.show_first_instances();
    let (mut result, continued) = (checker.result, checker.continued);
    let flow = check_flow(program, &result);
    result.errors.extend(flow);
    result.errors.retain(|e| {
        let is_in = |s: &Span| s.file == e.span.file && (s.start..s.end).contains(&e.span.start);
        !continued.iter().any(is_in)
    });
    for call in &program.unmarked {
        mark(&mut result.errors, call);
    }
    lost_aliases(program, &mut result.errors);
    // Each says the names as its file does (S30).
    for e in &mut result.errors {
        e.message = program.files[e.span.file as usize].shortened(&e.message);
    }
    result
        .errors
        .sort_by(|a, b| (a.span.start, &a.message).cmp(&(b.span.start, &b.message)));
    result.warnings.sort_by_key(|w| (w.span.file, w.span.start));
    result
}

/// Leaves out what is wrong with a type where an alias stands for it, if the alias itself
/// has an error (S15).
fn lost_aliases(program: &Program, errors: &mut Vec<Diagnostic>) {
    let mut lost: FxHashSet<&str> = FxHashSet::default();
    for item in program.items() {
        let (ItemKind::Alias(a), at) = (&item.kind, item.span) else {
            continue;
        };
        let is_inside =
            |e: &Diagnostic| e.span.file == at.file && (at.start..at.end).contains(&e.span.start);
        if errors.iter().any(is_inside) {
            lost.insert(&a.name);
        }
    }
    let uses = program
        .aliased
        .iter()
        .filter(|(_, name)| lost.contains(&**name));
    let uses: FxHashSet<(u32, usize)> = uses.map(|(at, _)| (at.file, at.start)).collect();
    errors.retain(|e| !uses.contains(&(e.span.file, e.span.start)));
}

/// Puts the missing `::` in the place of what comes of it, if `call` is about a
/// function and not a variable of the same name (D27).
fn mark(errors: &mut Vec<Diagnostic>, call: &Unmarked) {
    let is_function = |e: &Diagnostic| {
        (e.span.file, e.span.start, e.span.end) == (call.name.file, call.name.start, call.name.end)
            && e.message.contains(ONLY_CALLED)
    };
    if !errors.iter().any(is_function) {
        return;
    }
    // Also what is around it, such as a call that now has an argument too many.
    errors.retain(|e| {
        let is_inside = (call.name.start..call.end.end).contains(&e.span.start);
        let is_around = e.span.start <= call.name.start && call.end.end <= e.span.end;
        e.span.file != call.name.file || !(is_inside || is_around)
    });
    errors.push(call.error.clone());
}

type Scope = FxHashMap<Str, BindingId>;

struct Checker<'a> {
    program: &'a Program,
    result: Analysis,
    scopes: Vec<Scope>,
    ctx: Context,
    call_graph: IndexMap<Str, IndexSet<Str>>,
    /// Constants, links, remote processors and exposed variables, visible in
    /// every function of a file (S21, S30, MINDUSTRY.md W1, W6, W7).
    globals: Vec<Scope>,
    /// The file being checked.
    file: usize,
    unit_calls: Vec<UnitCall>,
    /// The type that the next expression checked should have, if it is known.
    hint: Option<Type>,
    /// What the loop that is checked goes over (MINDUSTRY.md W14).
    walked: Option<NodeId>,
    /// The right side of an operator, which is borrowed without a `&` (S45).
    lent: Option<NodeId>,
    /// Each checked body by its function's name, `""` for the entry point.
    unit_bodies: IndexMap<Str, Context>,
    /// What the type parameters in scope stand for (S29).
    env: Rc<Env>,
    generic: Generics<'a>,
    traits: Traits<'a>,
    /// Instances whose bodies are still to be checked.
    queue: VecDeque<(&'a Item, Rc<Env>)>,
    /// The first id free for the nodes of another instance.
    nodes: u32,
    /// How many instances of functions and structs were made.
    instances: usize,
    /// Whether it was reported that there are too many.
    is_endless: bool,
    /// Whether every declaration is collected.
    is_collected: bool,
    /// The arrays of structs in declarations, with where they are written and what is
    /// around them: they are checked once structs have their fields.
    unsized_arrays: Vec<(Type, Span, Rc<Env>)>,
    /// How many elements the arrays in a value of each struct have together.
    element_counts: FxHashMap<Str, u64>,
    /// What was reported in instances: each finds the same mistake again.
    reported: FxHashSet<(Span, Rule)>,
    /// What was to go on with the value of the statement before it (D5): what is
    /// wrong with it as a statement of its own says nothing.
    continued: Vec<Span>,
    /// The body that declares each variable, `""` for the entry point.
    owners: FxHashMap<BindingId, Str>,
    /// Constants whose value isn't known yet.
    pending: FxHashSet<BindingId>,
    /// Structs with defaults of fields that are still to be checked, by name.
    open_defaults: VecDeque<(Str, &'a Struct, Rc<Env>)>,
    /// Those that are still to be checked, once everything has its type.
    constants: Vec<(&'a Item, &'a Const)>,
    /// Every struct, for the literals in constants.
    declared_structs: FxHashMap<&'a str, &'a Struct>,
    /// Every function, for those that constants call.
    bodies: FxHashMap<&'a str, &'a Function>,
    /// Which functions of a type each file sees (S52).
    layers: Layers<'a>,
    /// The function that is checked, as it is declared, or `""`.
    body: Str,
    /// How many checks are around that only find out a type: they report nothing.
    trying: usize,
    has_tried_error: bool,
    /// Where the warnings are.
    warned: FxHashSet<Span>,
    /// The elements that a `for i, x in …` names, with the name of the index.
    counted: FxHashMap<BindingId, Str>,
    /// Which version of a function a call means, found where that was tried: chains of
    /// calls would otherwise take twice as long for each. `None` if none fits.
    chosen: FxHashMap<NodeId, Option<usize>>,
    /// The same for operators that may belong to the type on the right: that type.
    on_right: FxHashMap<NodeId, Type>,
}

/// The function a body belongs to.
struct Enclosing {
    name: Str,
    returns: Type,
}

/// A loop around what is checked.
#[derive(Debug)]
struct Around {
    label: Option<Str>,
    node: NodeId,
    /// For a `loop`: what its value is wanted as, and what each `break` gives (S39).
    gives: Option<Gives>,
}

type Gives = (Option<Type>, Vec<(Type, Span)>);

/// Per-body state.
#[derive(Default)]
struct Context {
    /// `None` for the entry point.
    function: Option<Enclosing>,
    /// The loops around, outermost first.
    loops: Vec<Around>,
    calls: IndexSet<Str>,
    /// Arrays that enclosing `for` loops iterate over (S17).
    iterated: Vec<Place>,
    /// The function declares a reference return type, already reported:
    /// returning a reference is then not reported again (S15).
    ref_return: bool,
    /// The unit the enclosing `ubind` block binds (MINDUSTRY.md W5).
    bound: Option<BindingId>,
    /// Whether the body has a `ubind` block.
    binds: bool,
    /// Parameters the body controls as its bound unit.
    controls: IndexSet<BindingId>,
    /// What the enclosing `draw` block draws on (MINDUSTRY.md W12).
    canvas: Option<BindingId>,
    /// Whether the body has a `draw` block.
    draws: bool,
    /// Whether it has a search, and whether a loop over what one found is around
    /// (MINDUSTRY.md W14).
    searches: bool,
    searching: bool,
    /// Names whose `ubind` or `draw` block in this body has ended, and their types.
    ended: IndexMap<Str, Type>,
    /// How many method calls the current expression is a receiver or an argument
    /// of, in the chains around it (GRAMMAR.md D16).
    method_depth: usize,
    /// The variables of bodies further out that a closure uses (S32).
    captures: Captures,
    /// Whether what is checked never runs in this instance of a generic function.
    is_unused: bool,
    /// Whether it is a closure whose result follows from its body.
    has_open_result: bool,
}

impl<'a> Checker<'a> {
    /// Reports an error against the rule the docs give at `rule`.
    fn error(&mut self, rule: Rule, message: impl Into<String>, span: Span) {
        if self.trying > 0 {
            self.has_tried_error = true;
            return;
        }
        let mut message = message.into();
        if let Some(instance) = &self.env.instance {
            if !self.reported.insert((span, rule)) {
                return;
            }
            message += &format!(" (in '{}')", shortened(instance));
        }
        let error = Diagnostic::new(rule, message, self.told_at(span));
        // Two places in the library may be one in the program.
        if self.env.instance.is_none() || !self.result.errors.contains(&error) {
            self.result.errors.push(error);
        }
    }

    /// Warns once about what is at `span`, in however many instances it is (S29).
    fn warn(&mut self, rule: Rule, message: String, span: Span) {
        if self.trying == 0 && !self.program.is_library(span.file) && self.warned.insert(span) {
            let warning = Diagnostic::new(rule, message, span);
            self.result.warnings.push(warning);
        }
    }

    /// Reports an error about `name`, unless that is of a module that couldn't be
    /// read: only the import is then wrong (S15).
    fn error_about(&mut self, name: &str, rule: Rule, message: impl Into<String>, span: Span) {
        if !self.program.is_missing(name) {
            self.error(rule, message, span);
        }
    }

    /// Whether a module that this file imports couldn't be read: it may have had what a
    /// type lacks here (S15, S52).
    fn has_lost_import(&self) -> bool {
        let mut imports = self.program.files[self.file].imports.values();
        !self.program.missing.is_empty() && imports.any(|m| self.program.missing.contains(m))
    }

    fn program(&mut self) {
        self.modules();
        self.processors();
        self.collect_declarations();
        for item in self.program.items() {
            self.enter_file(item);
            match &item.kind {
                ItemKind::Function(f) if f.generics.params.is_empty() => self.function(item, f),
                _ => {}
            }
        }
        self.file = 0;

        // Top-level statements: the entry point (GRAMMAR D6). Functions can't
        // see these bindings (SEMANTICS.md S2).
        self.ctx = Context::default();
        self.scopes = vec![self.globals().clone(), Scope::default()];
        for stmt in self.program.statements() {
            self.statement(stmt);
        }
        self.leave_body("".into());
        self.check_instances();

        if !self.trace_results() {
            return;
        }
        self.check_recursion();
        self.pass_captures();
        self.check_unit_binding();
    }

    // Functions (§4).

    fn function(&mut self, item: &'a Item, f: &'a Function) {
        // One declared twice has no signature, but its body is checked as well.
        let own = self.result.functions.get(&f.name);
        let own = own.filter(|sig| sig.node == Some(item.id));
        let is_twice = own.is_none();
        let (params, returns) = match own {
            Some(sig) => (sig.params.clone(), sig.returns.clone()),
            None => self.lost_signature(f),
        };
        self.body = self.result.declared_function(&f.name).clone();
        self.ctx = Context {
            function: Some(Enclosing {
                name: f.name.clone(),
                returns: returns.clone(),
            }),
            ref_return: f
                .return_type
                .as_ref()
                .is_some_and(|t| matches!(t.kind, TypeKind::Ref { .. })),
            ..Context::default()
        };
        self.scopes = vec![self.outer_scope(), Scope::default()];
        for (p, (_, ty)) in f.params.iter().zip(params) {
            self.declare(
                p.id,
                Binding {
                    name: p.name.clone(),
                    ty,
                    kind: BindingKind::Param,
                    mutable: false,
                    declared_without_value: false,
                    node: p.id,
                    span: p.span,
                },
            );
        }
        self.hint = Some(returns.clone());
        let body = self.block(&f.body, true);
        let span = f.body.tail.as_ref().map_or(f.body.span, |t| t.span);
        self.expect_with("SEMANTICS.md §4", &body, &returns, span, || {
            if body == Type::Unit {
                format!(
                    "function '{}' must return {} on every path",
                    f.name,
                    a(&returns)
                )
            } else {
                format!(
                    "function '{}' returns {}, but its body has type {body}",
                    f.name,
                    a(&returns)
                )
            }
        });
        self.body = "".into();
        if is_twice {
            return;
        }
        self.call_graph
            .insert(f.name.clone(), std::mem::take(&mut self.ctx.calls));
        self.leave_body(f.name.clone());
    }

    /// What a function that is declared twice takes and gives, as far as that is known:
    /// what is wrong with it is reported where it is collected.
    fn lost_signature(&mut self, f: &'a Function) -> (Vec<(Str, Type)>, Type) {
        let found = self.tried_with(|c| {
            let params = f.params.iter();
            let params = params.map(|p| (p.name.clone(), c.resolve_type(&p.ty, true)));
            let params = params.collect();
            let returns = match &f.return_type {
                Some(t) if matches!(t.kind, TypeKind::Function { .. }) => Type::Error,
                Some(t) => c.resolve_type(t, false),
                None => Type::Unit,
            };
            (params, returns)
        });
        found.0
    }

    /// What `check` finds, without reporting anything, and whether something is wrong.
    fn tried_with<T>(&mut self, check: impl FnOnce(&mut Self) -> T) -> (T, bool) {
        let before = std::mem::replace(&mut self.has_tried_error, false);
        self.trying += 1;
        let found = check(self);
        self.trying -= 1;
        let has_error = std::mem::replace(&mut self.has_tried_error, before);
        (found, has_error)
    }

    /// Declares something that a check may ask for first and any after it finds: what is
    /// wrong with that is said once, also where the first is only tried.
    fn made_once<T>(&mut self, make: impl FnOnce(&mut Self) -> T) -> T {
        let trying = std::mem::take(&mut self.trying);
        let made = make(self);
        self.trying = trying;
        made
    }

    fn leave_body(&mut self, name: Str) {
        self.unit_bodies.insert(name, std::mem::take(&mut self.ctx));
    }

    /// Find call-graph cycles: the functions that are recursive (DOCS.md §7.3).
    fn check_recursion(&mut self) {
        let graph: Vec<Vec<usize>> = self
            .call_graph
            .values()
            .map(|calls| {
                calls
                    .iter()
                    .filter_map(|callee| self.call_graph.get_index_of(callee))
                    .collect()
            })
            .collect();
        for component in components(&graph) {
            if component.len() == 1 && !graph[component[0]].contains(&component[0]) {
                continue;
            }
            let mut names: Vec<Str> = component
                .iter()
                .map(|&n| self.call_graph.get_index(n).expect("a function").0.clone())
                .collect();
            // A function that a call gives is one of the others (S48).
            names.retain(|name| self.result.functions.contains_key(name));
            names.sort();
            self.result.recursive.extend(names);
        }
    }

    // Scopes (§1.2).

    /// Bind a name in the current scope, declared by `node`.
    fn declare(&mut self, node: NodeId, binding: Binding) -> BindingId {
        let name = binding.name.clone();
        let id = self.bind(binding);
        self.result.declared.insert(node, id);
        let owner = self.ctx.function.as_ref().map(|f| f.name.clone());
        self.owners.insert(id, owner.unwrap_or_default());
        self.scopes
            .last_mut()
            .expect("a body has scopes")
            .insert(name, id);
        id
    }

    fn bind(&mut self, binding: Binding) -> BindingId {
        self.result.bindings.push(binding);
        BindingId(self.result.bindings.len() - 1)
    }

    fn lookup(&self, name: &str) -> Option<BindingId> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name).copied())
    }

    // Type helpers.

    fn record(&mut self, node: NodeId, t: Type) -> Type {
        self.result.types.insert(node, t.clone());
        t
    }

    /// Report a value of a type that isn't the expected one.
    fn expect(&mut self, rule: Rule, actual: &Type, expected: &Type, span: Span) {
        self.expect_with(rule, actual, expected, span, || {
            format!("expected {}, found {}", a(expected), a(actual))
        });
    }

    fn expect_with(
        &mut self,
        rule: Rule,
        actual: &Type,
        expected: &Type,
        span: Span,
        message: impl FnOnce() -> String,
    ) {
        let fits = actual.is_lenient()
            || expected.is_lenient()
            || actual == expected
            || (*actual == Type::Null && expected.is_nullable());
        if !fits {
            self.error(rule, message(), span);
        }
    }

    /// The common type of several branches (§3.3).
    fn join(&mut self, types: &[(Type, Span)], what: &str) -> Type {
        let mut result = Type::Never;
        for (t, span) in types {
            match (&result, t) {
                (_, Type::Never) => {}
                (Type::Never | Type::Error, _) => result = t.clone(),
                (_, Type::Error) => {}
                (r, t) if r != t => {
                    self.error(
                        "SEMANTICS.md §3.3",
                        format!("{what} have different types: {} and {}", a(r), a(t)),
                        *span,
                    );
                    return Type::Error;
                }
                _ => {}
            }
        }
        result
    }

    /// Checks the arguments of a call that has an error already (S15).
    fn check_all(&mut self, exprs: &'a [Expr]) {
        for e in exprs.iter().map(Expr::given) {
            match &e.kind {
                ExprKind::Closure(c) => {
                    self.closure(e, c, None);
                }
                // It might have been for a parameter that takes a text.
                ExprKind::Format(_) => self.printed(e),
                _ => {
                    self.argument_type(e, None, &mut Vec::new());
                }
            }
        }
    }
}

/// The type that several values have in common, as far as those checked say: what the next
/// is expected to be, so that `[Option::Some(1), Option::None]` needs no more (S29).
fn settled_by(types: &[(Type, Span)]) -> Option<Type> {
    let says = |t: &&Type| !t.is_lenient() && **t != Type::Null;
    types.iter().map(|(t, _)| t).find(says).cloned()
}

/// `'a', 'b'`.
fn quote_all<S: AsRef<str>>(names: &[S]) -> String {
    let quoted: Vec<String> = names.iter().map(|n| format!("'{}'", n.as_ref())).collect();
    quoted.join(", ")
}

/// `a number`, `an Item`, `'()'`.
fn a(t: &Type) -> String {
    let text = t.to_string();
    if matches!(t, Type::Closure(_)) {
        return "a function".to_owned();
    }
    if matches!(t, Type::Unit | Type::Never) {
        return format!("'{text}'");
    }
    // `Unit` and `UnitType` start with the sound of "you".
    let vowel = text.starts_with(['a', 'e', 'i', 'o', 'u', 'A', 'E', 'I', 'O', 'U'])
        && !text.starts_with("Unit");
    format!("{} {text}", if vowel { "an" } else { "a" })
}
