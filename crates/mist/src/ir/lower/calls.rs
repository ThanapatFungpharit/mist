//! Calls (I6), and operations of the game (I7).

use super::Leaf;
use super::Lowerer;
use super::buffers::TEXT_START;
use super::expressions::variant_const;
use super::places::{Access, AccessTo};
use crate::intern::Name;
use crate::ir::nodes::*;
use crate::mlog::OpKind;
use crate::numbers::{Number, pack_color};
use crate::semantics::analysis::{BindingId, COPY, NUMBER, TAG};
use crate::semantics::catalog::{
    Operation, PACK_COLOR, SET_PROP, SYNC, TEAM_OF, Touches, math_operation,
};
use crate::semantics::{Resolved, Type};
use crate::syntax::ast::{Expr, ExprKind, NodeId, StmtKind, UnaryOp, value_field};
use crate::syntax::tokens::Str;
use crate::syntax::walk::{Node, walk};

/// An argument, before any is copied in.
enum Evaluated {
    Items(Vec<Arg>),
    /// A borrowed place, and whether the callee may write it.
    Place(Vec<Access>, bool),
}

impl Lowerer<'_> {
    pub(super) fn call(&mut self, expr: &Expr, callee: &Expr, args: &[Expr]) -> Vec<Arg> {
        if let Some(op) = self.analysis.operations.get(&expr.id) {
            return self.operation(expr, op, callee, args);
        }
        if let Some(variant) = self.analysis.made.get(&expr.id) {
            return self.made(expr, variant, args);
        }
        let Resolved::Function(name) = &self.analysis.names[&callee.id] else {
            unreachable!("only named functions are called");
        };
        let sig = self.analysis.signature(name).expect("a function");
        if sig.node.is_none() {
            return self.builtin(name, args);
        }
        // A borrowed place is resolved at its argument (an index key is
        // computed there, once), but copied in only after every argument has
        // been evaluated, so a later argument's write to it is seen, as it
        // would be through a real reference (DOCS.md §7.3).
        // A method's receiver is its first argument (SEMANTICS.md S26).
        let receiver = match &callee.kind {
            ExprKind::Field { target, .. } => Some(&**target),
            _ => None,
        };
        let own = usize::from(receiver.is_some());
        // Each with its parameter, in the order they are written in (S40).
        let given = (args.iter().enumerate())
            .map(|(n, arg)| (self.analysis.parameter_of(expr.id, n) + own, arg.given()));
        let mut args: Vec<(usize, &Expr)> =
            receiver.into_iter().map(|r| (0, r)).chain(given).collect();
        // Those left out are constant, so the call can compute them (S27).
        if let Some(f) = self.functions.get(&**name) {
            for (at, p) in f.params.iter().enumerate() {
                if let Some(default) = &p.default
                    && args.iter().all(|(n, _)| *n != at)
                {
                    args.push((at, default));
                }
            }
        }
        let mut entries: Vec<Option<Evaluated>> = Vec::new();
        entries.resize_with(sig.params.len(), || None);
        for (i, &(at, arg)) in args.iter().enumerate() {
            let later = args[i + 1..].iter().map(|(_, e)| *e);
            entries[at] = Some(self.evaluated(arg, &sig.params[at].1, later));
        }
        self.called(name, entries.into_iter().flatten().collect())
    }

    /// An argument for a parameter of the type `ty`, before the `later` ones run.
    fn evaluated<'e>(
        &mut self,
        arg: &Expr,
        ty: &Type,
        later: impl Iterator<Item = &'e Expr> + Clone,
    ) -> Evaluated {
        let mut entry = match ty {
            Type::Ref { mutable, .. } => {
                let lent = arg.lent();
                if lent.is_place() || self.is_constant(lent) {
                    let place = self.place(lent);
                    Evaluated::Place(self.resolve(place), *mutable)
                } else {
                    // A temporary value: nothing can write it (S11).
                    Evaluated::Items(self.given(lent, ty.referent()))
                }
            }
            // The function called knows which one it is given (S32). A call may give it (S48).
            Type::Closure(_) => Evaluated::Items(self.expr(arg)),
            _ => Evaluated::Items(self.given(arg, ty)),
        };
        if let Evaluated::Items(items) = &mut entry {
            self.hold(items, later);
        }
        entry
    }

    // Operators that are calls (SEMANTICS.md S45).

    /// The function that the operator `node` calls, if it calls one, or a loop before each
    /// run (SEMANTICS.md S46).
    pub(super) fn operator_function(&self, node: NodeId) -> Option<&'_ Str> {
        match self.analysis.names.get(&node) {
            Some(Resolved::Function(name)) => Some(name),
            _ => None,
        }
    }

    /// The call of `name` for an operator: `left` is an expression, or what the operators
    /// before it in a chain gave.
    pub(super) fn operated(
        &mut self,
        name: &Str,
        left: Result<&Expr, Vec<Arg>>,
        right: Option<&Expr>,
    ) -> Vec<Arg> {
        let analysis = self.analysis;
        let sig = analysis.signature(name).expect("a function");
        let mut entries = vec![match left {
            Ok(left) => self.evaluated(left, &sig.params[0].1, right.into_iter()),
            Err(mut items) => {
                self.hold(&mut items, right.into_iter());
                Evaluated::Items(items)
            }
        }];
        if let Some(right) = right {
            entries.push(self.evaluated(right, &sig.params[1].1, std::iter::empty()));
        }
        self.called(name, entries)
    }

    /// `a += b` where that is a call. The place is worked out once, after `b` ran.
    pub(super) fn operated_place(&mut self, name: &Str, target: &Expr, value: &Expr) {
        let analysis = self.analysis;
        let sig = analysis.signature(name).expect("a function");
        let right = self.evaluated(value, &sig.params[1].1, std::iter::once(target));
        if !self.b.is_reachable() {
            return;
        }
        let place = self.place(target);
        let accesses = self.resolve(place);
        let left = if matches!(sig.params[0].1, Type::Ref { .. }) {
            Evaluated::Place(accesses.clone(), false)
        } else {
            Evaluated::Items(accesses.iter().map(|access| self.read(access)).collect())
        };
        let items = self.called(name, vec![left, right]);
        if !self.b.is_reachable() {
            return;
        }
        for (access, item) in accesses.iter().zip(items) {
            self.write(access, item);
        }
    }

    /// Calls the method `name` of what the variable `it` holds, which may change it.
    pub(super) fn called_on(&mut self, name: &Str, it: BindingId) -> Vec<Arg> {
        let place = self.variable(it);
        let place = Evaluated::Place(self.resolve(place), true);
        self.called(name, vec![place])
    }

    /// The leaves of the results of a function that returns `ty`. One that gives a function
    /// returns what this uses of its variables (SEMANTICS.md S48).
    pub(super) fn result_leaves(&mut self, ty: &Type) -> Vec<Leaf> {
        let returned = match ty {
            Type::Closure(name) => self.analysis.returned.get(name),
            _ => return self.leaves.of(ty).to_vec(),
        };
        let carried = returned.into_iter().flat_map(|r| &r.carried);
        carried
            .flat_map(|&id| self.binding_leaves(id).to_vec())
            .collect()
    }

    /// What a function that gives a function returns with it.
    pub(super) fn carried(&mut self, ty: &Type) -> Vec<Arg> {
        let Type::Closure(name) = ty else {
            return Vec::new();
        };
        let mut items = Vec::new();
        for &id in &self.analysis.returned[name].carried {
            let place = self.variable(id);
            for access in self.resolve(place) {
                items.push(self.read(&access));
            }
        }
        items
    }

    /// Puts what the call `node` returned with the function it gives in the variables that
    /// hold it.
    pub(super) fn obtain(&mut self, node: NodeId, name: &Str, items: &[Arg]) {
        let analysis = self.analysis;
        let Some(o) = analysis.obtained.get(name).filter(|o| o.call == node) else {
            return;
        };
        let mut rest = items;
        for id in &analysis.returned[&o.from].carried {
            let count = self.binding_leaves(*id).len();
            let (own, others) = rest.split_at(count);
            self.bind(o.variables[id], Some(own));
            rest = others;
        }
    }

    /// Calls the function `name` of the program.
    fn called(&mut self, name: &Str, mut evaluated: Vec<Evaluated>) -> Vec<Arg> {
        let analysis = self.analysis;
        let sig = analysis.signature(name).expect("a function");
        // What closures use is lent too, after the arguments (S32).
        let (function, captures) = analysis.runs(name);
        for (id, mutable) in captures {
            let place = self.variable(id);
            evaluated.push(Evaluated::Place(self.resolve(place), mutable));
        }
        // The arrays that the callee writes in place. One that is also given
        // by value, as in `f(&mut v, v)`, is copied (SEMANTICS.md §7.2).
        let lent: Vec<ArrayId> = evaluated
            .iter()
            .filter_map(|entry| match entry {
                Evaluated::Place(accesses, true) => Some(accesses),
                _ => None,
            })
            .flatten()
            .filter_map(|access| match &access.at {
                AccessTo::Array(a, indices) if indices.is_empty() => Some(*a),
                _ => None,
            })
            .collect();
        let mut given = Vec::new();
        // Each borrowed leaf the callee may write, with the copy it was given
        // if it is a sub-array.
        let mut write_backs: Vec<(Access, Option<ArrayId>)> = Vec::new();
        for entry in evaluated {
            match entry {
                Evaluated::Items(items) => {
                    for item in items {
                        given.push(match item {
                            Arg::Array(a) if lent.contains(&a) => Arg::Array(self.snapshot(a)),
                            _ => item,
                        });
                    }
                }
                Evaluated::Place(accesses, mutable) => {
                    for access in accesses {
                        let item = self.read(&access);
                        given.push(item);
                        let copy = match (&access.at, item) {
                            (AccessTo::Array(_, indices), Arg::Array(copy))
                                if !indices.is_empty() =>
                            {
                                Some(copy)
                            }
                            _ => None,
                        };
                        if mutable {
                            write_backs.push((access, copy));
                        }
                    }
                }
            }
        }
        let mut dests = Vec::new();
        for leaf in self.result_leaves(&sig.returns) {
            dests.push(if leaf.is_array() {
                Dest::Array(self.temp_array(&leaf))
            } else {
                Dest::Value(self.b.value(leaf.ty))
            });
        }
        let results = dests
            .iter()
            .map(|d| match d {
                Dest::Value(v) => Arg::Scalar((*v).into()),
                Dest::Array(a) => Arg::Array(*a),
            })
            .collect();
        let mut back = Vec::new();
        for (access, _) in &write_backs {
            if !matches!(access.at, AccessTo::Array(..)) {
                back.push(self.b.value(access.ty));
            }
        }
        dests.extend(back.iter().map(|v| Dest::Value(*v)));
        self.b.emit(Instr::Call {
            dests,
            function: Name::new(&**function),
            args: given,
            tail: false,
        });
        let mut back = back.into_iter();
        for (access, copy) in write_backs {
            if let AccessTo::Array(a, indices) = access.at {
                if let Some(copy) = copy {
                    // A sub-array passed by reference: copy it back out.
                    self.copy_array(a, indices, copy, Vec::new());
                }
            } else {
                let value = back.next().expect("a value for each scalar");
                self.write(&access, Arg::Scalar(value.into()));
            }
        }
        results
    }

    /// `Shape::Circle(2)`: the number of the variant and the values it holds. Those of
    /// the other variants are never read (SEMANTICS.md S33).
    pub(super) fn made(&mut self, expr: &Expr, variant: &Str, values: &[Expr]) -> Vec<Arg> {
        let Type::Struct(name) = self.type_of(expr.id) else {
            unreachable!("an enum with values is a struct (S33)");
        };
        let info = &self.analysis.structs[name];
        let types = info.values_of(variant);
        let mut given = Vec::new();
        for (n, (value, ty)) in values.iter().zip(&types).enumerate() {
            let mut items = self.given(value, ty);
            self.hold(&mut items, values[n + 1..].iter());
            given.push((value_field(variant, n), items));
        }
        let mut all = Vec::new();
        for (field, ty) in &info.fields {
            let own = given.iter().position(|(name, _)| name == field);
            all.extend(match (own, ty) {
                (Some(own), _) => given.swap_remove(own).1,
                (None, Type::Enum(name)) if &**field == TAG => {
                    let tag = variant_const(self.analysis, name, variant);
                    vec![Arg::Scalar(tag.into())]
                }
                (None, ty) => self.undef(ty),
            });
        }
        all
    }

    /// The value of an argument for a parameter of type `ty`. A `null` has the
    /// parameter's type, such as `Building` (SEMANTICS.md S19).
    pub(super) fn given(&mut self, arg: &Expr, ty: &Type) -> Vec<Arg> {
        let items = self.expr(arg);
        match (&items[..], Scalar::of(ty)) {
            ([Arg::Scalar(x)], Some(ty)) if *x == Operand::null(Scalar::Unit) => {
                vec![Arg::Scalar(Operand::null(ty))]
            }
            _ => items,
        }
    }

    /// `number(e)`: what stands for `e` in MLOG already (SEMANTICS.md S25).
    fn number(&mut self, arg: &Expr) -> Vec<Arg> {
        let value = self.scalar(arg);
        vec![Arg::Scalar(self.numbered(value, self.scalar_type(arg.id)))]
    }

    /// The number of `value`, a variant or a `bool`.
    pub(super) fn numbered(&mut self, value: Operand, ty: Scalar) -> Operand {
        let numbers = match ty {
            Scalar::Enum(name) => {
                let variants = &self.analysis.enums[&*name].variants;
                variants.values().copied().collect()
            }
            _ => vec![0, 1],
        };
        let ends = numbers.iter().min().zip(numbers.iter().max());
        let number = self.b.value(Scalar::Number);
        self.b.f[number].range = ends.map(|(a, b)| Range::integers(*a as f64, *b as f64));
        self.b.emit(Instr::Op {
            dest: number,
            kind: OpKind::Number,
            args: vec![value],
        });
        number.into()
    }

    /// `copy(&x)`: what `x` holds, in storage of its own (SEMANTICS.md S24).
    fn copied(&mut self, arg: &Expr) -> Vec<Arg> {
        let lent = match &arg.kind {
            ExprKind::Unary {
                op: UnaryOp::Borrow,
                operand,
            } => operand,
            _ => arg,
        };
        if !lent.is_place() && !self.is_constant(lent) {
            // A temporary value is no one else's.
            return self.expr(lent);
        }
        let place = self.place(lent);
        let accesses = self.resolve(place);
        let items = accesses.iter().map(|access| match self.read(access) {
            Arg::Array(a) if matches!(&access.at, AccessTo::Array(_, at) if at.is_empty()) => {
                Arg::Array(self.snapshot(a))
            }
            item => item,
        });
        items.collect()
    }

    fn builtin(&mut self, name: &str, args: &[Expr]) -> Vec<Arg> {
        if name == NUMBER {
            return self.number(&args[0]);
        }
        if name == COPY {
            return self.copied(&args[0]);
        }
        if name == "print" {
            // Once every value is known, as for any other call (S13).
            let text = self.text(args, &[]);
            self.print(text);
            return Vec::new();
        }
        let values: Vec<Operand> = args.iter().map(|a| self.scalar(a)).collect();
        let result = match name {
            "rand" => {
                // A new number each time: it reads the game's random state, so
                // it is never merged, moved out of a loop or folded.
                let v = self.b.value(Scalar::Number);
                self.mindustry(vec![v], "rand", values, Effect::Reads);
                v.into()
            }
            _ => {
                let kind = math_operation(name).expect("a math function");
                self.b.op(kind, Scalar::Number, &values)
            }
        };
        vec![Arg::Scalar(result)]
    }

    /// A Mindustry operation (MINDUSTRY.md §5): one `mindustry` instruction,
    /// its receiver first.
    fn operation(&mut self, expr: &Expr, op: &Operation, callee: &Expr, args: &[Expr]) -> Vec<Arg> {
        let mut operands = Vec::new();
        let mut text = None;
        if op.has_receiver() {
            let ExprKind::Field { target, .. } = &callee.kind else {
                unreachable!("a method is called on its receiver");
            };
            operands.push(self.scalar(target));
        }
        for (n, (arg, (_, ty))) in args.iter().zip(&op.params).enumerate() {
            if ty.is_empty() {
                text = Some(self.text(&args[n..=n], &args[n + 1..]));
                continue;
            }
            operands.push(match &arg.kind {
                ExprKind::Name(name) if op.name == SYNC => Const::Str(Name::new(&**name)).into(),
                ExprKind::Constant(name) if matches!(op.method(), "sensor" | SET_PROP) => {
                    Operand::Symbol(Name::new(&**name), self.scalar_type(arg.id))
                }
                ExprKind::Variant {
                    enumeration,
                    variant,
                } if matches!(ty[..], [Type::Enum(_)]) => {
                    variant_const(self.analysis, enumeration, variant).into()
                }
                _ => self.scalar(arg),
            });
        }
        // What the instruction shows is what was printed (MINDUSTRY.md W13).
        if let Some(text) = text {
            self.mindustry(vec![], TEXT_START, vec![], Effect::Writes);
            self.print(text);
        }
        // A marker is its number, which the program chose (W11).
        if op.returns == Type::Marker {
            let id = operands[usize::from(op.name == "Marker.new")];
            if op.name == "Marker.new" {
                self.mindustry(vec![], op.name, operands, Effect::Writes);
            }
            return vec![Arg::Scalar(id)];
        }
        if op.name == PACK_COLOR
            && let [
                Operand::Const(Const::Number(r)),
                Operand::Const(Const::Number(g)),
                Operand::Const(Const::Number(b)),
                Operand::Const(Const::Number(a)),
            ] = operands[..]
        {
            let color = pack_color([r, g, b, a].map(Number::to_f64));
            return vec![Arg::Scalar(Const::Number(Number::Float(color)).into())];
        }
        let effect = match op.touches {
            Touches::Nothing => Effect::Pure,
            Touches::Reads => Effect::Reads,
            Touches::Writes => Effect::Writes,
        };
        let returns = self.type_of(expr.id);
        if op.returns == Type::Never {
            self.show_drawings();
            self.mindustry(vec![], op.name, operands, effect);
            self.b.terminate(Terminator::Unreachable);
            return Vec::new();
        }
        if *returns == Type::Unit {
            self.mindustry(vec![], op.name, operands, effect);
            return Vec::new();
        }
        if matches!(returns, Type::Struct(_)) {
            // One destination per field: `Spot` (MINDUSTRY.md §2.2).
            let leaves = self.leaves.of(returns);
            let fields: Vec<ValueId> = leaves.iter().map(|l| self.b.value(l.ty)).collect();
            let results = fields.iter().map(|v| Arg::Scalar((*v).into())).collect();
            self.with_temps(op, fields, operands, effect);
            return results;
        }
        let ty = self.scalar_type(expr.id);
        // MLOG gives a bool as 1 or 0, or null for a null unit or building:
        // `!= 0` makes it a bool (MINDUSTRY.md W3). What answers for a world
        // processor is 1 or 0, but for a flag without a name (W10).
        let is_bit = op.method() == "within"
            || op.world
                && (op.name != "get_flag" || matches!(operands[0], Operand::Const(Const::Str(_))));
        let normalize = ty == Scalar::Bool && !is_bit;
        // `sensor @team` gives the team's id (MINDUSTRY.md W3).
        let numbered = ty == Scalar::Team && op.touches == Touches::Reads;
        let result = self.b.value(if normalize || numbered {
            Scalar::Number
        } else {
            ty
        });
        self.with_temps(op, vec![result], operands, effect);
        let mut value: Operand = result.into();
        if normalize {
            let zero = Operand::number(0);
            value = self.b.op(OpKind::NotEqual, Scalar::Bool, &[value, zero]);
        } else if numbered {
            let team = self.b.value(Scalar::Team);
            self.mindustry(vec![team], TEAM_OF, vec![value], Effect::Pure);
            value = team.into();
        }
        vec![Arg::Scalar(value)]
    }

    /// Adds an operation, with the destinations nothing reads.
    fn with_temps(
        &mut self,
        op: &Operation,
        mut dests: Vec<ValueId>,
        operands: Vec<Operand>,
        effect: Effect,
    ) {
        for _ in 0..op.temps {
            dests.push(self.b.value(Scalar::Number));
        }
        self.mindustry(dests, op.name, operands, effect);
    }
}

/// A part of a text, whose value is known.
enum Printed {
    /// The operation that prints it, and what that is given.
    Value(&'static str, Operand),
    /// The function of its type that prints it (SEMANTICS.md S53).
    Shown(Str, Evaluated),
}

/// What `args` print, one after the other: an f-string prints each of its parts.
fn parts<'e>(args: &'e [Expr], all: &mut Vec<&'e Expr>) {
    for arg in args {
        match &arg.kind {
            ExprKind::Format(inner) => parts(inner, all),
            _ => all.push(arg),
        }
    }
}

impl Lowerer<'_> {
    /// What `print` prints of its arguments, all evaluated: each part of an f-string
    /// (SEMANTICS.md S36), and the character of `print_char(…)` (MINDUSTRY.md W13). What
    /// comes `later` is evaluated before any is printed.
    fn text(&mut self, args: &[Expr], later: &[Expr]) -> Vec<Printed> {
        let mut all = Vec::new();
        parts(args, &mut all);
        let mut text = Vec::new();
        for (n, arg) in all.iter().enumerate() {
            let rest = all[n + 1..].iter().copied().chain(later);
            text.push(self.text_part(arg, rest));
        }
        text
    }

    fn text_part<'e>(
        &mut self,
        arg: &Expr,
        later: impl Iterator<Item = &'e Expr> + Clone,
    ) -> Printed {
        let analysis = self.analysis;
        if let Some(name) = analysis.shows.get(&arg.id) {
            let sig = analysis.signature(name).expect("a function");
            // As it is now, like any other part, also where a later one changes it.
            let mut items = self.given(arg, sig.params[0].1.referent());
            for item in &mut items {
                if let Arg::Array(a) = item
                    && !self.temps.contains(a)
                    && later.clone().any(|e| self.may_change(e))
                {
                    *a = self.snapshot(*a);
                }
            }
            return Printed::Shown(name.clone(), Evaluated::Items(items));
        }
        if let ExprKind::Call { args, .. } = &arg.kind
            && let Some(op) = analysis.operations.get(&arg.id)
            && op.prints()
        {
            return Printed::Value(op.name, self.scalar(&args[0]));
        }
        Printed::Value("print", self.scalar(arg))
    }

    /// Whether running `expr` may change a variable of this body: it assigns to one, lends
    /// it to a call that may, or calls a function which uses the variables here.
    fn may_change(&self, expr: &Expr) -> bool {
        walk(Node::Expr(expr)).any(|node| match node {
            Node::Stmt(stmt) => {
                matches!(
                    stmt.kind,
                    StmtKind::Assign { .. } | StmtKind::AssignParts { .. }
                )
            }
            Node::Expr(e) => match &e.kind {
                ExprKind::Call { callee, .. } => {
                    let sig = match self.analysis.names.get(&callee.id) {
                        Some(Resolved::Function(name)) => self.analysis.signature(name),
                        _ => None,
                    };
                    let is_changed =
                        |t: &Type| matches!(t, Type::Ref { mutable: true, .. } | Type::Closure(_));
                    self.analysis.given.contains_key(&callee.id)
                        || sig.is_some_and(|s| s.params.iter().any(|(_, t)| is_changed(t)))
                }
                _ => false,
            },
            _ => false,
        })
    }

    fn print(&mut self, text: Vec<Printed>) {
        for part in text {
            if !self.b.is_reachable() {
                return;
            }
            match part {
                Printed::Value(_, Operand::Const(Const::Str(text))) if text.is_empty() => {}
                Printed::Value(name, x) => self.mindustry(vec![], name, vec![x], Effect::Writes),
                Printed::Shown(name, value) => {
                    self.called(&name, vec![value]);
                }
            }
        }
    }
}
