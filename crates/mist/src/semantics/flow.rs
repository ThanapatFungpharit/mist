//! Definite assignment and moves (SEMANTICS.md S10 and S12).
//!
//! A forward data-flow pass over a type-checked program. A binding holds a
//! value once it is declared with one, or assigned, and stops holding it when
//! a move takes the value away. Every use needs a value on every path.

use rustc_hash::{FxHashMap, FxHashSet};

use super::analysis::{Analysis, BindingId, BindingKind, FunctionSig, Resolved};
use super::checker::{names_in, shortened};
use super::types::Type;
use crate::bits::BitSet;
use crate::source::{Diagnostic, Rule, Span};
use crate::syntax::ast::{
    AssignOp, BinaryOp, Block, Closure, Expr, ExprKind, Function, NodeId, Pattern, Program, Stmt,
    StmtKind, Target, UnaryOp,
};
use crate::syntax::tokens::Str;

/// Check definite assignment and moves (S10, S12) on a typed program.
pub fn check_flow(program: &Program, analysis: &Analysis) -> Vec<Diagnostic> {
    let mut flow = Flow {
        analysis,
        errors: Vec::new(),
        state: Some(State::default()),
        loops: Vec::new(),
        viewed: Vec::new(),
        declared: BitSet::new(),
        move_sites: FxHashMap::default(),
        reported_loop_moves: FxHashSet::default(),
        outside: None,
        instance: None,
        library: program.library.iter().map(|(file, _)| *file).collect(),
        reported: FxHashSet::default(),
    };
    for (_, f) in program.functions() {
        flow.instance = (analysis.declared_function(&f.name) != &f.name).then(|| f.name.clone());
        flow.body(f);
    }
    flow.instance = None;
    flow.reset();
    for stmt in program.statements() {
        flow.stmt(stmt);
    }
    flow.errors
}

/// What holds at a point of the program, as sets of bindings.
#[derive(Clone, Default)]
struct State {
    /// Those that hold a value on every path reaching this point.
    must: BitSet,
    /// Those assigned on at least one such path, used to assign an immutable
    /// `let x: T;` only once.
    may: BitSet,
    /// Those moved on at least one such path, used to word errors.
    moved: BitSet,
}

/// The state after two paths meet. `None` is an unreachable path, which joins
/// as the identity.
fn join(a: Option<State>, b: Option<State>) -> Option<State> {
    let (Some(mut a), Some(b)) = (a.clone(), b.clone()) else {
        return a.or(b);
    };
    a.must.intersect_with(&b.must);
    a.may.union_with(&b.may);
    a.moved.union_with(&b.moved);
    Some(a)
}

struct Loop {
    node: NodeId,
    /// Bindings declared outside the loop.
    outer: BitSet,
    /// Whether its condition is what runs, in which a jump is about the loop around.
    is_in_condition: bool,
    entry: Option<State>,
    breaks: Option<State>,
    continues: Option<State>,
}

struct Flow<'a> {
    analysis: &'a Analysis,
    errors: Vec<Diagnostic>,
    state: Option<State>,
    loops: Vec<Loop>,
    /// What the variables of the `for` loops around refer to (S17).
    viewed: Vec<BindingId>,
    /// Bindings declared so far in the current body.
    declared: BitSet,
    /// Where each binding was last moved.
    move_sites: FxHashMap<BindingId, Span>,
    reported_loop_moves: FxHashSet<Span>,
    /// The bindings declared outside the closure being checked (S32).
    outside: Option<BitSet>,
    /// The instance of a generic function that is checked (S29).
    instance: Option<Str>,
    library: Vec<u32>,
    /// What was reported in instances: each finds the same mistake again.
    reported: FxHashSet<(Span, Rule)>,
}

impl Flow<'_> {
    fn error(&mut self, rule: Rule, message: impl Into<String>, span: Span) {
        let mut message = message.into();
        if let Some(instance) = &self.instance {
            if !self.reported.insert((span, rule)) {
                return;
            }
            message += &format!(" (in '{}')", shortened(instance));
        }
        self.errors.push(Diagnostic::new(rule, message, span));
    }

    /// The binding `name` refers to, if it can be without a value: a link
    /// always holds its block (MINDUSTRY.md W1), and an exposed variable is
    /// never uninitialized or moved: it is the processor's (W6).
    fn binding(&self, name: NodeId) -> Option<BindingId> {
        self.analysis.named_binding(name).filter(|&b| {
            !matches!(
                self.analysis.binding(b).kind,
                BindingKind::Link | BindingKind::Remote | BindingKind::Expose | BindingKind::Const
            )
        })
    }

    fn moves(&self, expr: &Expr) -> bool {
        self.analysis
            .types
            .get(&expr.id)
            .is_some_and(|t| !t.is_lenient() && !t.is_copy())
    }

    // Bodies.

    fn reset(&mut self) {
        self.state = Some(State::default());
        self.loops.clear();
        self.declared.clear();
    }

    fn body(&mut self, f: &Function) {
        self.reset();
        for p in &f.params {
            self.declare(p.id, true);
        }
        self.block(&f.body, true);
    }

    // Bindings.

    /// Declare what `node` binds, if it was checked.
    fn declare(&mut self, node: NodeId, assigned: bool) {
        let Some(&BindingId(b)) = self.analysis.declared.get(&node) else {
            return;
        };
        self.declared.insert(b);
        let Some(state) = &mut self.state else {
            return;
        };
        // A loop body declares its bindings afresh on each iteration.
        state.may.remove(b);
        state.moved.remove(b);
        if assigned {
            state.must.insert(b);
        } else {
            state.must.remove(b);
        }
    }

    /// Declare what a pattern names.
    fn declare_names(&mut self, pattern: &Pattern) {
        for p in names_in(pattern) {
            self.declare(p.id, true);
        }
    }

    /// Whether a pattern names a part of a move type.
    fn takes_parts(&self, pattern: &Pattern) -> bool {
        names_in(pattern).any(|p| {
            let bound = self.analysis.declared.get(&p.id);
            bound.is_some_and(|b| {
                let t = &self.analysis.binding(*b).ty;
                !t.is_lenient() && !t.is_copy()
            })
        })
    }

    /// A use of a binding's value: it must hold one.
    fn read(&mut self, name: NodeId, span: Span) -> Option<BindingId> {
        let id = self.binding(name)?;
        self.read_binding(id, span)
    }

    fn read_binding(&mut self, id: BindingId, span: Span) -> Option<BindingId> {
        let b = id.0;
        let Some(state) = &mut self.state else {
            return Some(id);
        };
        if state.must.contains(b) {
            return Some(id);
        }
        let binding = self.analysis.binding(id);
        if self.library.contains(&binding.span.file) {
            return Some(id); // it knows what it does
        }
        let name = &binding.name;
        let message = if state.moved.contains(b) {
            let hint = if state.may.contains(b) || !binding.declared_without_value {
                " (assign it a new value first)".to_owned()
            } else {
                String::new()
            };
            format!(
                "'{name}' is used after it was moved{hint}; to keep it, move 'copy(&{name})' instead"
            )
        } else if !binding.declared_without_value {
            // Only the condition of a `repeat` is reached without its body's `let`s.
            format!("'{name}' may have no value here: a 'continue' can skip its 'let'")
        } else if state.may.contains(b) {
            format!("variable '{name}' may be unassigned here")
        } else {
            format!("variable '{name}' is used before it is assigned")
        };
        // Report each binding once on a path (S15).
        state.must.insert(b);
        state.moved.remove(b);
        self.error("S10", message, span);
        Some(id)
    }

    fn take(&mut self, b: BindingId, span: Span) {
        if self.viewed.contains(&b) {
            let name = &self.analysis.binding(b).name;
            return self.error(
                "S17",
                format!("cannot move '{name}' while a 'for' loop iterates over it"),
                span,
            );
        }
        if self.outside.as_ref().is_some_and(|o| o.contains(b.0)) {
            let name = &self.analysis.binding(b).name;
            let message = format!(
                "cannot move '{name}' in a closure, which may run again; use 'copy(&{name})'"
            );
            return self.error("S32", message, span);
        }
        if let Some(state) = &mut self.state {
            state.must.remove(b.0);
            state.moved.insert(b.0);
            self.move_sites.insert(b, span);
        }
    }

    fn assign(&mut self, name: NodeId, span: Span) {
        let Some(id) = self.binding(name) else {
            return;
        };
        let b = id.0;
        let binding = self.analysis.binding(id);
        let Some(state) = &mut self.state else {
            return;
        };
        let mut problem = None;
        if binding.declared_without_value && !binding.mutable {
            if self.loops.iter().any(|l| l.outer.contains(b)) {
                problem = Some(
                    "is assigned in a loop, which could assign it more than once (declare it \
                     with 'let mut')",
                );
            } else if state.may.contains(b) {
                problem = Some(if state.must.contains(b) {
                    "is already assigned (declare it with 'let mut')"
                } else {
                    "may already be assigned (declare it with 'let mut')"
                });
            }
        }
        state.must.insert(b);
        state.may.insert(b);
        state.moved.remove(b);
        if let Some(problem) = problem {
            self.error(
                "S10",
                format!("immutable variable '{}' {problem}", binding.name),
                span,
            );
        }
    }

    // Statements.

    fn stmt(&mut self, stmt: &Stmt) {
        match &stmt.kind {
            StmtKind::Let(l) => {
                if let Some(value) = &l.value {
                    self.expr(value, true);
                }
                let assigned = l.value.is_some() || self.analysis.null_init.contains(&stmt.id);
                self.declare(stmt.id, assigned);
            }
            StmtKind::Destructure(d) => {
                self.expr(&d.value, true);
                if let Some(otherwise) = &d.otherwise {
                    let matched = self.state.clone();
                    self.block(otherwise, true);
                    self.state = matched;
                }
                self.declare_names(&d.pattern);
            }
            StmtKind::Assign { target, value, .. } if self.operator(stmt.id).is_some() => {
                // `a = a + b`, but `b` runs first (S45).
                self.expr(value, self.takes(stmt.id, 1, value));
                let takes = self.takes(stmt.id, 0, target);
                self.expr(target, takes);
                if takes && matches!(target.kind, ExprKind::Name(_)) {
                    self.assign(target.id, target.span);
                }
            }
            StmtKind::Assign { target, op, value } => {
                self.expr(value, true);
                if matches!(target.kind, ExprKind::Name(_)) && *op == AssignOp::Assign {
                    self.assign(target.id, target.span);
                } else {
                    // `x += e`, `x.f = e` and `a[i] = e` need `x` assigned
                    // (S10).
                    self.expr(target, false);
                }
            }
            StmtKind::AssignParts { targets, value } => {
                self.expr(value, true);
                for place in targets.iter().flat_map(Target::places) {
                    if matches!(place.kind, ExprKind::Name(_)) {
                        self.assign(place.id, place.span);
                    } else {
                        self.expr(place, false);
                    }
                }
            }
            StmtKind::Return(value) => {
                if let Some(value) = value {
                    self.expr(value, true);
                }
                self.state = None;
            }
            StmtKind::Break { value, .. } => {
                if let Some(value) = value {
                    self.expr(value, true);
                }
                let state = self.state.take();
                if let Some(l) = self.target(stmt) {
                    l.breaks = join(l.breaks.take(), state);
                }
            }
            StmtKind::Continue(_) => {
                let state = self.state.take();
                if let Some(l) = self.target(stmt) {
                    l.continues = join(l.continues.take(), state);
                }
            }
            StmtKind::Expr { expr, .. } => self.expr(expr, true),
        }
    }

    fn block(&mut self, block: &Block, consume: bool) {
        for stmt in &block.statements {
            self.stmt(stmt);
        }
        if let Some(tail) = &block.tail {
            self.expr(tail, consume);
        }
    }

    // Expressions.

    /// Visit an expression. With `consume`, its value is used by value: a
    /// place with a move type is moved (S12).
    fn expr(&mut self, expr: &Expr, consume: bool) {
        let consume = consume && !self.is_shown(expr);
        match &expr.kind {
            ExprKind::Name(_) => {
                let read = self.read(expr.id, expr.span);
                if let Some(id) = read {
                    self.use_function(id, expr.span);
                }
                if let Some(b) = read.filter(|_| consume && self.moves(expr)) {
                    self.take(b, expr.span);
                }
            }
            ExprKind::Number(_)
            | ExprKind::Str(_)
            | ExprKind::Bool(_)
            | ExprKind::Null
            | ExprKind::Unit
            | ExprKind::Constant(_)
            | ExprKind::Variant { .. }
            | ExprKind::Path(_) => {}
            ExprKind::Struct { fields, base, .. } => {
                for f in fields {
                    self.expr(&f.value, true);
                }
                if let Some(base) = base {
                    // It is moved if a part that it gives is (S37).
                    let moves = match self.analysis.types.get(&expr.id) {
                        Some(Type::Struct(name)) => {
                            let all = self.analysis.structs[name].fields.iter();
                            all.filter(|(n, _)| !fields.iter().any(|f| f.name == **n))
                                .any(|(_, t)| !t.is_lenient() && !t.is_copy())
                        }
                        _ => false,
                    };
                    self.expr(base, moves);
                }
            }
            ExprKind::Array(items) | ExprKind::Tuple(items) | ExprKind::Format(items) => {
                for e in items {
                    self.expr(e, true);
                }
            }
            ExprKind::Call { callee, args } if !matches!(callee.kind, ExprKind::Field { .. }) => {
                self.call(expr, callee, args);
            }
            ExprKind::ArrayRepeat { value, .. } => self.expr(value, false),
            ExprKind::Named { value, .. } => self.expr(value, consume),
            ExprKind::Unary { operand, .. } if self.operator(expr.id).is_some() => {
                self.expr(operand, self.takes(expr.id, 0, operand));
            }
            ExprKind::Unary { op, operand } => {
                // Borrowing a place doesn't move it, but a temporary value
                // takes what it is made of, as in `&{ x }` (S12). Other
                // operators take copy types.
                let temporary = *op == UnaryOp::Borrow && !operand.is_place();
                self.expr(operand, temporary);
                if *op == UnaryOp::Deref && consume && self.moves(expr) {
                    self.move_out(expr);
                }
            }
            ExprKind::Binary { .. } => self.binary(expr),
            ExprKind::Field { .. } | ExprKind::Index { .. } | ExprKind::Call { .. } => {
                self.postfix(expr, consume);
            }
            ExprKind::Slice { target, ends, .. } => {
                self.expr(target, false);
                for end in ends.iter().flatten() {
                    self.expr(end, false);
                }
            }
            ExprKind::Closure(c) => self.closure(expr, c),
            ExprKind::Block(b) => self.block(b, consume),
            ExprKind::If(i) => {
                self.expr(&i.condition, false);
                let before = self.state.clone();
                self.block(&i.then, consume);
                let after = std::mem::replace(&mut self.state, before);
                if let Some(otherwise) = &i.otherwise {
                    self.expr(otherwise, consume);
                }
                self.state = join(after, self.state.take());
            }
            ExprKind::Bind(b) => {
                self.expr(&b.target, false);
                let before = self.state.clone();
                self.declare(expr.id, true);
                self.block(&b.body, true);
                let after = std::mem::replace(&mut self.state, before);
                if let Some(otherwise) = &b.otherwise {
                    self.block(otherwise, true);
                }
                self.state = join(after, self.state.take());
            }
            ExprKind::Draw(d) => {
                self.expr(&d.display, false);
                self.declare(expr.id, true);
                self.block(&d.body, true);
            }
            ExprKind::Match {
                scrutinee, arms, ..
            } => {
                // Naming a part that can't be copied takes all of the value (S34).
                let mut patterns = arms.iter().flat_map(|arm| &arm.patterns);
                let takes = patterns.any(|p| self.takes_parts(p));
                self.expr(scrutinee, takes);
                if arms.is_empty() {
                    return;
                }
                let mut before = self.state.take();
                let mut result = None;
                for arm in arms {
                    self.state = before.clone();
                    arm.patterns.iter().for_each(|p| self.declare_names(p));
                    if let Some(guard) = &arm.guard {
                        self.expr(guard, false);
                        // The arms after it may come before or after the guard.
                        before = join(before, self.state.clone());
                    }
                    self.expr(&arm.body, consume);
                    result = join(result, self.state.take());
                }
                self.state = result;
            }
            ExprKind::While {
                condition, body, ..
            } => {
                self.enter_loop(expr.id);
                self.loop_condition(condition);
                let tested = self.state.clone();
                self.block(body, true);
                self.leave_checked_first(tested);
            }
            ExprKind::Loop { body, .. } => {
                self.enter_loop(expr.id);
                self.block(body, true);
                let continues = self.current_loop().continues.clone();
                let back = join(self.state.take(), continues);
                self.state = self.leave_loop(back).breaks;
            }
            ExprKind::For(node) => {
                // What has a method `next` is the loop's own (S46).
                self.expr(&node.iterable, self.operator(expr.id).is_some());
                self.enter_loop(expr.id);
                self.declare(expr.id, true);
                if let Some(index) = &node.index {
                    self.declare(index.id, true);
                }
                let outer = self.viewed.len();
                self.viewed.extend(self.viewed_by(expr.id, &node.iterable));
                self.block(&node.body, true);
                self.viewed.truncate(outer);
                let entry = self.current_loop().entry.clone();
                self.leave_checked_first(entry);
            }
            ExprKind::Repeat {
                body, condition, ..
            } => {
                self.enter_loop(expr.id);
                self.block(body, true);
                // `continue` jumps to the condition; the body runs at least
                // once.
                let continues = self.current_loop().continues.clone();
                self.state = join(self.state.take(), continues);
                self.loop_condition(condition);
                let left = self.leave_loop(self.state.clone());
                self.state = join(self.state.take(), left.breaks);
            }
        }
    }

    /// A closure's body runs any number of times, or never, while the variables that it
    /// uses hold what they do where it is written (S32).
    fn closure(&mut self, expr: &Expr, c: &Closure) {
        let Some(info) = self.analysis.closures.get(&expr.id) else {
            return;
        };
        for &id in info.uses.keys() {
            // Those of a function further out are what it was given itself (S47).
            if self.declared.contains(id.0) {
                self.read_binding(id, expr.span);
            }
        }
        let before = self.state.clone();
        let loops = std::mem::take(&mut self.loops);
        let outside = self.outside.replace(self.declared.clone());
        for p in &c.params {
            self.declare(p.id, true);
        }
        self.expr(&c.body, true);
        self.outside = outside;
        self.loops = loops;
        self.state = before;
    }

    /// The function in the variable `id` is called or given to another: what it uses of
    /// the variables of this body holds a value (S47).
    fn use_function(&mut self, id: BindingId, span: Span) {
        let Type::Closure(name) = &self.analysis.binding(id).ty else {
            return;
        };
        let captures = self.analysis.captures.get(name);
        for &used in captures.into_iter().flat_map(|c| c.keys()) {
            if self.declared.contains(used.0) {
                self.read_binding(used, span);
            }
        }
    }

    /// Whether `expr` is a place whose value is printed by a function that borrows it
    /// (S53).
    fn is_shown(&self, expr: &Expr) -> bool {
        let sig = (self.analysis.shows.get(&expr.id)).and_then(|f| self.analysis.signature(f));
        let is_lent = sig.is_some_and(|s| matches!(s.params[0].1, Type::Ref { .. }));
        is_lent && expr.is_place()
    }

    /// The arguments of a call, but for the receiver of a method.
    fn call(&mut self, expr: &Expr, callee: &Expr, args: &[Expr]) {
        let sig = match self.analysis.names.get(&callee.id) {
            Some(Resolved::Function(name)) => self.analysis.signature(name),
            _ => None,
        };
        if let Some(&id) = self.analysis.given.get(&callee.id) {
            self.use_function(id, callee.span);
        }
        let is_method = matches!(callee.kind, ExprKind::Field { .. });
        for (i, e) in args.iter().enumerate() {
            // A value given where a reference is due lacks its `&`, which is
            // reported already: it isn't moved too (S15).
            let at = self.analysis.parameter_of(expr.id, i);
            let at = at.saturating_add(usize::from(is_method));
            let param = sig.and_then(|s| s.params.get(at));
            let lent = matches!(param, Some((_, Type::Ref { .. })));
            self.expr(e.given(), !lent);
        }
        // `stop()`: nothing runs after it.
        let operation = self.analysis.operations.get(&expr.id);
        if operation.is_some_and(|op| op.returns == Type::Never) {
            self.state = None;
        }
    }

    /// A chain such as `a.b[i].c()`, visited without recursing down it
    /// (GRAMMAR.md D16): its innermost operand first, then each index and each
    /// method's arguments, innermost first.
    fn postfix(&mut self, expr: &Expr, consume: bool) {
        // Each link, and whether what is above it uses it by value.
        let mut spine = Vec::new();
        let mut inner = expr;
        let mut taken = consume;
        loop {
            let (target, takes) = match &inner.kind {
                ExprKind::Field { target, .. } | ExprKind::Index { target, .. } => (target, false),
                ExprKind::Call { callee, .. } => match &callee.kind {
                    ExprKind::Field { target, .. } => (target, self.takes_self(callee, target)),
                    _ => break,
                },
                _ => break,
            };
            spine.push((inner, taken));
            inner = target;
            taken = takes;
        }
        self.expr(inner, taken);
        for (link, taken) in spine.into_iter().rev() {
            match &link.kind {
                ExprKind::Index { index, .. } => self.expr(index, false),
                ExprKind::Call { callee, args } => {
                    self.call(link, callee, args);
                    continue;
                }
                _ => {}
            }
            if taken && self.moves(link) {
                self.move_out(link);
            }
        }
    }

    /// Whether a method takes the value it is called on, or, if it borrows it, a
    /// temporary value takes what it is made of (S12).
    fn takes_self(&self, callee: &Expr, target: &Expr) -> bool {
        let Some(Resolved::Function(name)) = self.analysis.names.get(&callee.id) else {
            return false; // an operation of the game
        };
        let sig = self.analysis.signature(name);
        let is_lent = sig.is_some_and(|s| matches!(s.params[0].1, Type::Ref { .. }));
        !is_lent || !target.is_place()
    }

    /// A left-associative chain, such as `a + b + c + …`, is visited without
    /// recursing down it (GRAMMAR.md D16): its leftmost operand first, then
    /// each right operand.
    fn binary(&mut self, expr: &Expr) {
        let mut links = Vec::new();
        let mut first = expr;
        while let ExprKind::Binary { op, left, right } = &first.kind {
            links.push((first.id, *op, right));
            first = left;
        }
        let innermost = links.last().expect("an operator").0;
        self.expr(first, self.takes(innermost, 0, first));
        for (node, op, right) in links.into_iter().rev() {
            if matches!(op, BinaryOp::And | BinaryOp::Or) {
                // The right operand may not run.
                let before = self.state.clone();
                self.expr(right, false);
                self.state = join(before, self.state.take());
            } else {
                self.expr(right, self.takes(node, 1, right));
            }
        }
    }

    /// The function that the operator `node` calls, if it calls one (S45), or the loop
    /// `node` before each run (S46).
    fn operator(&self, node: NodeId) -> Option<&FunctionSig> {
        match self.analysis.names.get(&node) {
            Some(Resolved::Function(name)) => self.analysis.signature(name),
            _ => None,
        }
    }

    /// Whether the operator `node` takes the value of its operand `at`: if it borrows it,
    /// a temporary value takes what it is made of, as with `&` (S12).
    fn takes(&self, node: NodeId, at: usize, operand: &Expr) -> bool {
        let param = self.operator(node).and_then(|sig| sig.params.get(at));
        param.is_some_and(|(_, t)| !matches!(t, Type::Ref { .. }) || !operand.is_place())
    }

    /// Moving out of a field, an element or a reference is an error (S12).
    fn move_out(&mut self, expr: &Expr) {
        let mut root = expr;
        let through_reference = loop {
            match &root.kind {
                ExprKind::Field { target, .. } | ExprKind::Index { target, .. } => root = target,
                ExprKind::Unary {
                    op: UnaryOp::Deref, ..
                } => break true,
                ExprKind::Name(_) => {
                    break matches!(self.analysis.types.get(&root.id), Some(Type::Ref { .. }));
                }
                // A part of a temporary value: nothing else can use it.
                _ => return,
            }
        };
        let what = if through_reference {
            "a value out of a reference"
        } else if matches!(expr.kind, ExprKind::Field { .. }) {
            "a field out of a struct"
        } else {
            "an element out of an array"
        };
        self.error(
            "S12",
            format!("cannot move {what}; pass it by reference instead"),
            expr.span,
        );
    }

    // Loops.

    /// The loop that a `break` or `continue` is about.
    fn target(&mut self, jump: &Stmt) -> Option<&mut Loop> {
        match self.analysis.labels.get(&jump.id) {
            Some(node) => self.loops.iter_mut().find(|l| l.node == *node),
            None => self.loops.iter_mut().rfind(|l| !l.is_in_condition),
        }
    }

    /// The binding whose elements the variable of a `for` loop refers to
    /// (S17).
    fn viewed_by(&self, node: NodeId, iterable: &Expr) -> Option<BindingId> {
        let var = self.analysis.declared.get(&node)?;
        if !matches!(self.analysis.binding(*var).ty, Type::Ref { .. }) {
            return None;
        }
        let mut place = iterable;
        while let ExprKind::Field { target, .. }
        | ExprKind::Index { target, .. }
        | ExprKind::Unary {
            op: UnaryOp::Deref,
            operand: target,
        } = &place.kind
        {
            place = target;
        }
        self.binding(place.id)
    }

    fn enter_loop(&mut self, node: NodeId) {
        self.loops.push(Loop {
            node,
            outer: self.declared.clone(),
            is_in_condition: false,
            entry: self.state.clone(),
            breaks: None,
            continues: None,
        });
    }

    fn loop_condition(&mut self, condition: &Expr) {
        let own = self.loops.len() - 1;
        self.loops[own].is_in_condition = true;
        self.expr(condition, false);
        self.loops[own].is_in_condition = false;
    }

    fn current_loop(&self) -> &Loop {
        self.loops.last().expect("in a loop")
    }

    /// Check the state that starts the next iteration (S12, moves in loops).
    fn leave_loop(&mut self, back: Option<State>) -> Loop {
        let left = self.loops.pop().expect("in a loop");
        if let (Some(entry), Some(back)) = (&left.entry, &back) {
            let mut lost = entry.must.clone();
            lost.subtract(&back.must);
            for b in lost.iter() {
                if !left.outer.contains(b) || !back.moved.contains(b) {
                    continue;
                }
                let id = BindingId(b);
                let span = self.move_sites[&id];
                if self.reported_loop_moves.insert(span) {
                    let name = &self.analysis.binding(id).name;
                    self.error(
                        "S12",
                        format!(
                            "'{name}' is moved in a loop; assign it a new value before the next \
                             iteration"
                        ),
                        span,
                    );
                }
            }
        }
        left
    }

    /// Leave a `while` or `for`, whose body may run zero times. The loop ends where its
    /// body would start, reached from the entry, where that state is `tested`, and from the
    /// end of every iteration, or at a `break`.
    fn leave_checked_first(&mut self, tested: Option<State>) {
        let continues = self.current_loop().continues.clone();
        let back = join(self.state.take(), continues);
        let left = self.leave_loop(back.clone());
        let mut end = join(tested.clone(), back.clone());
        if let (Some(end), Some(tested)) = (&mut end, tested) {
            // Assignments in the body may have run, but aren't certain.
            end.must = tested.must;
            if let (Some(entry), Some(back)) = (left.entry, back) {
                let mut lost = entry.must;
                lost.subtract(&back.must);
                end.must.subtract(&lost);
            }
        }
        self.state = join(end, left.breaks);
    }
}
