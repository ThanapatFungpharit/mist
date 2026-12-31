//! Statements, expressions and control flow.

use rustc_hash::FxHashMap;

use super::buffers::UNMOVE;
use super::{Exit, Loop, Lowerer, Slot};
use crate::intern::Name;
use crate::ir::lower::places::{Location, PlaceLeaf, vec_items};
use crate::ir::nodes::*;
use crate::mlog::{Cmp, OpKind};
use crate::numbers::{EXACT_INT, Number};
use crate::semantics::analysis::TAG;
use crate::semantics::catalog::{CANVAS_FLUSH, Operation};
use crate::semantics::constants::operator;
use crate::semantics::evaluate::compound;
use crate::semantics::{Analysis, BindingId, BindingKind, Constant, Type};
use crate::syntax::ast::{
    self, BinaryOp, Expr, ExprKind, PatternKind, StmtKind, Target, UnaryOp, value_field,
};
use crate::syntax::tokens::Str;

/// Built-in variables that don't change while a processor runs.
const FIXED_BUILTINS: [&str; 10] = [
    "this",
    "thisx",
    "thisy",
    "ipt",
    "mapw",
    "maph",
    "blockCount",
    "unitCount",
    "itemCount",
    "liquidCount",
];

/// Whether a symbol names the same value for the whole run: content, teams
/// and a few built-ins. Others, such as `@unit` (changed by `ubind`) and
/// `@time`, are read with a `reads` operation.
pub fn is_fixed(name: Name, ty: Scalar) -> bool {
    ty.is_named() || FIXED_BUILTINS.contains(&name.as_str())
}

/// The leaves of a value that patterns are matched with, and its type.
type Matched<'v> = (&'v [Arg], &'v Type);

impl<'a> Lowerer<'a> {
    // Statements.

    pub(super) fn stmt(&mut self, stmt: &ast::Stmt) {
        if !self.b.is_reachable() {
            return;
        }
        match &stmt.kind {
            StmtKind::Let(node) => {
                let binding = self.analysis.declared[&stmt.id];
                let items = match &node.value {
                    Some(value) => Some(self.expr(value)),
                    None if self.analysis.null_init.contains(&stmt.id) => {
                        let ty = Scalar::of(&self.analysis.binding(binding).ty);
                        let null = Operand::null(ty.expect("a scalar"));
                        Some(vec![Arg::Scalar(null)])
                    }
                    None => None,
                };
                if self.b.is_reachable() {
                    self.bind(binding, items.as_deref());
                }
            }
            StmtKind::Destructure(d) => {
                let items = self.expr(&d.value);
                if !self.b.is_reachable() {
                    return;
                }
                let ty = self.type_of(d.value.id).referent();
                if let Some(otherwise) = &d.otherwise {
                    let matched = self.b.new_block();
                    self.pattern(&d.pattern, (&items, ty), matched);
                    self.block(otherwise);
                    self.b.seal(matched);
                    self.b.block = Some(matched);
                }
                self.bind_names(&d.pattern, (&items, ty));
            }
            StmtKind::Assign { target, value, .. }
                if let Some(name) = self.operator_function(stmt.id).cloned() =>
            {
                self.operated_place(&name, target, value);
            }
            StmtKind::Assign { target, op, value } => {
                let mut items = self.expr(value);
                if !self.b.is_reachable() {
                    return;
                }
                self.hold(&mut items, std::iter::once(target));
                let place = self.place(target);
                let accesses = self.resolve(place);
                let Some(kind) = compound(*op) else {
                    for (access, item) in accesses.iter().zip(items) {
                        self.write(access, item);
                    }
                    return;
                };
                let access = &accesses[0];
                let (Arg::Scalar(current), Arg::Scalar(rhs)) = (self.read(access), items[0]) else {
                    unreachable!("only numbers are added to");
                };
                let result = self.b.op(kind, Scalar::Number, &[current, rhs]);
                self.write(access, Arg::Scalar(result));
            }
            StmtKind::Return(value) => {
                let items = value.as_ref().map(|v| self.expr(v)).unwrap_or_default();
                self.leave_blocks(None);
                self.ret(items);
            }
            StmtKind::AssignParts { targets, value } => {
                let mut items = self.expr(value);
                // Any of the places may be a part of the value, as in `(a, b) = (b, a)`.
                for item in &mut items {
                    if let Arg::Array(a) = item
                        && !self.temps.contains(a)
                    {
                        *a = self.snapshot(*a);
                    }
                }
                self.assign_parts(targets, self.type_of(value.id), &items);
            }
            StmtKind::Break { value, .. } => {
                let items = value.as_ref().map(|v| self.expr(v)).unwrap_or_default();
                if !self.b.is_reachable() {
                    return;
                }
                let index = self.jumped(stmt);
                self.leave_blocks(Some(index));
                let (exit, results) = (
                    self.loops[index].break_to,
                    self.loops[index].results.clone(),
                );
                self.enter_join(exit, &results, &items);
            }
            StmtKind::Continue(_) => {
                let index = self.jumped(stmt);
                self.leave_blocks(Some(index));
                self.b.jump(self.loops[index].continue_to);
            }
            StmtKind::Expr { expr, .. } => {
                self.expr(expr);
            }
        }
    }

    /// Which of the loops around a `break` or a `continue` is for.
    fn jumped(&self, stmt: &ast::Stmt) -> usize {
        let index = match self.analysis.labels.get(&stmt.id) {
            Some(node) => self.loops.iter().position(|l| l.node == *node),
            None => self.loops.len().checked_sub(1),
        };
        index.expect("a loop")
    }

    /// Writes each part of a tuple to its place, in order (SEMANTICS.md S38).
    fn assign_parts(&mut self, targets: &[Target], ty: &Type, items: &[Arg]) {
        let Type::Struct(name) = ty else {
            unreachable!("a tuple");
        };
        let mut at = 0;
        for (target, ty) in targets
            .iter()
            .zip(self.analysis.structs[name].fields.values())
        {
            let end = at + self.leaves.of(ty).len();
            let items = &items[at..end];
            at = end;
            match target {
                Target::Nowhere => {}
                Target::Parts(_, targets) => self.assign_parts(targets, ty, items),
                Target::Place(place) if self.b.is_reachable() => {
                    let place = self.place(place);
                    let accesses = self.resolve(place);
                    for (access, item) in accesses.iter().zip(items) {
                        self.write(access, *item);
                    }
                }
                Target::Place(_) => {}
            }
        }
    }

    /// Declares a binding, with a value or without one.
    pub(super) fn bind(&mut self, binding: BindingId, items: Option<&[Arg]>) {
        let name = &self.analysis.binding(binding).name;
        let mut slots = Vec::new();
        for (i, leaf) in self.binding_leaves(binding).iter().enumerate() {
            let hint = leaf.path.hint(name);
            // A `loop` that never ends gives nothing.
            let item = items.and_then(|items| items.get(i).copied());
            if !leaf.is_array() {
                let var = self.b.declare(leaf.ty, hint);
                if let Some(Arg::Scalar(x)) = item {
                    self.b.write(var, x);
                }
                slots.push(Slot::Var(var));
                continue;
            }
            slots.push(Slot::Array(match item {
                Some(Arg::Array(made)) if self.temps.remove(&made) => {
                    let array = &mut self.arrays[made];
                    if array.hint.is_empty() {
                        array.hint = hint;
                    }
                    made
                }
                _ => {
                    let a = self.new_array(leaf, hint);
                    if let Some(Arg::Array(value)) = item {
                        self.copy_array(a, Vec::new(), value, Vec::new());
                    }
                    a
                }
            }));
        }
        self.slots.insert(binding, slots);
    }

    // Expressions.

    pub(super) fn scalar(&mut self, expr: &Expr) -> Operand {
        let items = self.expr(expr);
        self.as_scalar(expr, &items)
    }

    /// The one scalar of `expr`, lowered to `items`.
    fn as_scalar(&self, expr: &Expr, items: &[Arg]) -> Operand {
        match items {
            // Code after something that never finishes.
            [] => Operand::Undef(self.scalar_type(expr.id)),
            [Arg::Scalar(x)] => *x,
            _ => unreachable!("a scalar"),
        }
    }

    pub(super) fn expr(&mut self, expr: &Expr) -> Vec<Arg> {
        if !self.b.is_reachable() {
            return self.undef(self.type_of(expr.id));
        }
        let items = self.reached(expr);
        if let Type::Closure(name) = self.type_of(expr.id) {
            if self.b.is_reachable() {
                self.obtain(expr.id, name, &items);
            }
            return Vec::new(); // the calls know which function it is (S47)
        }
        self.finished(expr.id, items)
    }

    /// `items`, just lowered from the node `id`, as its value.
    fn finished(&mut self, id: ast::NodeId, items: Vec<Arg>) -> Vec<Arg> {
        if self.b.is_reachable() {
            items
        } else {
            // It never finishes, so its value is never used.
            self.undef(self.type_of(id))
        }
    }

    /// Lowers an expression where code runs.
    fn reached(&mut self, expr: &Expr) -> Vec<Arg> {
        let is_name = matches!(
            expr.kind,
            ExprKind::Closure(_) | ExprKind::Name(_) | ExprKind::Variant { .. }
        );
        if is_name && matches!(self.type_of(expr.id), Type::Closure(_)) {
            return Vec::new();
        }
        let value: Operand = match &expr.kind {
            ExprKind::Number(x) => Const::Number(*x).into(),
            ExprKind::Str(text) => Const::Str(Name::new(&**text)).into(),
            ExprKind::Bool(b) => Const::Bool(*b).into(),
            ExprKind::Unit => return Vec::new(),
            ExprKind::Null => Operand::null(Scalar::Unit),
            ExprKind::Constant(name) => self.constant(expr, name),
            ExprKind::Variant {
                enumeration,
                variant,
            } => match self.analysis.made.get(&expr.id) {
                _ if self.is_constant(expr) => return self.read_place(expr),
                Some(variant) => return self.made(expr, variant, &[]),
                None => variant_const(self.analysis, enumeration, variant).into(),
            },
            ExprKind::Path(_) if let Some(variant) = self.analysis.made.get(&expr.id) => {
                return self.made(expr, variant, &[]);
            }
            ExprKind::Named { .. } => unreachable!("only an argument has a name (S40)"),
            ExprKind::Format(_) => unreachable!("only 'print' takes an f-string (S36)"),
            ExprKind::Path(_) | ExprKind::Closure(_) => unreachable!("only called"),
            ExprKind::Name(name) => match self.link(expr) {
                Some(block) => {
                    // A link is its block (MINDUSTRY.md W1); code generation
                    // writes the block's name.
                    let v = self.b.named_value(Scalar::Building, Name::new(&**name));
                    let block = Const::Str(block).into();
                    self.mindustry(vec![v], "link", vec![block], Effect::Pure);
                    v.into()
                }
                None => return self.read_place(expr),
            },
            ExprKind::Field { .. }
            | ExprKind::Index { .. }
            | ExprKind::Unary {
                op: UnaryOp::Deref, ..
            } => return self.read_place(expr),
            ExprKind::Struct { fields, base, .. } => {
                let mut given: FxHashMap<&str, Vec<Arg>> = FxHashMap::default();
                for (i, f) in fields.iter().enumerate() {
                    let mut items = self.expr(&f.value);
                    let later = fields[i + 1..].iter().map(|f| &f.value);
                    self.hold(&mut items, later.chain(base.as_deref()));
                    given.insert(&f.name, items);
                }
                let Type::Struct(name) = self.type_of(expr.id) else {
                    unreachable!("a struct literal is a struct");
                };
                let info = &self.analysis.structs[name];
                let mut rest = base.as_ref().map(|b| self.expr(b).into_iter());
                let mut all = Vec::new();
                for (field, ty) in &info.fields {
                    let count = self.leaves.of(ty).len();
                    let other = rest.as_mut().map(|r| r.by_ref().take(count).collect());
                    all.extend(match (given.remove(&**field), other) {
                        (Some(items), _) | (None, Some(items)) => items,
                        (None, None) => self.default_items(ty, &info.defaults[field]),
                    });
                }
                return all;
            }
            ExprKind::Tuple(parts) => {
                let Type::Struct(tuple) = self.type_of(expr.id) else {
                    unreachable!("a tuple is a struct (S28)");
                };
                let types = self.analysis.structs[tuple].fields.values();
                let mut all = Vec::new();
                for (i, (part, ty)) in parts.iter().zip(types).enumerate() {
                    let mut items = self.given(part, ty);
                    self.hold(&mut items, parts[i + 1..].iter());
                    all.extend(items);
                }
                return all;
            }
            ExprKind::Array(elements) => {
                let elements: Vec<Vec<Arg>> = (elements.iter().enumerate())
                    .map(|(i, e)| {
                        let mut items = self.expr(e);
                        self.hold(&mut items, elements[i + 1..].iter());
                        items
                    })
                    .collect();
                return self.array_literal(expr, elements.iter().map(Vec::as_slice));
            }
            ExprKind::ArrayRepeat { value, .. } => {
                let items = self.expr(value);
                let Type::Array(_, size) = self.type_of(expr.id) else {
                    unreachable!("an array literal is an array");
                };
                return self.array_literal(expr, (0..*size).map(|_| &items[..]));
            }
            ExprKind::Slice { target, .. } => {
                let Type::Array(_, size) = self.type_of(expr.id) else {
                    unreachable!("a part of an array is an array");
                };
                let elements = self.slice(target, self.analysis.slices[&expr.id], *size);
                return self.array_literal(expr, elements.iter().map(Vec::as_slice));
            }
            ExprKind::Unary { operand, .. }
                if let Some(name) = self.operator_function(expr.id).cloned() =>
            {
                return self.operated(&name, Ok(operand), None);
            }
            ExprKind::Unary { op, operand } => {
                let x = self.scalar(operand);
                match op {
                    UnaryOp::Neg => self.b.op(OpKind::Neg, Scalar::Number, &[x]),
                    UnaryOp::BitNot => self.b.op(OpKind::BitNot, Scalar::Number, &[x]),
                    UnaryOp::Not => self.b.op(OpKind::Not, Scalar::Bool, &[x]),
                    UnaryOp::Deref | UnaryOp::Borrow | UnaryOp::BorrowMut => {
                        unreachable!("a borrow is an argument, and a dereference a place")
                    }
                }
            }
            ExprKind::Binary {
                op: BinaryOp::And | BinaryOp::Or,
                ..
            } => self.bool_value(expr),
            ExprKind::Binary { op, left, right } if op.is_range() => {
                let ends = [self.scalar(left), self.scalar(right)];
                return ends.map(Arg::Scalar).into();
            }
            ExprKind::Binary { .. } => return self.binary(expr),
            ExprKind::Call { callee, args } => return self.call(expr, callee, args),
            ExprKind::Block(block) => return self.block_inner(block),
            ExprKind::If(node) => return self.if_expr(expr, node),
            ExprKind::Match {
                scrutinee, arms, ..
            } => return self.match_expr(expr, scrutinee, arms),
            ExprKind::While {
                condition, body, ..
            } => {
                self.while_loop(expr, condition, body);
                return Vec::new();
            }
            ExprKind::Draw(node) => {
                self.draw(expr, node);
                return Vec::new();
            }
            ExprKind::Bind(node) => {
                self.bind_unit(expr, node);
                return Vec::new();
            }
            ExprKind::Repeat {
                body, condition, ..
            } => {
                self.repeat_loop(expr, body, condition);
                return Vec::new();
            }
            ExprKind::Loop { body, .. } => return self.endless_loop(expr, body),
            ExprKind::For(node) => {
                self.for_loop(expr, node);
                return Vec::new();
            }
        };
        vec![Arg::Scalar(value)]
    }

    fn constant(&mut self, expr: &Expr, name: &str) -> Operand {
        let ty = self.scalar_type(expr.id);
        let symbol = Operand::Symbol(Name::new(name), ty);
        if is_fixed(Name::new(name), ty) {
            return symbol;
        }
        // A built-in that changes while the program runs, such as @unit or
        // @time: read it once, here.
        let v = self.b.value(ty);
        self.mindustry(vec![v], "builtin", vec![symbol], Effect::Reads);
        v.into()
    }

    /// The block a name links, if it names a link or a remote processor.
    fn link(&self, name: &Expr) -> Option<Name> {
        let binding = self.analysis.binding(self.analysis.named_binding(name.id)?);
        matches!(binding.kind, BindingKind::Link | BindingKind::Remote)
            .then(|| Name::new(&*self.analysis.links[&binding.name]))
    }

    pub(super) fn block(&mut self, block: &ast::Block) -> Vec<Arg> {
        if !self.b.is_reachable() {
            return self.undef(self.type_of(block.id));
        }
        let items = self.block_inner(block);
        self.finished(block.id, items)
    }

    fn block_inner(&mut self, block: &ast::Block) -> Vec<Arg> {
        let outside = self.is_unsafe;
        self.is_unsafe |= block.is_unsafe;
        for stmt in &block.statements {
            self.stmt(stmt);
        }
        let items = match &block.tail {
            Some(tail) => self.expr(tail),
            None => self.undef(self.type_of(block.id)),
        };
        self.is_unsafe = outside;
        items
    }

    /// An operator that computes a value, and the left-associative chain of
    /// them under it, such as `a + b + c + …`, without recursing down the
    /// chain (GRAMMAR.md D16). Each node is lowered as `scalar` would lower
    /// it, in the same order. The chain stops at `and` and `or`, which branch
    /// (`cond`).
    fn binary(&mut self, expr: &Expr) -> Vec<Arg> {
        let mut spine = Vec::new();
        let mut first = expr;
        let mut is_compared = false;
        while let ExprKind::Binary { op, left, right } = &first.kind
            && let Some(kind) = operator(*op)
        {
            // One that compares values with parts, or by a function, branches too.
            let is_called = self.operator_function(first.id).is_some();
            is_compared = kind.cmp().is_some() && (is_called || !self.type_of(left.id).is_copy());
            if is_compared {
                break;
            }
            spine.push((first, kind, right));
            first = left;
        }
        // Nothing is lowered on the way down, so the block that `expr` found
        // open is still open at each node below it.
        let mut spine = spine.into_iter().rev().peekable();
        let innermost = spine
            .peek()
            .and_then(|(node, ..)| self.operator_function(node.id));
        let mut a = if is_compared {
            vec![Arg::Scalar(self.bool_value(first))]
        } else if let Some(name) = innermost.cloned() {
            let (node, _, right) = spine.next().expect("the innermost");
            let items = self.operated(&name, Ok(first), Some(right));
            self.finished(node.id, items)
        } else {
            vec![Arg::Scalar(self.scalar(first))]
        };
        for (node, kind, right) in spine {
            a = if let Some(name) = self.operator_function(node.id).cloned() {
                self.operated(&name, Err(a), Some(right))
            } else {
                let [Arg::Scalar(left)] = a[..] else {
                    unreachable!("an operator of the game takes scalars");
                };
                let b = self.scalar(right);
                let value = self.b.op(kind, self.scalar_type(node.id), &[left, b]);
                vec![Arg::Scalar(value)]
            };
            a = self.finished(node.id, a);
        }
        a
    }

    fn array_literal<'x>(
        &mut self,
        expr: &Expr,
        elements: impl Iterator<Item = &'x [Arg]>,
    ) -> Vec<Arg> {
        let leaves = self.leaves.of(self.type_of(expr.id));
        let arrays: Vec<ArrayId> = leaves.iter().map(|leaf| self.temp_array(leaf)).collect();
        for (k, items) in elements.enumerate() {
            let index = vec![Operand::number(k as i128)];
            for (a, item) in arrays.iter().zip(items) {
                match item {
                    Arg::Array(item) => self.copy_array(*a, index.clone(), *item, Vec::new()),
                    Arg::Scalar(value) => {
                        let elem = self.elem(*a, index.clone());
                        self.b.emit(Instr::Store {
                            elem,
                            value: *value,
                        });
                    }
                }
            }
        }
        arrays.into_iter().map(Arg::Array).collect()
    }

    // Control flow.

    /// Branches to `then` if `expr` is true, else to `otherwise`.
    fn cond(&mut self, expr: &Expr, mut then: BlockId, mut otherwise: BlockId) {
        if !self.b.is_reachable() {
            return;
        }
        // A left-associative chain of `and` and `or`, such as `a and b and c
        // …`, is lowered without recursing down it (GRAMMAR.md D16). On the
        // way down, each operator makes the block where its right operand is
        // tested: `a and b` tests `b` once `a` is true, `a or b` once `a` is
        // false. Then each right operand is tested, innermost first.
        let mut rights = Vec::new();
        let mut first = expr;
        while let ExprKind::Binary {
            op: op @ (BinaryOp::And | BinaryOp::Or),
            left,
            right,
        } = &first.kind
        {
            let mid = self.b.new_block();
            rights.push((mid, right, then, otherwise));
            if *op == BinaryOp::And {
                then = mid;
            } else {
                otherwise = mid;
            }
            first = left;
        }
        self.cond_operand(first, then, otherwise);
        for (mid, right, then, otherwise) in rights.into_iter().rev() {
            self.b.seal(mid);
            self.b.block = Some(mid);
            self.cond(right, then, otherwise);
        }
    }

    /// `cond` for an expression that is not `and` or `or`.
    fn cond_operand(&mut self, expr: &Expr, then: BlockId, otherwise: BlockId) {
        match &expr.kind {
            ExprKind::Unary {
                op: UnaryOp::Not,
                operand,
            } => return self.cond(operand, otherwise, then),
            ExprKind::Bool(value) => {
                return self.b.jump(if *value { then } else { otherwise });
            }
            ExprKind::Binary { op, left, right }
                if let Some(name) = self.operator_function(expr.id).cloned()
                    && let Some(cmp) = operator(*op).and_then(OpKind::cmp) =>
            {
                let items = self.operated(&name, Ok(left), Some(right));
                if !self.b.is_reachable() {
                    return;
                }
                let [Arg::Scalar(order)] = items[..] else {
                    unreachable!("'compare' gives a number");
                };
                return self
                    .b
                    .branch(cmp, order, Operand::number(0), then, otherwise);
            }
            ExprKind::Binary { op, left, right } => {
                if !self.type_of(left.id).is_copy() {
                    let (then, otherwise) = match op {
                        BinaryOp::Ne => (otherwise, then),
                        _ => (then, otherwise),
                    };
                    return self.compare(left, right, then, otherwise);
                }
                if let Some(cmp) = operator(*op).and_then(OpKind::cmp) {
                    let a = self.scalar(left);
                    let b = self.scalar(right);
                    return self.b.branch(cmp, a, b, then, otherwise);
                }
            }
            _ => {}
        }
        let v = self.scalar(expr);
        let yes = Const::Bool(true).into();
        self.b.branch(Cmp::Equal, v, yes, then, otherwise);
    }

    fn bool_value(&mut self, expr: &Expr) -> Operand {
        let then = self.b.new_block();
        let otherwise = self.b.new_block();
        let join = self.b.new_block();
        let result = self.b.value(Scalar::Bool);
        self.b.f[join].params.push(result);
        self.cond(expr, then, otherwise);
        self.b.seal(then);
        self.b.seal(otherwise);
        for (block, value) in [(then, true), (otherwise, false)] {
            self.b.block = Some(block);
            let value = Const::Bool(value).into();
            self.b.jump_with(join, vec![(result, value)]);
        }
        self.b.seal(join);
        self.b.block = Some(join);
        result.into()
    }

    /// A block where branches meet, with parameters for their value.
    fn join_point(&mut self, ty: &Type) -> (BlockId, Vec<Arg>) {
        let join = self.b.new_block();
        let mut items = Vec::new();
        for leaf in self.leaves.of(ty).iter() {
            items.push(if leaf.is_array() {
                Arg::Array(self.temp_array(leaf))
            } else {
                let p = self.b.value(leaf.ty);
                self.b.f[join].params.push(p);
                Arg::Scalar(p.into())
            });
        }
        (join, items)
    }

    fn enter_join(&mut self, join: BlockId, results: &[Arg], items: &[Arg]) {
        if !self.b.is_reachable() {
            return;
        }
        let mut args = Vec::new();
        for (result, item) in results.iter().zip(items) {
            match (result, item) {
                (Arg::Array(result), Arg::Array(item)) => {
                    self.copy_array(*result, Vec::new(), *item, Vec::new());
                }
                (Arg::Scalar(Operand::Value(param)), Arg::Scalar(x)) => args.push((*param, *x)),
                _ => unreachable!("a value where its type fits"),
            }
        }
        self.b.jump_with(join, args);
    }

    fn if_expr(&mut self, expr: &Expr, node: &ast::If) -> Vec<Arg> {
        let (join, results) = self.join_point(self.type_of(expr.id));
        let then = self.b.new_block();
        let otherwise = self.b.new_block();
        self.cond(&node.condition, then, otherwise);
        self.b.seal(then);
        self.b.seal(otherwise);
        self.b.block = Some(then);
        let items = self.block(&node.then);
        self.enter_join(join, &results, &items);
        self.b.block = Some(otherwise);
        let items = node.otherwise.as_ref().map(|e| self.expr(e));
        self.enter_join(join, &results, &items.unwrap_or_default());
        self.b.seal(join);
        self.b.block = Some(join);
        results
    }

    fn match_expr(&mut self, expr: &Expr, scrutinee: &Expr, arms: &[ast::MatchArm]) -> Vec<Arg> {
        let items = self.expr(scrutinee);
        let matched = (&items[..], self.type_of(scrutinee.id).referent());
        let (join, results) = self.join_point(self.type_of(expr.id));
        for (i, arm) in arms.iter().enumerate() {
            if !self.b.is_reachable() {
                break;
            }
            let body = self.b.new_block();
            // The checker proved the match exhaustive (S14), so nothing is left for
            // the last arm to test.
            let is_last = i + 1 == arms.len();
            debug_assert!(!(is_last && arm.guard.is_some()), "an arm that can't fail");
            let following = (!is_last).then(|| self.b.new_block());
            let holds = match arm.guard {
                Some(_) => self.b.new_block(),
                None => body,
            };
            match following {
                Some(following) => {
                    let is_done =
                        (arm.patterns.iter()).any(|pattern| !self.pattern(pattern, matched, holds));
                    if !is_done {
                        self.b.jump(following);
                    }
                }
                None => self.b.jump(holds),
            }
            if let (Some(guard), Some(following)) = (&arm.guard, following) {
                self.b.seal(holds);
                self.b.block = Some(holds);
                // A later arm still matches the value if the condition doesn't hold, so
                // what this one names is a copy.
                let temps = std::mem::take(&mut self.temps);
                self.bind_names(&arm.patterns[0], matched);
                self.temps.extend(temps);
                self.cond(guard, body, following);
            }
            self.b.seal(body);
            self.b.block = Some(body);
            if arm.guard.is_none() {
                self.bind_names(&arm.patterns[0], matched);
            }
            let items = self.expr(&arm.body);
            self.enter_join(join, &results, &items);
            if let Some(following) = following {
                self.b.seal(following);
                self.b.block = Some(following);
            }
        }
        self.b.seal(join);
        self.b.block = Some(join);
        results
    }

    /// Goes to `body` if the value matches, and on in a new block if it doesn't. Returns
    /// whether it may not match.
    fn pattern(&mut self, pattern: &ast::Pattern, value: Matched, body: BlockId) -> bool {
        if !self.tests(pattern) {
            self.b.jump(body);
            return false;
        }
        let next = self.b.new_block();
        self.test(pattern, value, Some(body), next);
        self.b.seal(next);
        self.b.block = Some(next);
        true
    }

    /// Whether a pattern has anything to test.
    fn tests(&self, pattern: &ast::Pattern) -> bool {
        match &pattern.kind {
            PatternKind::Wildcard => false,
            PatternKind::Name { .. } => !self.analysis.declared.contains_key(&pattern.id),
            PatternKind::Tuple(parts) => parts.iter().any(|p| self.tests(p)),
            PatternKind::Struct { fields, .. } => fields.iter().any(|f| self.tests(&f.pattern)),
            PatternKind::Literal(_) | PatternKind::Range { .. } | PatternKind::Variant { .. } => {
                true
            }
        }
    }

    /// Goes to `body` if the value matches, or on in a new block without one, and to
    /// `next` if it doesn't.
    fn test(
        &mut self,
        pattern: &ast::Pattern,
        value: Matched,
        body: Option<BlockId>,
        next: BlockId,
    ) {
        let parts = self.parts(pattern, value);
        // The last test goes to `body` itself.
        let mut left = parts.iter().filter(|(p, _)| self.tests(p)).count();
        let tests = self.own_tests(pattern, value);
        left += tests.len();
        for (cmp, x, constant) in tests {
            left -= 1;
            let holds = body.filter(|_| left == 0);
            let on = holds.unwrap_or_else(|| self.b.new_block());
            self.b.branch(cmp, x, constant, on, next);
            if holds.is_none() {
                self.b.seal(on);
                self.b.block = Some(on);
            }
        }
        for (part, (items, ty)) in &parts {
            if self.tests(part) {
                left -= 1;
                self.test(part, (items, ty), body.filter(|_| left == 0), next);
            }
        }
    }

    /// The tests of a pattern on the value itself, but for its parts.
    fn own_tests(
        &self,
        pattern: &ast::Pattern,
        (items, ty): Matched,
    ) -> Vec<(Cmp, Operand, Operand)> {
        // An enum with values has its variant first (SEMANTICS.md S33).
        let first = || match items[0] {
            Arg::Scalar(x) => x,
            Arg::Array(_) => unreachable!("a scalar"),
        };
        match &pattern.kind {
            PatternKind::Wildcard | PatternKind::Tuple(_) | PatternKind::Struct { .. } => {
                Vec::new()
            }
            PatternKind::Name { .. } if self.analysis.declared.contains_key(&pattern.id) => {
                Vec::new()
            }
            PatternKind::Variant {
                enumeration,
                variant,
                ..
            } => {
                let constant = match self.analysis.named_binding(pattern.id) {
                    Some(id) => constant_operand(self.analysis, &self.analysis.constants[&id]),
                    None => {
                        debug_assert!(matches!(ty, Type::Enum(_) | Type::Struct(_)));
                        variant_const(self.analysis, enumeration, variant).into()
                    }
                };
                vec![(Cmp::Equal, first(), constant)]
            }
            PatternKind::Literal(value) | PatternKind::Name { name: value, .. } => {
                vec![(Cmp::Equal, first(), self.pattern_value(value))]
            }
            PatternKind::Range {
                start,
                end,
                inclusive,
            } => {
                let below = if *inclusive {
                    Cmp::LessThanEq
                } else {
                    Cmp::LessThan
                };
                let start = start.as_ref().map(|x| (Cmp::GreaterThanEq, x));
                let ends = start.into_iter().chain(end.as_ref().map(|x| (below, x)));
                ends.map(|(cmp, x)| (cmp, first(), self.pattern_value(x)))
                    .collect()
            }
        }
    }

    /// The patterns under a pattern, each with what it matches of the value.
    fn parts<'p, 'v>(
        &mut self,
        pattern: &'p ast::Pattern,
        (items, ty): Matched<'v>,
    ) -> Vec<(&'p ast::Pattern, Matched<'v>)>
    where
        'a: 'v,
    {
        let Type::Struct(name) = ty else {
            return Vec::new();
        };
        let analysis = self.analysis;
        let fields = &analysis.structs[name].fields;
        let named: Vec<(Str, &ast::Pattern)> = match &pattern.kind {
            PatternKind::Tuple(parts) => fields.keys().cloned().zip(parts).collect(),
            PatternKind::Struct { fields, .. } => {
                let named = fields.iter().map(|f| (f.name.clone(), &f.pattern));
                named.collect()
            }
            PatternKind::Variant {
                variant,
                values: Some(values),
                ..
            } => {
                let named = values.iter().enumerate();
                named.map(|(n, p)| (value_field(variant, n), p)).collect()
            }
            _ => return Vec::new(),
        };
        let mut found = Vec::new();
        for (field, part) in named {
            let at = fields.get_index_of(&field).expect("a field");
            let before = fields.values().take(at);
            let start = before.map(|t| self.leaves.of(t).len()).sum::<usize>();
            let ty = &fields[at];
            let length = self.leaves.of(ty).len();
            found.push((part, (&items[start..start + length], ty)));
        }
        found
    }

    /// Declares what a pattern names, with the parts of the value.
    fn bind_names(&mut self, pattern: &ast::Pattern, value: Matched) {
        if let PatternKind::Name { .. } = &pattern.kind
            && let Some(&binding) = self.analysis.declared.get(&pattern.id)
        {
            return self.bind(binding, Some(value.0));
        }
        for (part, value) in self.parts(pattern, value) {
            self.bind_names(part, value);
        }
    }

    /// The constant that a pattern names.
    fn pattern_value(&self, literal: &Expr) -> Operand {
        match &literal.kind {
            ExprKind::Constant(name) => {
                Operand::Symbol(Name::new(&**name), self.scalar_type(literal.id))
            }
            ExprKind::Number(x) => Const::Number(*x).into(),
            ExprKind::Str(text) => Const::Str(Name::new(&**text)).into(),
            ExprKind::Bool(b) => Const::Bool(*b).into(),
            ExprKind::Name(_) | ExprKind::Variant { .. } => {
                let id = self.analysis.named_binding(literal.id);
                let value = &self.analysis.constants[&id.expect("a constant")];
                constant_operand(self.analysis, value)
            }
            _ => unreachable!("a literal"),
        }
    }

    fn loop_body(
        &mut self,
        node: &Expr,
        body: &ast::Block,
        continue_to: BlockId,
        (break_to, results): (BlockId, Vec<Arg>),
    ) {
        self.loops.push(Loop {
            node: node.id,
            continue_to,
            break_to,
            results,
        });
        self.block(body);
        self.loops.pop();
    }

    /// Before a jump out of loop `target` (its index in `loops`; `None` for a
    /// return): what the end of each block that the jump leaves does.
    fn leave_blocks(&mut self, target: Option<usize>) {
        for n in (0..self.exits.len()).rev() {
            let (exit, outside) = self.exits[n];
            if target.is_none_or(|t| t < outside) {
                self.leave(exit);
            }
        }
    }

    fn leave(&mut self, exit: Exit) {
        let (name, on) = match exit {
            Exit::Unbind(unit) => ("Unit.unbind", unit.into()),
            Exit::Flush(display) => {
                self.mindustry(vec![], UNMOVE, vec![], Effect::Writes);
                (CANVAS_FLUSH, display)
            }
        };
        self.mindustry(vec![], name, vec![on], Effect::Writes);
    }

    /// Shows what is drawn before the program stops for good: on the display of the block
    /// around, or on the canvas that the function is given (MINDUSTRY.md W12).
    pub(super) fn show_drawings(&mut self) {
        let flushes = |exit: &(Exit, usize)| matches!(exit.0, Exit::Flush(_));
        if let Some(&(exit, _)) = self.exits.iter().find(|exit| flushes(exit)) {
            return self.leave(exit);
        }
        if let Some(Slot::Var(display)) = self.canvas.and_then(|id| self.slots[&id].first()) {
            let display = self.b.read(*display);
            self.leave(Exit::Flush(display));
        }
    }

    /// `body`, and `exit` wherever it is left.
    fn block_before(&mut self, exit: Option<Exit>, body: &ast::Block) {
        self.exits.extend(exit.map(|exit| (exit, self.loops.len())));
        self.block(body);
        if let Some(exit) = exit {
            self.exits.pop();
            self.leave(exit);
        }
    }

    /// `draw display as d { body }` (MINDUSTRY.md W12): the canvas is the display.
    fn draw(&mut self, expr: &Expr, node: &ast::Draw) {
        let display = self.scalar(&node.display);
        let binding = self.analysis.declared[&expr.id];
        self.bind(binding, Some(&[Arg::Scalar(display)]));
        self.block_before(Some(Exit::Flush(display)), &node.body);
    }

    /// `ubind target as u { body } else { otherwise }` (MINDUSTRY.md W5):
    /// binds, then runs the body only if a unit was bound.
    fn bind_unit(&mut self, expr: &Expr, node: &ast::Bind) {
        let target = self.scalar(&node.target);
        let binding = self.analysis.declared[&expr.id];
        let unit = self.b.named_value(Scalar::Unit, Name::new(&*node.name));
        self.mindustry(vec![unit], "ubind", vec![target], Effect::Writes);
        let join = self.b.new_block();
        let body = self.b.new_block();
        let otherwise = self.b.new_block();
        let null = Operand::null(Scalar::Unit);
        self.b
            .branch(Cmp::Equal, unit.into(), null, otherwise, body);
        self.b.seal(body);
        self.b.seal(otherwise);
        self.b.block = Some(body);
        self.bind(binding, Some(&[Arg::Scalar(unit.into())]));
        self.block_before(node.release.then_some(Exit::Unbind(unit)), &node.body);
        self.enter_join(join, &[], &[]);
        self.b.block = Some(otherwise);
        if let Some(otherwise) = &node.otherwise {
            self.block(otherwise);
        }
        self.enter_join(join, &[], &[]);
        self.b.seal(join);
        self.b.block = Some(join);
    }

    fn while_loop(&mut self, expr: &Expr, condition: &Expr, node: &ast::Block) {
        let header = self.b.new_block();
        let body = self.b.new_block();
        let exit = self.b.new_block();
        self.b.jump(header);
        self.b.block = Some(header);
        self.cond(condition, body, exit);
        self.b.seal(body);
        self.b.block = Some(body);
        self.loop_body(expr, node, header, (exit, Vec::new()));
        self.b.jump(header);
        self.b.seal(header);
        self.b.seal(exit);
        self.b.block = Some(exit);
    }

    fn endless_loop(&mut self, expr: &Expr, node: &ast::Block) -> Vec<Arg> {
        let (exit, results) = self.join_point(self.type_of(expr.id));
        let body = self.b.new_block();
        self.b.jump(body);
        self.b.block = Some(body);
        self.loop_body(expr, node, body, (exit, results.clone()));
        self.b.jump(body);
        self.b.seal(body);
        self.b.seal(exit);
        self.b.block = Some(exit);
        results
    }

    fn repeat_loop(&mut self, expr: &Expr, node: &ast::Block, until: &Expr) {
        let body = self.b.new_block();
        let condition = self.b.new_block();
        let exit = self.b.new_block();
        self.b.jump(body);
        self.b.block = Some(body);
        self.loop_body(expr, node, condition, (exit, Vec::new()));
        self.b.jump(condition);
        self.b.seal(condition);
        self.b.block = Some(condition);
        // `until c`: leave when c is true.
        self.cond(until, exit, body);
        self.b.seal(body);
        self.b.seal(exit);
        self.b.block = Some(exit);
    }

    /// A loop over what the method `name` of the type gives, until that is `None`
    /// (SEMANTICS.md S46).
    fn for_next(&mut self, expr: &Expr, node: &ast::For, name: &Str) {
        let items = self.expr(&node.iterable);
        if !self.b.is_reachable() {
            return;
        }
        let it = self.analysis.declared[&node.iterable.id];
        self.bind(it, Some(&items));
        let header = self.b.new_block();
        let body = self.b.new_block();
        let exit = self.b.new_block();
        self.b.jump(header);
        self.b.block = Some(header);
        let items = self.called_on(name, it);
        let sig = self.analysis.signature(name).expect("a function");
        let Type::Struct(option) = &sig.returns else {
            unreachable!("'next' gives an 'Option'");
        };
        // Its tag, and then the value.
        let Some(Type::Enum(tags)) = self.analysis.structs[option].fields.get(TAG) else {
            unreachable!("an enum with values has a tag");
        };
        let some = variant_const(self.analysis, tags, "Some").into();
        let (Arg::Scalar(tag), value) = (items[0], &items[1..]) else {
            unreachable!("a tag is a scalar");
        };
        self.b.branch(Cmp::Equal, tag, some, body, exit);
        self.b.seal(body);
        self.b.block = Some(body);
        self.bind(self.analysis.declared[&expr.id], Some(value));
        self.loop_body(expr, &node.body, header, (exit, Vec::new()));
        self.b.jump(header);
        self.b.seal(header);
        self.b.seal(exit);
        self.b.block = Some(exit);
    }

    fn for_loop(&mut self, expr: &Expr, node: &ast::For) {
        if let Some(name) = self.operator_function(expr.id).cloned() {
            return self.for_next(expr, node, &name);
        }
        let binding = self.analysis.declared[&expr.id];
        let name = Name::new(&*node.var);
        let counter = self.b.declare(Scalar::Number, name);
        let step = self.analysis.steps.get(&expr.id);
        let step = step.copied().unwrap_or(Number::Int(1));
        // What there is at each index, if it isn't a range.
        let mut walked = Walked::Range;
        let (start, stop, inclusive) = if let Some((first, last, inclusive)) = node.range() {
            let (start, stop) = (self.scalar(first), self.scalar(last));
            match past(start, stop, step).filter(|_| inclusive) {
                Some(past) => (start, past, false),
                None => (start, stop, inclusive),
            }
        } else if let Some(count) = self.counted(&node.iterable, &mut walked) {
            (Operand::number(0), count, false)
        } else {
            let places = self.place(&node.iterable);
            let iterated = self.type_of(node.iterable.id).referent();
            let is_array = iterated.array_len().is_some();
            if !is_array && !self.is_vec(&node.iterable) {
                let ends = ["start", "end"].map(|name| self.number_of(&places, name));
                (ends[0], ends[1], false)
            } else {
                let size = if self.is_vec(&node.iterable) {
                    let len = self.vec_len(&places);
                    walked = Walked::Items(vec_items(places));
                    len
                } else {
                    walked = Walked::Items(places);
                    let size = self.type_of(node.iterable.id).referent().array_len();
                    Operand::number(size.expect("only arrays and Vecs are walked"))
                };
                (Operand::number(0), size, false)
            }
        };
        self.b.write(counter, start);
        let header = self.b.new_block();
        let body = self.b.new_block();
        let latch = self.b.new_block();
        let exit = self.b.new_block();
        self.b.jump(header);
        self.b.block = Some(header);
        let i = self.b.read(counter);
        if let Operand::Value(v) = i {
            self.b.f[v].range = counter_range(start, stop, step, inclusive);
        }
        let goes_on = match (step.to_f64() > 0.0, inclusive) {
            (true, false) => Cmp::LessThan,
            (true, true) => Cmp::LessThanEq,
            (false, false) => Cmp::GreaterThan,
            (false, true) => Cmp::GreaterThanEq,
        };
        self.b.branch(goes_on, i, stop, body, exit);
        self.b.seal(body);
        self.b.block = Some(body);
        if let Some(index) = &node.index {
            let binding = self.analysis.declared[&index.id];
            self.bind(binding, Some(&[Arg::Scalar(i)]));
        }
        match walked {
            Walked::Range => self.bind(binding, Some(&[Arg::Scalar(i)])),
            Walked::Items(places) => self.bind_element(binding, places, i),
            Walked::Found(item, mut args) => {
                args.push(i);
                let ty = Scalar::of(&item.returns).expect("a unit or a building");
                let found = self.b.value(ty);
                self.mindustry(vec![found], item.name, args, Effect::Reads);
                self.bind(binding, Some(&[Arg::Scalar(found.into())]));
            }
        }
        self.loop_body(expr, &node.body, latch, (exit, Vec::new()));
        self.b.jump(latch);
        self.b.seal(latch);
        if self.b.is_entered(latch) {
            self.b.block = Some(latch);
            let i = self.b.read(counter);
            let by = Const::Number(step).into();
            let next = self.b.op(OpKind::Add, Scalar::Number, &[i, by]);
            self.b.write(counter, next);
            self.b.jump(header);
        }
        self.b.seal(header);
        self.b.seal(exit);
        self.b.block = Some(exit);
    }

    /// How many there are of what the game counts, if `iterable` is that, and how to get
    /// each (MINDUSTRY.md W14). What it is given is evaluated once.
    fn counted(&mut self, iterable: &Expr, walked: &mut Walked) -> Option<Operand> {
        let ExprKind::Call { args, .. } = &iterable.kind else {
            return None;
        };
        let op = *self.analysis.operations.get(&iterable.id)?;
        let (count, item) = op.walk()?;
        let mut args: Vec<Operand> = args.iter().map(|arg| self.scalar(arg)).collect();
        for (_, types) in &op.params[args.len()..] {
            let ty = Scalar::of(&types[0]).expect("what an operation takes");
            args.push(Operand::null(ty));
        }
        let n = self.b.value(Scalar::Number);
        // What a search found is just an index into its list.
        let given = if op.searches() {
            Vec::new()
        } else {
            args.clone()
        };
        *walked = Walked::Found(item, given);
        if let Some(count) = count {
            let effect = if op.searches() {
                Effect::Writes
            } else {
                Effect::Reads
            };
            self.mindustry(vec![n], count.name, args, effect);
        } else {
            let links = Operand::Symbol(Name::new("links"), Scalar::Number);
            self.mindustry(vec![n], "builtin", vec![links], Effect::Reads);
        }
        Some(n.into())
    }

    /// Binds the element `i` of an array: a copy of it, or the element itself
    /// when the variable is a reference (SEMANTICS.md S17).
    fn bind_element(&mut self, binding: BindingId, places: Vec<PlaceLeaf>, i: Operand) {
        let is_view = matches!(self.analysis.binding(binding).ty, Type::Ref { .. });
        let mut slots = Vec::new();
        for place in places {
            let Location::Array(array, mut indices) = place.at else {
                unreachable!("only arrays are walked");
            };
            indices.push(i);
            if is_view {
                slots.push(Slot::Part(array, indices));
                continue;
            }
            let elem = self.elem(array, indices);
            let dest = self.b.value(place.ty);
            self.b.emit(Instr::Load { dest, elem });
            return self.bind(binding, Some(&[Arg::Scalar(dest.into())]));
        }
        self.slots.insert(binding, slots);
    }
}

/// What a `for` loop goes over.
enum Walked {
    Range,
    /// The places of an array.
    Items(Vec<PlaceLeaf>),
    /// What the game counts: the operation that gives each, and what it takes before the
    /// index.
    Found(&'static Operation, Vec<Operand>),
}

/// The end of a range of whole numbers whose last one is included, as one that
/// isn't: `a..=9` is `a..10`.
fn past(start: Operand, last: Operand, step: Number) -> Option<Operand> {
    let whole = |x: Operand| match x {
        Operand::Const(Const::Number(Number::Int(n))) => Some(n),
        _ => None,
    };
    let (_, last) = (whole(start)?, whole(last)?);
    let Number::Int(step) = step else {
        return None;
    };
    (last.unsigned_abs() < EXACT_INT as u128)
        .then(|| Const::Number(Number::Int(last + step.signum())).into())
}

/// The range of a counted loop's counter in its header (I8), between
/// constants. It includes the value that ends the loop.
fn counter_range(start: Operand, stop: Operand, step: Number, inclusive: bool) -> Option<Range> {
    let (
        Operand::Const(Const::Number(start @ Number::Int(_))),
        Operand::Const(Const::Number(stop)),
        Number::Int(_),
    ) = (start, stop, step)
    else {
        return None;
    };
    let (first, step) = (start.to_f64(), step.to_f64());
    let far = (stop.to_f64() - first) / step;
    let laps = if inclusive {
        far.floor() + 1.0
    } else {
        far.ceil()
    };
    let end = first + laps.max(0.0) * step;
    Some(Range {
        lo: first.min(end),
        hi: first.max(end),
        integer: true,
    })
}

/// The value of a `const` (SEMANTICS.md S21).
pub fn constant_operand(analysis: &Analysis, value: &Constant) -> Operand {
    match value {
        Constant::Number(n) => Const::Number(*n).into(),
        Constant::Bool(b) => Const::Bool(*b).into(),
        Constant::Str(text) => Const::Str(Name::new(&**text)).into(),
        Constant::Content(name) => {
            let ty = Scalar::of(&value.ty()).expect("content is a scalar");
            Operand::Symbol(Name::new(&**name), ty)
        }
        Constant::Variant {
            enumeration,
            variant,
        } => variant_const(analysis, enumeration, variant).into(),
        Constant::Array(_) | Constant::Struct { .. } | Constant::Made { .. } => {
            unreachable!("a constant with parts isn't one value")
        }
    }
}

pub fn variant_const(analysis: &Analysis, enumeration: &str, variant: &str) -> Const {
    Const::Variant {
        number: analysis.enums[enumeration].variants[variant],
        enumeration: Name::new(enumeration),
        variant: Name::new(variant),
    }
}
