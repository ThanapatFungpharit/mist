//! Lowers a checked program to IR (IR.md §8).
//!
//! SSA is built while walking the AST ([`ssa`]). Every scalar a source
//! binding holds is a variable (I3). Arrays are storage objects, one per
//! array-typed leaf (I4).
//!
//! Lowering relies on the checker's [`Analysis`] and only runs on programs
//! without errors.

mod calls;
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
use crate::semantics::{Analysis, BindingId, Type};
use crate::syntax::ast::{self, ItemKind, NodeId};

/// Lowers a program without errors. With `is_unsafe`, all of it counts as
/// inside an `unsafe` block, function bodies too (SEMANTICS.md S20).
pub fn lower(program: &ast::Program, analysis: &Analysis, is_unsafe: bool) -> Program {
    assert!(analysis.is_ok(), "lowering needs a program without errors");
    let mut lowerer = Lowerer {
        analysis,
        leaves: LeafTable::new(analysis),
        b: Builder::new(Name::default()),
        arrays: Arrays::default(),
        slots: FxHashMap::default(),
        temps: FxHashSet::default(),
        mut_params: Vec::new(),
        loops: Vec::new(),
        release: None,
        is_unsafe,
    };
    let functions: IndexMap<Name, Function> = program
        .items()
        .filter_map(|item| match &item.kind {
            ItemKind::Function(f) => Some((Name::new(&*f.name), lowerer.function(f))),
            _ => None,
        })
        .collect();
    let main = lowerer.main(program.statements());
    let names = |texts: &[crate::syntax::tokens::Str]| -> Vec<Name> {
        texts.iter().map(|t| Name::new(&**t)).collect()
    };
    let mut lowered = Program {
        functions,
        arrays: lowerer.arrays,
        enums: (analysis.enums.iter())
            .map(|(name, info)| (Name::new(&**name), names(&info.variants)))
            .collect(),
        links: analysis.links.values().map(|b| Name::new(&**b)).collect(),
        allocation: analysis.allocation,
        ..Program::new(main)
    };
    mark_effects(&mut lowered);
    lowered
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
#[derive(Clone, Copy)]
enum Slot {
    Var(VarId),
    Array(ArrayId),
}

struct Loop {
    continue_to: BlockId,
    break_to: BlockId,
}

struct Lowerer<'a> {
    analysis: &'a Analysis,
    leaves: LeafTable<'a>,
    b: Builder,
    arrays: Arrays,
    /// Each binding declared so far, leaf by leaf.
    slots: FxHashMap<BindingId, Vec<Slot>>,
    /// Arrays made for one value only, that a binding may adopt.
    temps: FxHashSet<ArrayId>,
    mut_params: Vec<BindingId>,
    loops: Vec<Loop>,
    /// The unit a `ubind … release` block unbinds, and the number of loops
    /// outside it: an exit past the block unbinds too (MINDUSTRY.md W5).
    release: Option<(ValueId, usize)>,
    /// Whether what is lowered now is inside an `unsafe` block, or the whole
    /// program counts as one (SEMANTICS.md S20).
    is_unsafe: bool,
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

    fn mindustry(&mut self, dests: Vec<ValueId>, name: &str, args: Vec<Operand>, effect: Effect) {
        self.b.emit(Instr::Mindustry {
            dests,
            name: Name::new(name),
            args,
            effect,
        });
    }

    // Functions.

    fn function(&mut self, node: &ast::Function) -> Function {
        self.b = Builder::new(Name::new(&*node.name));
        self.mut_params.clear();
        let mut params = Vec::new();
        for p in &node.params {
            let binding = self.analysis.declared[&p.id];
            let ty = &self.analysis.binding(binding).ty;
            if matches!(ty, Type::Ref { mutable: true, .. }) {
                self.mut_params.push(binding);
            }
            params.extend(self.param(binding));
        }
        let returns = &self.analysis.functions[&node.name].returns;
        let mut results: Vec<Shape> = self.leaves.of(returns).iter().map(shape).collect();
        for binding in self.mut_params.clone() {
            let leaves = self.binding_leaves(binding);
            results.extend(leaves.iter().filter(|l| !l.is_array()).map(shape));
        }
        let items = self.block(&node.body);
        self.ret(items);
        let b = std::mem::replace(&mut self.b, Builder::new(Name::default()));
        let mut f = b.finish();
        f.params = params;
        f.results = results;
        f.inline = node.inline;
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
        for binding in &self.mut_params {
            for slot in &self.slots[binding] {
                if let Slot::Var(var) = slot {
                    values.push(Arg::Scalar(self.b.read(*var)));
                }
            }
        }
        self.b.terminate(Terminator::Return(values));
    }

    fn main<'s>(&mut self, statements: impl Iterator<Item = &'s ast::Stmt>) -> Function {
        self.mut_params.clear();
        self.b = Builder::new(Name::new("main"));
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
