//! Building a function in SSA form, with the algorithm of Braun et al.,
//! "Simple and Efficient Construction of Static Single Assignment Form"
//! (2013). A *variable* is a scalar that a source binding holds (I3).

use rustc_hash::FxHashMap;

use crate::intern::Name;
use crate::ir::nodes::*;
use crate::mlog::{Cmp, OpKind};

/// A variable of the function being built.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VarId(usize);

struct Var {
    ty: Scalar,
    hint: Name,
    /// The variable's value at the end of each block that sets or reads it.
    defs: FxHashMap<BlockId, Operand>,
}

/// What the builder knows about a block that the IR doesn't keep.
#[derive(Default)]
struct BlockState {
    /// Whether every block that jumps to it is known.
    sealed: bool,
    terminated: bool,
    preds: Vec<BlockId>,
    /// The parameters made before it was sealed, whose arguments are missing.
    incomplete: Vec<(VarId, ValueId)>,
}

/// A read of a variable that waits for its value at the end of a block
/// before.
struct Waiting {
    var: VarId,
    block: BlockId,
    kind: Wait,
}

enum Wait {
    /// `block` has one predecessor: its value is the one there.
    Only(BlockId),
    /// The arguments for the parameter `param` of `block`, one for each of
    /// `preds`; `next` is the one it waits for.
    Args {
        param: ValueId,
        preds: Vec<BlockId>,
        next: usize,
        /// Whether the read then gives `block` the parameter as its value,
        /// which it already has when the block is being sealed.
        defines: bool,
    },
}

impl Waiting {
    fn source(&self) -> Option<BlockId> {
        match &self.kind {
            Wait::Only(pred) => Some(*pred),
            Wait::Args { preds, next, .. } => preds.get(*next).copied(),
        }
    }
}

pub struct Builder {
    pub f: Function,
    /// The block instructions go to; `None` after a `return`, `break` or
    /// `continue`, where code never runs.
    pub block: Option<BlockId>,
    states: Vec<BlockState>,
    vars: Vec<Var>,
    /// The arguments of each edge, by its block and place in the terminator.
    edge_args: FxHashMap<(BlockId, usize), FxHashMap<ValueId, Operand>>,
    /// The variable each block parameter made here stands for.
    param_vars: FxHashMap<ValueId, VarId>,
}

impl Builder {
    /// A function with an open entry block.
    pub fn new(name: Name) -> Builder {
        let mut b = Builder {
            f: Function::new(name),
            block: None,
            states: Vec::new(),
            vars: Vec::new(),
            edge_args: FxHashMap::default(),
            param_vars: FxHashMap::default(),
        };
        let entry = b.new_block();
        b.seal(entry);
        b.block = Some(entry);
        b
    }

    /// Whether code lowered now runs.
    pub fn is_reachable(&self) -> bool {
        self.block.is_some()
    }

    pub fn new_block(&mut self) -> BlockId {
        self.states.push(BlockState::default());
        self.f.add_block(Block::default())
    }

    /// Whether something jumps to `block`, which is still open.
    pub fn is_entered(&self, block: BlockId) -> bool {
        let state = &self.states[block.index()];
        !state.terminated && !state.preds.is_empty()
    }

    pub fn value(&mut self, ty: Scalar) -> ValueId {
        self.f.new_value(ty)
    }

    pub fn named_value(&mut self, ty: Scalar, hint: Name) -> ValueId {
        self.f.add_value(Value {
            ty,
            hint,
            range: None,
        })
    }

    pub fn emit(&mut self, instr: Instr) {
        if let Some(block) = self.block {
            self.f[block].instrs.push(instr);
        }
    }

    pub fn op(&mut self, kind: OpKind, ty: Scalar, args: &[Operand]) -> Operand {
        let dest = self.value(ty);
        self.emit(Instr::Op {
            dest,
            kind,
            args: args.to_vec(),
        });
        dest.into()
    }

    // Control flow.

    pub fn terminate(&mut self, terminator: Terminator) {
        let Some(block) = self.block.take() else {
            return;
        };
        let targets: Vec<BlockId> = terminator.edges().map(|e| e.target).collect();
        self.f[block].terminator = terminator;
        self.states[block.index()].terminated = true;
        for (n, target) in targets.iter().enumerate() {
            self.edge_args.entry((block, n)).or_default();
            self.states[target.index()].preds.push(block);
        }
        for (n, target) in targets.into_iter().enumerate() {
            if !self.states[target.index()].sealed {
                continue;
            }
            // Every parameter of a sealed block needs an argument now.
            for p in self.f[target].params.clone() {
                if let Some(var) = self.param_vars.get(&p) {
                    let value = self.read_at(*var, block);
                    self.set_arg(block, n, p, value);
                }
            }
        }
    }

    pub fn jump(&mut self, target: BlockId) {
        self.jump_with(target, Vec::new());
    }

    pub fn jump_with(&mut self, target: BlockId, args: Vec<(ValueId, Operand)>) {
        if let Some(block) = self.block {
            self.edge_args
                .insert((block, 0), args.into_iter().collect());
            self.terminate(Terminator::Jump(Edge::to(target)));
        }
    }

    pub fn branch(
        &mut self,
        cmp: Cmp,
        left: Operand,
        right: Operand,
        then: BlockId,
        otherwise: BlockId,
    ) {
        self.terminate(Terminator::Branch {
            cmp,
            left,
            right,
            then: Edge::to(then),
            otherwise: Edge::to(otherwise),
        });
    }

    fn set_arg(&mut self, block: BlockId, edge: usize, param: ValueId, value: Operand) {
        self.edge_args
            .get_mut(&(block, edge))
            .expect("an edge")
            .insert(param, value);
    }

    /// Says that no other block will jump to `block`.
    pub fn seal(&mut self, block: BlockId) {
        let at = block.index();
        if std::mem::replace(&mut self.states[at].sealed, true) {
            return;
        }
        let mut n = 0;
        while let Some(&(var, param)) = self.states[at].incomplete.get(n) {
            n += 1;
            self.run(Waiting {
                var,
                block,
                kind: Wait::Args {
                    param,
                    preds: self.states[at].preds.clone(),
                    next: 0,
                    defines: false,
                },
            });
        }
        self.states[at].incomplete.clear();
    }

    // Variables.

    pub fn declare(&mut self, ty: Scalar, hint: Name) -> VarId {
        self.vars.push(Var {
            ty,
            hint,
            defs: FxHashMap::default(),
        });
        VarId(self.vars.len() - 1)
    }

    pub fn write(&mut self, var: VarId, value: Operand) {
        if let Some(block) = self.block {
            self.write_at(var, value, block);
        }
    }

    fn write_at(&mut self, var: VarId, value: Operand, block: BlockId) {
        let var = &mut self.vars[var.0];
        if let Operand::Value(v) = value
            && self.f[v].hint.is_empty()
        {
            self.f[v].hint = var.hint;
        }
        var.defs.insert(block, value);
    }

    pub fn read(&mut self, var: VarId) -> Operand {
        match self.block {
            Some(block) => self.read_at(var, block),
            None => Operand::Undef(self.vars[var.0].ty),
        }
    }

    fn read_at(&mut self, var: VarId, block: BlockId) -> Operand {
        if let Some(value) = self.vars[var.0].defs.get(&block) {
            return *value;
        }
        match self.read_before(var, block) {
            Ok(value) => value,
            Err(waiting) => self.run(waiting),
        }
    }

    fn new_param(&mut self, block: BlockId, var: VarId) -> ValueId {
        let Var { ty, hint, .. } = self.vars[var.0];
        let param = self.named_value(ty, hint);
        self.f[block].params.push(param);
        self.param_vars.insert(param, var);
        param
    }

    /// Reads `var` in `block`, which doesn't define it: its value, or the
    /// read that waits for the value in a block before.
    fn read_before(&mut self, var: VarId, block: BlockId) -> Result<Operand, Waiting> {
        let state = &self.states[block.index()];
        let value = if !state.sealed {
            let param = self.new_param(block, var);
            self.states[block.index()].incomplete.push((var, param));
            param.into()
        } else {
            match state.preds[..] {
                [] => Operand::Undef(self.vars[var.0].ty),
                [pred] => {
                    return Err(Waiting {
                        var,
                        block,
                        kind: Wait::Only(pred),
                    });
                }
                _ => {
                    let preds = state.preds.clone();
                    let param = self.new_param(block, var);
                    self.write_at(var, param.into(), block);
                    return Err(Waiting {
                        var,
                        block,
                        kind: Wait::Args {
                            param,
                            preds,
                            next: 0,
                            defines: true,
                        },
                    });
                }
            }
        };
        self.write_at(var, value, block);
        Ok(value)
    }

    /// Finishes a read and every read it needs, each to the end before the
    /// one that needs it goes on. A variable is read back through the blocks
    /// before one block per step, so a long chain of blocks, from a long
    /// `and` chain or many `if`s in a row, would exhaust a recursion.
    fn run(&mut self, first: Waiting) -> Operand {
        let mut stack = vec![first];
        loop {
            let top = stack.last().expect("a read that waits");
            let var = top.var;
            let mut value = match top.source() {
                None => None,
                Some(source) => match self.vars[var.0].defs.get(&source) {
                    Some(known) => Some(*known),
                    None => match self.read_before(var, source) {
                        Ok(value) => Some(value),
                        Err(waiting) => {
                            stack.push(waiting);
                            continue;
                        }
                    },
                },
            };
            // Finish every read that this value was the last one for.
            while let Some(result) = self.feed(stack.last_mut().expect("a read"), value) {
                stack.pop();
                if stack.is_empty() {
                    return result;
                }
                value = Some(result);
            }
        }
    }

    /// Gives a read the value it waits for, or `None` if it waits for none.
    /// Returns what it read once it has them all.
    fn feed(&mut self, read: &mut Waiting, value: Option<Operand>) -> Option<Operand> {
        let (var, block) = (read.var, read.block);
        match &mut read.kind {
            Wait::Only(_) => {
                let value = value.expect("the value it waits for");
                self.write_at(var, value, block);
                Some(value)
            }
            Wait::Args {
                param,
                preds,
                next,
                defines,
            } => {
                let param = *param;
                if let Some(value) = value {
                    let pred = preds[*next];
                    *next += 1;
                    let edges: Vec<usize> = (self.f[pred].successors().enumerate())
                        .filter(|(_, target)| *target == block)
                        .map(|(n, _)| n)
                        .collect();
                    for n in edges {
                        self.set_arg(pred, n, param, value);
                    }
                }
                if *next < preds.len() {
                    return None;
                }
                if *defines {
                    self.write_at(var, param.into(), block);
                }
                Some(param.into())
            }
        }
    }

    // The finished function.

    /// Fills in jump arguments, and drops unreachable blocks and trivial
    /// block parameters.
    pub fn finish(mut self) -> Function {
        self.f.order = self.reachable();
        let mut incoming: Vec<Vec<(BlockId, usize)>> = vec![Vec::new(); self.f.block_count()];
        for (b, block) in self.f.each_block() {
            for (n, target) in block.successors().enumerate() {
                incoming[target.index()].push((b, n));
            }
        }
        let replaced = self.trivial_params(&incoming);
        for b in self.f.order.clone() {
            let targets: Vec<BlockId> = self.f[b].successors().collect();
            let args: Vec<Vec<Operand>> = targets
                .iter()
                .enumerate()
                .map(|(n, target)| {
                    let args = &self.edge_args[&(b, n)];
                    self.f[*target].params.iter().map(|p| args[p]).collect()
                })
                .collect();
            let replace = |x: Operand| resolve(&replaced, x);
            let block = &mut self.f[b];
            for (edge, args) in block.terminator.edges_mut().zip(args) {
                edge.args = args;
            }
            for instr in &mut block.instrs {
                instr.map_uses(replace);
            }
            block.terminator.map_uses(replace);
        }
        self.f
    }

    /// The reachable blocks in reverse postorder: each comes after the
    /// blocks that jump to it, loops aside.
    fn reachable(&self) -> Vec<BlockId> {
        let entry = BlockId(0);
        let mut order = Vec::new();
        let mut visited = vec![false; self.f.block_count()];
        visited[entry.index()] = true;
        let mut stack = vec![(entry, 0)];
        while let Some((block, n)) = stack.pop() {
            let Some(next) = self.f[block].successors().rev().nth(n) else {
                order.push(block);
                continue;
            };
            stack.push((block, n + 1));
            if !std::mem::replace(&mut visited[next.index()], true) {
                stack.push((next, 0));
            }
        }
        order.reverse();
        order
    }

    /// Removes every parameter that has one value whichever way its block is
    /// entered, and gives the values that take their places.
    fn trivial_params(
        &mut self,
        incoming: &[Vec<(BlockId, usize)>],
    ) -> FxHashMap<ValueId, Operand> {
        let mut replaced = FxHashMap::default();
        let mut changed = true;
        while changed {
            changed = false;
            for b in self.f.order.clone() {
                let edges = &incoming[b.index()];
                for p in self.f[b].params.clone() {
                    let mut given = edges
                        .iter()
                        .filter_map(|e| self.edge_args[e].get(&p))
                        .map(|x| resolve(&replaced, *x))
                        .filter(|x| *x != Operand::Value(p));
                    let Some(value) = given.next() else {
                        continue;
                    };
                    if !given.all(|x| x == value) {
                        continue;
                    }
                    replaced.insert(p, value);
                    self.f[b].params.retain(|q| *q != p);
                    for e in edges {
                        self.edge_args.get_mut(e).expect("an edge").remove(&p);
                    }
                    changed = true;
                }
            }
        }
        replaced
    }
}

/// What `x` stands for once replaced values are followed to the end.
fn resolve(replaced: &FxHashMap<ValueId, Operand>, mut x: Operand) -> Operand {
    while let Operand::Value(v) = x
        && let Some(y) = replaced.get(&v)
    {
        x = *y;
    }
    x
}
