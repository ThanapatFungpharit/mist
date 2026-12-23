//! Edits of a function's graph that the passes share.

use rustc_hash::FxHashMap;

use super::nodes::*;

/// What to put in the place of some values.
pub type Substitution = FxHashMap<ValueId, Operand>;

/// What `sub` finally puts in the place of `x`, following chains (`a → b`,
/// `b → c` replaces `a` by `c`).
fn resolve(sub: &Substitution, mut x: Operand) -> Operand {
    let mut steps = 0;
    while let Some(next) = x.value().and_then(|v| sub.get(&v)) {
        x = *next;
        steps += 1;
        assert!(steps <= sub.len(), "substitution cycle");
    }
    x
}

impl Function {
    /// The blocks that go to each block, by block: once for each edge.
    pub fn predecessors(&self) -> Vec<Vec<BlockId>> {
        let mut predecessors = vec![Vec::new(); self.block_count()];
        for (b, block) in self.each_block() {
            for s in block.successors() {
                predecessors[s.index()].push(b);
            }
        }
        predecessors
    }

    /// The edges into each block, by block: each as the block it leaves and
    /// its number there.
    pub fn incoming(&self) -> Vec<Vec<(BlockId, usize)>> {
        let mut incoming = vec![Vec::new(); self.block_count()];
        for (b, block) in self.each_block() {
            for (n, s) in block.successors().enumerate() {
                incoming[s.index()].push((b, n));
            }
        }
        incoming
    }

    /// Edge `n` out of block `b`.
    pub fn edge(&self, (b, n): (BlockId, usize)) -> &Edge {
        self[b].terminator.edges().nth(n).expect("an edge")
    }

    pub fn edge_mut(&mut self, (b, n): (BlockId, usize)) -> &mut Edge {
        self[b].terminator.edges_mut().nth(n).expect("an edge")
    }

    /// Copies blocks, giving each value they define a new one. Their edges
    /// still go where the originals' do. The copies aren't in `order` yet; they
    /// come in the order of `blocks`.
    pub(crate) fn clone_blocks(&mut self, blocks: &[BlockId]) -> Vec<BlockId> {
        let mut copies: Vec<Block> = blocks.iter().map(|b| self[*b].clone()).collect();
        let mut sub = Substitution::default();
        let mut renew = |v: &mut ValueId| {
            let new = self.add_value(self[*v]);
            sub.insert(*v, new.into());
            *v = new;
        };
        for block in &mut copies {
            block.params.iter_mut().for_each(&mut renew);
            for i in &mut block.instrs {
                i.for_each_def_mut(&mut renew);
            }
        }
        for block in &mut copies {
            for i in &mut block.instrs {
                i.map_uses(|x| replaced(&sub, x));
            }
            block.terminator.map_uses(|x| replaced(&sub, x));
        }
        copies.into_iter().map(|b| self.add_block(b)).collect()
    }

    /// Replaces every use of each value of `sub`, following chains.
    pub fn substitute(&mut self, sub: &Substitution) {
        if sub.is_empty() {
            return;
        }
        for k in 0..self.order.len() {
            let block = self.order[k];
            let block = &mut self[block];
            for instr in &mut block.instrs {
                instr.map_uses(|x| resolve(sub, x));
            }
            block.terminator.map_uses(|x| resolve(sub, x));
        }
    }

    /// Drops unreachable blocks and puts the rest in reverse postorder, the
    /// first successor first. Returns whether any block was dropped.
    pub fn reorder(&mut self) -> bool {
        let before = self.order.len();
        let mut order = self.postorder(|block| block.successors().rev().collect());
        order.reverse();
        self.order = order;
        self.order.len() != before
    }

    /// The reachable blocks in postorder, the successors of each entered in
    /// the order `successors` gives.
    pub(crate) fn postorder(&self, successors: impl Fn(&Block) -> Vec<BlockId>) -> Vec<BlockId> {
        let mut order = Vec::with_capacity(self.order.len());
        let mut visited = vec![false; self.block_count()];
        visited[self.entry().index()] = true;
        let mut stack = vec![(self.entry(), successors(&self[self.entry()]), 0)];
        while let Some((block, next, k)) = stack.last_mut() {
            let Some(s) = next.get(*k).copied() else {
                order.push(*block);
                stack.pop();
                continue;
            };
            *k += 1;
            if !std::mem::replace(&mut visited[s.index()], true) {
                stack.push((s, successors(&self[s]), 0));
            }
        }
        order
    }

    /// Removes block parameters whose arguments are all the same operand, or
    /// the parameter itself (a loop that doesn't change it).
    pub fn remove_trivial_params(&mut self) -> bool {
        let incoming = self.incoming();
        let mut sub = Substitution::default();
        let mut changed = true;
        while changed {
            changed = false;
            for k in 0..self.order.len() {
                let b = self.order[k];
                for n in (0..self[b].params.len()).rev() {
                    let param = self[b].params[n];
                    let Some(only) = self.only_argument(&incoming[b.index()], n, param, &sub)
                    else {
                        continue;
                    };
                    sub.insert(param, only);
                    self[b].params.remove(n);
                    for edge in &incoming[b.index()] {
                        self.edge_mut(*edge).args.remove(n);
                    }
                    changed = true;
                }
            }
        }
        self.substitute(&sub);
        !sub.is_empty()
    }

    /// The one operand but `param` that `edges` pass as argument `n`, if
    /// there is only one.
    fn only_argument(
        &self,
        edges: &[(BlockId, usize)],
        n: usize,
        param: ValueId,
        sub: &Substitution,
    ) -> Option<Operand> {
        let mut only = None;
        for edge in edges {
            let x = resolve(sub, self.edge(*edge).args[n]);
            if x == Operand::Value(param) || only == Some(x) {
                continue;
            }
            if only.replace(x).is_some() {
                return None;
            }
        }
        only
    }
}

/// What the parameters of a block become when it is entered by an edge with
/// `args`.
pub(crate) fn bind(params: &[ValueId], args: &[Operand]) -> Substitution {
    assert_eq!(params.len(), args.len(), "an argument for each parameter");
    params.iter().copied().zip(args.iter().copied()).collect()
}

/// `x`, or what `sub` puts in its place.
pub(crate) fn replaced(sub: &Substitution, x: Operand) -> Operand {
    x.value().and_then(|v| sub.get(&v)).copied().unwrap_or(x)
}
