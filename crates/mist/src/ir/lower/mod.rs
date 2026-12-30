//! Lowers a checked program to IR (IR.md §8).
//!
//! SSA is built while walking the AST (`ssa`). Every scalar a source
//! binding holds is a variable (I3). Arrays are storage objects, one per
//! array-typed leaf (I4).
//!
//! Lowering relies on the checker's [`Analysis`] and only runs on programs
//! without errors.

mod buffers;
mod calls;
mod constants;
mod equality;
mod expressions;
mod leaves;
mod places;
mod ssa;

use std::rc::Rc;

use indexmap::IndexMap;
use rustc_hash::{FxHashMap, FxHashSet};

use self::leaves::{Leaf, LeafTable};
use self::ssa::{Builder, VarId};
use super::nodes::*;
use crate::intern::Name;
use crate::semantics::{Analysis, BindingId, Resolved, Type};
use crate::syntax::ast::{self, Expr, ExprKind, NodeId, Param, StmtKind, Target};
use crate::syntax::walk::{Node, walk};

/// Lowers a program without errors. With `is_unsafe`, all of it counts as
/// inside an `unsafe` block, function bodies too (SEMANTICS.md S20).
pub fn lower<'a>(program: &'a ast::Program, analysis: &'a Analysis, is_unsafe: bool) -> Program {
    assert!(analysis.is_ok(), "lowering needs a program without errors");
    let declared = program.functions().map(|(_, f)| (&*f.name, f));
    let mut lowerer = Lowerer {
        analysis,
        functions: declared.collect(),
        leaves: LeafTable::new(analysis),
        b: Builder::new(Name::default()),
        arrays: Arrays::default(),
        slots: FxHashMap::default(),
        temps: FxHashSet::default(),
        mut_params: Vec::new(),
        returns: Type::Unit,
        loops: Vec::new(),
        exits: Vec::new(),
        canvas: None,
        is_unsafe,
    };
    let mut functions: IndexMap<Name, Function> = IndexMap::new();
    for (_, f) in program.functions() {
        let lowered = lowerer.function(&f.name, &f.params, |l| l.block(&f.body));
        functions.insert(Name::new(&*f.name), lowered);
    }
    for (name, closure, in_unsafe) in closures(program, analysis) {
        lowerer.is_unsafe = is_unsafe || in_unsafe;
        let lowered = lowerer.function(name, &closure.params, |l| l.expr(&closure.body));
        functions.insert(Name::new(name), lowered);
    }
    lowerer.is_unsafe = is_unsafe;
    let used = analysis.names.values().filter_map(|name| match name {
        Resolved::Binding(id) => Some(*id),
        Resolved::Function(_) => None,
    });
    let used: FxHashSet<BindingId> = used.collect();
    let main = lowerer.main(program.statements(), &used);
    let mut lowered = Program {
        functions,
        arrays: lowerer.arrays,
        enums: (analysis.enums.iter())
            .map(|(name, info)| {
                let variants = info.variants.iter();
                let variants = variants.map(|(v, n)| (Name::new(&**v), *n)).collect();
                (Name::new(&**name), variants)
            })
            .collect(),
        links: analysis.links.values().map(|b| Name::new(&**b)).collect(),
        allocation: analysis.allocation.clone(),
        ..Program::new(main)
    };
    buffers::settle(&mut lowered);
    mark_effects(&mut lowered);
    lowered
}

/// Each closure, by the name of the function it became, and whether it is written in
/// an `unsafe` block, which covers it (SEMANTICS.md S20, S32).
fn closures<'a>(
    program: &'a ast::Program,
    analysis: &'a Analysis,
) -> Vec<(&'a str, &'a ast::Closure, bool)> {
    if analysis.closures.is_empty() {
        return Vec::new();
    }
    let bodies = program.functions().map(|(_, f)| Node::Block(&f.body));
    let roots: Vec<Node> = bodies.chain(program.statements().map(Node::Stmt)).collect();
    let mut found = Vec::new();
    let mut covered = FxHashSet::default();
    for node in roots.into_iter().flat_map(walk) {
        match node {
            Node::Block(b) if b.is_unsafe => {
                covered.extend(walk(node).filter_map(|inner| match inner {
                    Node::Expr(e) if matches!(e.kind, ExprKind::Closure(_)) => Some(e.id),
                    _ => None,
                }));
            }
            Node::Expr(e) => {
                if let ExprKind::Closure(c) = &e.kind
                    && let Some(info) = analysis.closures.get(&e.id)
                {
                    found.push((&*info.name, c, covered.contains(&e.id)));
                }
            }
            _ => {}
        }
    }
    found
}

/// Records which functions may read or change world state (I6, I7).
pub fn mark_effects(program: &mut Program) {
    let touches =
        |i: &Instr| matches!(i, Instr::Mindustry { effect, .. } if *effect != Effect::Pure);
    for f in program.each_function_mut() {
        let any = f.instrs().any(touches);
        f.world_effects = any;
    }
    loop {
        let mut found = Vec::new();
        for f in program.each_function().filter(|f| !f.world_effects) {
            let calls_one = f.instrs().any(|i| {
                matches!(i, Instr::Call { function, .. }
                    if program.functions[function].world_effects)
            });
            if calls_one {
                found.push(f.name);
            }
        }
        if found.is_empty() {
            return;
        }
        for f in program.each_function_mut() {
            f.world_effects |= found.contains(&f.name);
        }
    }
}

/// Where one leaf of a binding is kept.
enum Slot {
    Var(VarId),
    Array(ArrayId),
    /// The element that indices select, which a `for` loop's variable refers
    /// to (SEMANTICS.md S17).
    Part(ArrayId, Vec<Operand>),
}

struct Loop {
    node: NodeId,
    continue_to: BlockId,
    break_to: BlockId,
    /// Where the values that a `break` gives go.
    results: Vec<Arg>,
}

struct Lowerer<'a> {
    analysis: &'a Analysis,
    /// The program's functions, by name.
    functions: FxHashMap<&'a str, &'a ast::Function>,
    leaves: LeafTable<'a>,
    b: Builder,
    arrays: Arrays,
    /// Each binding declared so far, leaf by leaf.
    slots: FxHashMap<BindingId, Vec<Slot>>,
    /// Arrays made for one value only, that a binding may adopt.
    temps: FxHashSet<ArrayId>,
    mut_params: Vec<BindingId>,
    /// What the function being lowered returns.
    returns: Type,
    /// The canvas that the function takes, if it takes one (MINDUSTRY.md W12).
    canvas: Option<BindingId>,
    loops: Vec<Loop>,
    /// What the end of each block around does, innermost last, and the number of loops
    /// outside it: an exit past the block does it too.
    exits: Vec<(Exit, usize)>,
    /// Whether what is lowered now is inside an `unsafe` block, or the whole
    /// program counts as one (SEMANTICS.md S20).
    is_unsafe: bool,
}

/// What a block does wherever it is left.
#[derive(Clone, Copy)]
enum Exit {
    /// Of `ubind … release` (MINDUSTRY.md W5).
    Unbind(ValueId),
    /// Of `draw` (W12).
    Flush(Operand),
}

impl<'a> Lowerer<'a> {
    // Types and leaves.

    fn type_of(&self, node: NodeId) -> &'a Type {
        &self.analysis.types[&node]
    }

    /// The scalar type of a node. One that never finishes, or has no value,
    /// has none: its value is never used, and any type will do.
    fn scalar_type(&self, node: NodeId) -> Scalar {
        Scalar::of(self.type_of(node)).unwrap_or(Scalar::Number)
    }

    /// The value of a type where no code runs.
    fn undef(&mut self, ty: &Type) -> Vec<Arg> {
        let leaves = self.leaves.of(ty);
        leaves
            .iter()
            .map(|leaf| {
                if leaf.is_array() {
                    Arg::Array(self.temp_array(leaf))
                } else {
                    Arg::Scalar(Operand::Undef(leaf.ty))
                }
            })
            .collect()
    }

    fn new_array(&mut self, leaf: &Leaf, hint: Name) -> ArrayId {
        self.arrays.add(Array {
            element: leaf.ty,
            dims: leaf.dims.clone(),
            hint,
            layout: None,
        })
    }

    fn temp_array(&mut self, leaf: &Leaf) -> ArrayId {
        let a = self.new_array(leaf, Name::default());
        self.temps.insert(a);
        a
    }

    fn binding_leaves(&mut self, id: BindingId) -> Rc<[Leaf]> {
        self.leaves.of(&self.analysis.binding(id).ty)
    }

    /// Adds an instruction that reads or writes an array element, unchecked
    /// in an `unsafe` block (SEMANTICS.md S20).
    fn elem(&mut self, array: ArrayId, indices: Vec<Operand>) -> ValueId {
        let dest = self.b.value(Scalar::ElemRef);
        self.b.emit(Instr::Elem {
            dest,
            array,
            indices,
            checked: !self.is_unsafe,
            is_unsafe: self.is_unsafe,
        });
        dest
    }

    fn copy_array(
        &mut self,
        dest: ArrayId,
        dest_indices: Vec<Operand>,
        src: ArrayId,
        src_indices: Vec<Operand>,
    ) {
        self.b.emit(Instr::CopyArray {
            dest,
            dest_indices,
            src,
            src_indices,
            is_unsafe: self.is_unsafe,
        });
    }

    /// A new array with the elements of `a`.
    fn snapshot(&mut self, a: ArrayId) -> ArrayId {
        let copy = self.arrays.add(Array {
            element: self.arrays[a].element,
            dims: self.arrays[a].dims.clone(),
            hint: Name::default(),
            layout: None,
        });
        self.temps.insert(copy);
        self.copy_array(copy, Vec::new(), a, Vec::new());
        copy
    }

    /// Keeps a value while `later` is evaluated. An array moved out of a
    /// binding is still the binding's storage, so it is copied if `later`
    /// gives the binding a new value, as in `f(v, { v = [7, 8]; 0 })` (I4).
    fn hold<'e>(&mut self, items: &mut [Arg], later: impl Iterator<Item = &'e Expr> + Clone) {
        for item in items {
            if let Arg::Array(a) = item
                && !self.temps.contains(a)
                && later.clone().any(|e| self.assigns(e, *a))
            {
                *a = self.snapshot(*a);
            }
        }
    }

    /// Whether `expr` assigns the binding that `a` is the storage of. A moved
    /// binding takes nothing but a whole new value (SEMANTICS.md S12).
    fn assigns(&self, expr: &Expr, a: ArrayId) -> bool {
        walk(Node::Expr(expr)).any(|node| {
            let Node::Stmt(stmt) = node else {
                return false;
            };
            let targets = match &stmt.kind {
                StmtKind::Assign { target, .. } => vec![target],
                StmtKind::AssignParts { targets, .. } => {
                    targets.iter().flat_map(Target::places).collect()
                }
                _ => return false,
            };
            targets.into_iter().any(|target| {
                let binding = self.analysis.named_binding(target.id);
                let slots = binding.and_then(|b| self.slots.get(&b));
                slots.is_some_and(|slots| {
                    let holds = |s: &Slot| matches!(s, Slot::Array(b) if *b == a);
                    slots.iter().any(holds)
                })
            })
        })
    }

    fn mindustry(&mut self, dests: Vec<ValueId>, name: &str, args: Vec<Operand>, effect: Effect) {
        self.b.emit(Instr::Mindustry {
            dests,
            name: Name::new(name),
            args,
            effect,
        });
    }

    // Functions.

    fn function(
        &mut self,
        name: &str,
        declared: &[Param],
        body: impl FnOnce(&mut Self) -> Vec<Arg>,
    ) -> Function {
        self.b = Builder::new(Name::new(name));
        self.mut_params.clear();
        let captured = self.analysis.captures.get(name).into_iter().flatten();
        self.canvas = (declared.iter().map(|p| self.analysis.declared[&p.id]))
            .chain(captured.map(|(&id, _)| id))
            .find(|id| self.analysis.binding(*id).ty == Type::Canvas);
        let mut params = Vec::new();
        for p in declared {
            let binding = self.analysis.declared[&p.id];
            let ty = &self.analysis.binding(binding).ty;
            if matches!(ty, Type::Ref { mutable: true, .. }) {
                self.mut_params.push(binding);
            }
            params.extend(self.param(binding));
        }
        // What it uses of the variables of others comes after its own (S32).
        for (&binding, &mutable) in self.analysis.captures.get(name).into_iter().flatten() {
            if mutable {
                self.mut_params.push(binding);
            }
            params.extend(self.param(binding));
        }
        let returns = &self.analysis.functions[name].returns;
        self.returns = returns.clone();
        let mut results: Vec<Shape> = self.result_leaves(returns).iter().map(shape).collect();
        for binding in self.mut_params.clone() {
            let leaves = self.binding_leaves(binding);
            results.extend(leaves.iter().filter(|l| !l.is_array()).map(shape));
        }
        let items = body(self);
        self.ret(items);
        let b = std::mem::replace(&mut self.b, Builder::new(Name::default()));
        let mut f = b.finish();
        // A `null` has the result's type (SEMANTICS.md S19).
        for b in (0..f.block_count()).map(BlockId::from) {
            if let Terminator::Return(values) = &mut f[b].terminator {
                for (value, result) in values.iter_mut().zip(&results) {
                    if let (Arg::Scalar(x), Shape::Scalar(ty)) = (value, result)
                        && *x == Operand::null(Scalar::Unit)
                    {
                        *x = Operand::null(*ty);
                    }
                }
            }
        }
        f.params = params;
        f.results = results;
        f
    }

    fn param(&mut self, binding: BindingId) -> Vec<Dest> {
        let name = &self.analysis.binding(binding).name;
        let mut slots = Vec::new();
        let mut params = Vec::new();
        for leaf in self.binding_leaves(binding).iter() {
            let hint = leaf.path.hint(name);
            if leaf.is_array() {
                let a = self.new_array(leaf, hint);
                slots.push(Slot::Array(a));
                params.push(Dest::Array(a));
            } else {
                let v = self.b.named_value(leaf.ty, hint);
                let var = self.b.declare(leaf.ty, hint);
                self.b.write(var, v.into());
                slots.push(Slot::Var(var));
                params.push(Dest::Value(v));
            }
        }
        self.slots.insert(binding, slots);
        params
    }

    fn ret(&mut self, mut values: Vec<Arg>) {
        if matches!(self.returns, Type::Closure(_)) && self.b.is_reachable() {
            values = self.carried(&self.returns.clone());
        }
        for binding in &self.mut_params {
            for slot in &self.slots[binding] {
                if let Slot::Var(var) = slot {
                    values.push(Arg::Scalar(self.b.read(*var)));
                }
            }
        }
        self.b.terminate(Terminator::Return(values));
    }

    fn main<'s>(
        &mut self,
        statements: impl Iterator<Item = &'s ast::Stmt>,
        used: &FxHashSet<BindingId>,
    ) -> Function {
        self.mut_params.clear();
        self.canvas = None;
        self.b = Builder::new(Name::new("main"));
        self.constant_arrays(used);
        for stmt in statements {
            self.stmt(stmt);
        }
        self.b.terminate(Terminator::End);
        std::mem::replace(&mut self.b, Builder::new(Name::default())).finish()
    }
}

fn shape(leaf: &Leaf) -> Shape {
    if leaf.is_array() {
        Shape::Array(ArrayShape {
            element: leaf.ty,
            dims: leaf.dims.clone(),
        })
    } else {
        Shape::Scalar(leaf.ty)
    }
}
