//! Running what follows from constants while compiling (OPTIMIZE.md O24).
//!
//! A run starts at a point of a function and goes the one way that constants decide,
//! into calls and round loops, with the arrays it writes. Where it can go no further, or
//! where a loop or a call is behind it, what is left of it takes its place: the
//! operations of the world that it passed, and a store for each element that something
//! still reads.

use rustc_hash::{FxHashMap, FxHashSet};

use super::sccp::character;
use crate::analysis::arrays::ArrayLiveness;
use crate::analysis::dominators::{Dominators, Loop, loops};
use crate::analysis::fold::{bool_of, fold, is_constant, number_of};
use crate::bits::BitSet;
use crate::intern::Name;
use crate::ir::*;
use crate::mlog::OpKind;

/// How many times the instructions of one run all those of a search may take.
const RUNS: usize = 4;
/// The most points where one run may end that are remembered.
const CHECKPOINTS: usize = 8;
/// How deep the calls of a run may go.
const MAX_DEPTH: usize = 10_000;
/// The most elements that the arrays of a run may have at once.
const MAX_ELEMENTS: usize = 100_000;
/// The most elements of an array that is left as a constant one: past this, storage has
/// no string for it (STORAGE.md §5.8).
const MAX_TABLE: usize = 4_000;
/// The numbers that characters of a string are.
const CHARACTERS: f64 = 65_536.0;

/// Replaces each part of function `n` that constants decide, and that has a loop or a
/// call, by what is left of it, a run taking at most `steps` instructions. It may leave
/// `room` more stores than the instructions it replaces. Returns how many more it left,
/// or `None` if nothing was replaced.
pub fn run_constants(program: &mut Program, n: usize, steps: usize, room: usize) -> Option<usize> {
    let mut grown = None;
    while let Some((f, more)) = find(program, n, steps, room - grown.unwrap_or(0)) {
        *program.nth_function_mut(n) = f;
        *grown.get_or_insert(0) += more;
    }
    grown
}

/// Where a run starts.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Start {
    /// Before an instruction of a block.
    At(BlockId, usize),
    /// On an edge, by its block and number.
    Edge(BlockId, usize),
}

impl Start {
    fn block(self) -> BlockId {
        match self {
            Start::At(b, _) | Start::Edge(b, _) => b,
        }
    }
}

/// What a value holds.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Held {
    /// A constant, or a value that is there without the run.
    Known(Operand),
    /// Element `at` of array `array` of the run.
    Element { array: usize, at: usize },
    /// Something that isn't followed.
    Unknown,
}

/// The elements of an array. One that the run hasn't written is `None`.
type Elements = Vec<Option<Held>>;

struct Frame<'a> {
    f: &'a Function,
    values: Vec<Held>,
    /// The arrays of the run that the function's stand for.
    arrays: FxHashMap<ArrayId, usize>,
    /// How many arrays the run had before the call.
    base: usize,
    block: BlockId,
    /// The instruction that is next, or the terminator after the last.
    at: usize,
}

/// A point where the run may end.
struct Checkpoint {
    /// How many of the instructions kept come before it.
    kept: usize,
    /// How many of the blocks that ran.
    ran: usize,
    values: Vec<(ValueId, Held)>,
    arrays: Vec<(ArrayId, Elements)>,
    end: End,
}

enum End {
    /// Along an edge, with these arguments.
    Edge(Edge),
    /// Before an instruction of a block.
    At(BlockId, usize),
}

/// The function that runs, and what of its shape a run needs.
struct Shape<'a> {
    f: &'a Function,
    dom: Dominators,
    loops: Vec<Loop>,
    /// The number of the innermost loop around each block.
    inner: Vec<Option<usize>>,
}

impl<'a> Shape<'a> {
    fn new(f: &'a Function) -> Shape<'a> {
        let dom = Dominators::new(f);
        let loops = loops(f, &dom);
        let mut inner: Vec<Option<usize>> = vec![None; f.block_count()];
        // The innermost come first.
        for (k, l) in loops.iter().enumerate() {
            for b in l.blocks() {
                inner[b.index()].get_or_insert(k);
            }
        }
        Shape {
            f,
            dom,
            loops,
            inner,
        }
    }

    /// Whether `b` is the header of a loop that `from` isn't in.
    fn enters_loop(&self, from: BlockId, b: BlockId) -> bool {
        let l = self.inner[b.index()].map(|k| &self.loops[k]);
        l.is_some_and(|l| l.header == b && !l.contains(from))
    }

    /// The innermost loop around both ends of an edge.
    fn around(&self, from: BlockId, to: BlockId) -> Option<usize> {
        let is_around = |l: &Loop| l.contains(from) && l.contains(to);
        self.loops.iter().position(is_around)
    }
}

/// The run can't go on.
struct Stuck;

struct Run<'a, 's> {
    program: &'a Program,
    shape: &'s Shape<'a>,
    /// The loop that the run stays in, for one lap at most.
    level: Option<usize>,
    /// The block that dominates all that it may run.
    top: BlockId,
    steps: usize,
    /// The function's own first, then the calls.
    frames: Vec<Frame<'a>>,
    arrays: Vec<Elements>,
    elements: usize,
    /// The values of the function that were set.
    touched: Vec<ValueId>,
    /// The instructions of the function that stay, in order.
    kept: Vec<Instr>,
    /// The blocks of the function that it was in, once each.
    ran: Vec<BlockId>,
    has_run: BitSet,
    /// Whether it has been through a loop or a call.
    has_worked: bool,
    checkpoints: Vec<Checkpoint>,
}

/// Function `n` with one run replaced, and how many instructions more it has.
fn find(program: &Program, n: usize, steps: usize, room: usize) -> Option<(Function, usize)> {
    let f = match program.functions.get_index(n) {
        Some((_, f)) => f,
        None => &program.main,
    };
    let shape = Shape::new(f);
    let is_call = |i: &Instr| matches!(i, Instr::Call { .. });
    if shape.loops.is_empty() && !f.instrs().any(is_call) {
        return None;
    }
    let mut left = steps * RUNS;
    // What each value is before the run.
    let mut values: Vec<Held> = (0..f.value_count())
        .map(|v| Held::Known(ValueId::from(v).into()))
        .collect();
    // The blocks that a run went through from before them: it knew more there.
    let mut covered = vec![false; f.block_count()];
    for b in &shape.dom.rpo {
        let mut starts = Vec::new();
        if !covered[b.index()] {
            starts.push(Start::At(*b, 0));
        }
        while let Some(start) = starts.pop() {
            let own = Frame {
                f,
                values,
                arrays: FxHashMap::default(),
                base: 0,
                block: start.block(),
                at: match start {
                    Start::At(_, at) => at,
                    Start::Edge(b, _) => f[b].instrs.len(),
                },
            };
            let mut run = Run::new(program, &shape, start, steps.min(left), own);
            let Stuck = run.go(start);
            left -= steps.min(left) - run.steps;
            let found = (run.checkpoints.iter().rev())
                .find_map(|checkpoint| replaced(program, f, start, &run, checkpoint, room));
            if found.is_some() {
                return found;
            }
            for b in run.ran.iter().filter(|b| run.is_at_level(**b)) {
                covered[b.index()] = true;
            }
            // On after what stopped it.
            let (block, at) = (run.frames[0].block, run.frames[0].at);
            let rest = f[block].instrs.get(at + 1..).unwrap_or_default();
            let is_new = matches!(start, Start::At(..)) || block != start.block();
            if is_new && run.is_at_level(block) {
                let matters = |i: &Instr| {
                    matches!(i, Instr::Store { .. } | Instr::CopyArray { .. }) || is_call(i)
                };
                if rest.iter().any(matters) {
                    starts.push(Start::At(block, at + 1));
                } else {
                    let ways = f[block].successors().enumerate();
                    let ways = ways.filter(|(_, to)| shape.enters_loop(block, *to));
                    starts.extend(ways.map(|(k, _)| Start::Edge(block, k)));
                }
            }
            values = std::mem::take(&mut run.frames[0].values);
            for v in &run.touched {
                values[v.index()] = Held::Known((*v).into());
            }
            if left == 0 {
                return None;
            }
        }
    }
    None
}

impl<'a, 's> Run<'a, 's> {
    fn new(
        program: &'a Program,
        shape: &'s Shape<'a>,
        start: Start,
        steps: usize,
        own: Frame<'a>,
    ) -> Run<'a, 's> {
        let (level, top) = match start {
            Start::At(b, _) => (shape.inner[b.index()], b),
            Start::Edge(b, n) => {
                let to = shape.f.edge((b, n)).target;
                (shape.around(b, to), to)
            }
        };
        Run {
            program,
            shape,
            level,
            top,
            steps,
            frames: vec![own],
            arrays: Vec::new(),
            elements: 0,
            touched: Vec::new(),
            kept: Vec::new(),
            ran: Vec::new(),
            has_run: BitSet::new(),
            has_worked: false,
            checkpoints: Vec::new(),
        }
    }

    fn go(&mut self, start: Start) -> Stuck {
        if let Start::Edge(b, n) = start {
            let dom = &self.shape.dom;
            let mut others = dom.predecessors[self.top.index()].iter();
            // The one way in: the others go round the loop.
            let is_only = others.all(|p| *p == b || dom.dominates(self.top, *p));
            let edge = self.shape.f.edge((b, n));
            if !is_only || self.take(edge).is_err() {
                return Stuck;
            }
        }
        loop {
            if let Err(stuck) = self.step() {
                if self.is_followed() {
                    let own = &self.frames[0];
                    self.may_end(End::At(own.block, own.at));
                }
                return stuck;
            }
        }
    }

    fn is_at_level(&self, b: BlockId) -> bool {
        self.shape.inner[b.index()] == self.level
    }

    /// Whether the function's own code runs, not in a loop: what it does is done once,
    /// and may stay.
    fn is_followed(&self) -> bool {
        self.frames.len() == 1 && self.is_at_level(self.frames[0].block)
    }

    fn frame(&mut self) -> &mut Frame<'a> {
        self.frames.last_mut().expect("a frame")
    }

    fn spend(&mut self, steps: usize) -> Result<(), Stuck> {
        self.steps = self.steps.checked_sub(steps).ok_or(Stuck)?;
        Ok(())
    }

    fn get(&self, x: Operand) -> Held {
        match x {
            Operand::Value(v) => self.frames[self.frames.len() - 1].values[v.index()],
            _ => Held::Known(x),
        }
    }

    fn set(&mut self, v: ValueId, held: Held) {
        if self.frames.len() == 1 {
            self.touched.push(v);
        }
        self.frame().values[v.index()] = held;
    }

    /// The constant that `x` is.
    fn constant(&self, x: Operand) -> Option<Operand> {
        match self.get(x) {
            Held::Known(x) if is_constant(x) => Some(x),
            _ => None,
        }
    }

    /// Runs one instruction or terminator.
    fn step(&mut self) -> Result<(), Stuck> {
        self.spend(1)?;
        let frame = self.frame();
        let (f, block, at) = (frame.f, frame.block, frame.at);
        if let Some(i) = f[block].instrs.get(at) {
            if let Instr::Call { function, args, .. } = i {
                return self.call(*function, args);
            }
            self.execute(f, i)?;
            self.frame().at += 1;
            return Ok(());
        }
        match &f[block].terminator {
            Terminator::Jump(edge) => self.take(edge),
            Terminator::Branch {
                cmp,
                left,
                right,
                then,
                otherwise,
            } => {
                let sides = [*left, *right].map(|x| self.constant(x));
                let [Some(left), Some(right)] = sides else {
                    return Err(Stuck);
                };
                let holds = fold(cmp.op(), &[left, right]).and_then(|c| bool_of(c.into()));
                self.take(if holds.ok_or(Stuck)? { then } else { otherwise })
            }
            Terminator::Return(values) if self.frames.len() > 1 => self.return_from(values),
            Terminator::Return(_) | Terminator::End | Terminator::Unreachable => Err(Stuck),
        }
    }

    /// Goes along an edge, if the run may go there.
    fn take(&mut self, edge: &'a Edge) -> Result<(), Stuck> {
        let args: Vec<Held> = edge.args.iter().map(|a| self.get(*a)).collect();
        if self.frames.len() == 1 {
            let to = edge.target;
            let is_inside = match self.level.map(|k| &self.shape.loops[k]) {
                Some(l) => l.contains(to) && l.header != to,
                None => true,
            } && self.shape.dom.dominates(self.top, to);
            if !is_inside || self.is_at_level(to) {
                let known = args.iter().map(|a| match a {
                    Held::Known(x) => Some(*x),
                    _ => None,
                });
                if let Some(args) = known.collect() {
                    self.may_end(End::Edge(Edge { target: to, args }));
                }
            }
            if !is_inside {
                return Err(Stuck);
            }
            if self.is_followed() && !self.is_at_level(to) {
                // The run may get stuck in the loop.
                let own = &self.frames[0];
                self.may_end(End::At(own.block, own.at));
            }
            self.has_worked |= !self.is_at_level(to);
            if self.has_run.insert(to.index()) {
                self.ran.push(to);
            }
        }
        let f = self.frame().f;
        for (p, x) in f[edge.target].params.iter().zip(args) {
            self.set(*p, x);
        }
        let frame = self.frame();
        frame.block = edge.target;
        frame.at = 0;
        Ok(())
    }

    /// Remembers this point, if there is something behind it that is worth replacing.
    fn may_end(&mut self, end: End) {
        if !self.has_worked {
            return;
        }
        if self.checkpoints.len() == CHECKPOINTS {
            self.checkpoints.remove(0);
        }
        let own = &self.frames[0];
        self.touched.sort_unstable();
        self.touched.dedup();
        let values = self.touched.iter().map(|v| (*v, own.values[v.index()]));
        let mut arrays: Vec<(ArrayId, Elements)> = (own.arrays.iter())
            .map(|(a, k)| (*a, self.arrays[*k].clone()))
            .collect();
        arrays.sort_unstable_by_key(|(a, _)| *a);
        self.checkpoints.push(Checkpoint {
            kept: self.kept.len(),
            ran: self.ran.len(),
            values: values.collect(),
            arrays,
            end,
        });
    }

    // Calls.

    fn call(&mut self, function: Name, args: &'a [Arg]) -> Result<(), Stuck> {
        let Some(f) = self.program.functions.get(&function) else {
            return Err(Stuck);
        };
        let has_array = |a: &Arg| matches!(a, Arg::Array(_));
        // After storage selection, a call says nothing of the arrays it shares.
        if self.frames.len() > MAX_DEPTH
            || self.program.storage.is_some() && args.iter().any(has_array)
        {
            return Err(Stuck);
        }
        if self.is_followed() {
            // The call may change arrays before it gets stuck.
            let own = &self.frames[0];
            self.may_end(End::At(own.block, own.at));
        }
        self.spend(f.value_count() / 32)?;
        let mut frame = Frame {
            f,
            values: vec![Held::Unknown; f.value_count()],
            arrays: FxHashMap::default(),
            base: self.arrays.len(),
            block: f.entry(),
            at: 0,
        };
        for (p, a) in f.params.iter().zip(args) {
            match (p, a) {
                (Dest::Value(p), Arg::Scalar(a)) => frame.values[p.index()] = self.get(*a),
                (Dest::Array(p), Arg::Array(a)) => {
                    let k = self.array(*a)?;
                    frame.arrays.insert(*p, k);
                    frame.base = self.arrays.len();
                }
                _ => return Err(Stuck),
            }
        }
        self.frames.push(frame);
        Ok(())
    }

    fn return_from(&mut self, values: &'a [Arg]) -> Result<(), Stuck> {
        enum Passed {
            Value(Held),
            Array(Elements),
        }
        let mut results = Vec::with_capacity(values.len());
        for v in values {
            results.push(match v {
                Arg::Scalar(x) => Passed::Value(self.get(*x)),
                Arg::Array(a) => {
                    let k = self.array(*a)?;
                    self.spend(self.arrays[k].len())?;
                    Passed::Array(self.arrays[k].clone())
                }
            });
        }
        let done = self.frames.pop().expect("a call");
        for elements in self.arrays.drain(done.base..) {
            self.elements -= elements.len();
        }
        let caller = self.frame();
        let Some(Instr::Call { dests, .. }) = caller.f[caller.block].instrs.get(caller.at) else {
            unreachable!("a call that waits");
        };
        caller.at += 1;
        for (d, x) in dests.iter().zip(results) {
            match (d, x) {
                (Dest::Value(d), Passed::Value(x)) => self.set(*d, x),
                (Dest::Array(d), Passed::Array(x)) => {
                    let k = self.array(*d)?;
                    self.arrays[k] = x;
                }
                _ => return Err(Stuck),
            }
        }
        self.has_worked |= self.is_followed();
        Ok(())
    }

    // Arrays.

    /// The array of the run that `a` is in the function that runs.
    fn array(&mut self, a: ArrayId) -> Result<usize, Stuck> {
        if let Some(k) = self.frame().arrays.get(&a) {
            return Ok(*k);
        }
        let size = usize::try_from(self.program.arrays[a].size()).map_err(|_| Stuck)?;
        self.elements += size;
        if self.elements > MAX_ELEMENTS {
            return Err(Stuck);
        }
        self.spend(size / 32)?;
        let k = self.arrays.len();
        self.arrays.push(vec![None; size]);
        self.frame().arrays.insert(a, k);
        Ok(k)
    }

    /// The place in `a` of what constant `indices` select, and its size.
    fn part(&self, a: ArrayId, indices: &[Operand]) -> Result<(usize, usize), Stuck> {
        let dims = &self.program.arrays[a].dims;
        let mut at = 0;
        for (x, size) in indices.iter().zip(dims) {
            let index = self.constant(*x).and_then(number_of).ok_or(Stuck)?.trunc();
            if !(0.0..*size as f64).contains(&index) {
                return Err(Stuck); // the program stops there
            }
            at = at * *size as usize + index as usize;
        }
        let size = dims[indices.len()..].iter().product::<u64>() as usize;
        Ok((at * size, size))
    }

    // Instructions.

    fn execute(&mut self, f: &Function, i: &Instr) -> Result<(), Stuck> {
        match i {
            Instr::Copy { dest, src } => self.set(*dest, self.get(*src)),
            Instr::Op { dest, kind, args } => {
                if let Some(x) = self.operate(*kind, args, f[*dest].ty) {
                    self.set(*dest, Held::Known(x));
                } else if self.is_followed() && self.keep(i) {
                } else {
                    self.set(*dest, Held::Unknown);
                }
            }
            Instr::TextRead { dest, codes, index } => {
                let found = self.constant(*index);
                match found.and_then(|index| character(codes, index, f[*dest].ty)) {
                    Some(x) => self.set(*dest, Held::Known(x)),
                    None if self.is_followed() && self.keep(i) => {}
                    None => self.set(*dest, Held::Unknown),
                }
            }
            Instr::Mindustry { dests, effect, .. } => {
                if self.is_followed() && self.keep(i) {
                } else if *effect == Effect::Pure {
                    dests.iter().for_each(|d| self.set(*d, Held::Unknown));
                } else {
                    return Err(Stuck);
                }
            }
            Instr::Check { index, size, .. } => match self.constant(*index) {
                Some(x) => {
                    let x = number_of(x).ok_or(Stuck)?.trunc();
                    if !(0.0..*size as f64).contains(&x) {
                        return Err(Stuck);
                    }
                }
                None if self.is_followed() && self.keep(i) => {}
                None => return Err(Stuck),
            },
            Instr::Elem {
                dest,
                array,
                indices,
                ..
            } => {
                let (at, _) = self.part(*array, indices)?;
                let array = self.array(*array)?;
                self.set(*dest, Held::Element { array, at });
            }
            Instr::Load { dest, elem } => {
                let Held::Element { array, at } = self.get((*elem).into()) else {
                    return Err(Stuck);
                };
                let x = self.arrays[array][at].ok_or(Stuck)?;
                self.set(*dest, x);
            }
            Instr::Store { elem, value } => {
                let Held::Element { array, at } = self.get((*elem).into()) else {
                    return Err(Stuck);
                };
                self.arrays[array][at] = Some(self.get(*value));
            }
            Instr::CopyArray {
                dest,
                dest_indices,
                src,
                src_indices,
                ..
            } => {
                let (to, size) = self.part(*dest, dest_indices)?;
                let (from, _) = self.part(*src, src_indices)?;
                let (dest, src) = (self.array(*dest)?, self.array(*src)?);
                self.spend(size)?;
                let part = self.arrays[src][from..from + size].to_vec();
                if part.contains(&None) {
                    return Err(Stuck);
                }
                self.arrays[dest][to..to + size].copy_from_slice(&part);
            }
            Instr::Slot { .. }
            | Instr::Address { .. }
            | Instr::Bank { .. }
            | Instr::TableName { .. }
            | Instr::Key { .. }
            | Instr::Call { .. }
            | Instr::Save { .. }
            | Instr::Restore(_) => return Err(Stuck),
        }
        Ok(())
    }

    /// Leaves an instruction in the program, with what its operands are known to be.
    /// Returns whether it could.
    fn keep(&mut self, i: &Instr) -> bool {
        let known = |x: &Operand| matches!(self.get(*x), Held::Known(_));
        if !i.uses().iter().all(known) {
            return false;
        }
        let mut i = i.clone();
        i.map_uses(|x| match self.get(x) {
            Held::Known(x) => x,
            _ => x,
        });
        for d in i.defs() {
            self.set(d, Held::Known(d.into()));
        }
        self.kept.push(i);
        true
    }

    /// The result of an operation, if it is certain (OPTIMIZE.md O4).
    fn operate(&self, kind: OpKind, args: &[Operand], ty: Scalar) -> Option<Operand> {
        let is_same = matches!(args, [a, b] if self.get(*a) == self.get(*b)
            && matches!(self.get(*a), Held::Known(Operand::Value(_))));
        let is_zero = |x: &Operand| self.constant(*x).and_then(number_of) == Some(0.0);
        if kind == OpKind::Sub && is_same || kind == OpKind::Mul && args.iter().any(is_zero) {
            return Some(Operand::number(0));
        }
        let constants: Option<Vec<Operand>> = args.iter().map(|a| self.constant(*a)).collect();
        let result = fold(kind, &constants?)?;
        Some(match (ty, number_of(result.into())) {
            // `and 1` into a bool (STORAGE.md §5.5).
            (Scalar::Bool, Some(x)) if x == 0.0 || x == 1.0 => Const::Bool(x == 1.0).into(),
            _ => result.into(),
        })
    }
}

/// `f` with the run up to `checkpoint` replaced by what is left of it, and how many
/// instructions more it has: `None` if something that isn't known is still needed, or if
/// it would grow by more than `room`.
fn replaced(
    program: &Program,
    f: &Function,
    start: Start,
    run: &Run,
    checkpoint: &Checkpoint,
    room: usize,
) -> Option<(Function, usize)> {
    let mut new = f.clone();
    let (rest, terminator) = match &checkpoint.end {
        End::Edge(edge) => (Vec::new(), Terminator::Jump(edge.clone())),
        End::At(b, k) => (f[*b].instrs[*k..].to_vec(), f[*b].terminator.clone()),
    };
    let landing = match start {
        Start::At(b, at) => {
            new[b].instrs.truncate(at);
            b
        }
        Start::Edge(b, n) => {
            let landing = new.add_block(Block::default());
            *new.edge_mut((b, n)) = Edge::to(landing);
            landing
        }
    };
    let kept = run.kept[..checkpoint.kept].iter().cloned();
    new[landing].instrs.extend(kept);
    // Stands where the stores will, to ask what is used after.
    let at = new[landing].instrs.len();
    let mark = new.new_value(Scalar::Number);
    new[landing].instrs.push(Instr::Copy {
        dest: mark,
        src: Operand::number(0),
    });
    new[landing].instrs.extend(rest);
    new[landing].terminator = terminator;
    new.reorder();

    // What ran must be gone, or some way to it is left.
    let ran = &run.ran[..checkpoint.ran];
    let is_left = |b: &BlockId| *b != landing && new.order.contains(b);
    if ran.iter().any(is_left) {
        return None;
    }
    let mut known = Substitution::default();
    let mut lost: FxHashSet<ValueId> = FxHashSet::default();
    for (v, held) in &checkpoint.values {
        match held {
            Held::Known(x) if *x == Operand::Value(*v) => {}
            Held::Known(x) => {
                known.insert(*v, *x);
            }
            Held::Element { .. } | Held::Unknown => {
                lost.insert(*v);
            }
        }
    }
    let mut is_known = true;
    let mut check = |x: Operand| is_known &= !x.value().is_some_and(|v| lost.contains(&v));
    for (_, block) in new.each_block() {
        block.instrs.iter().for_each(|i| i.for_each_use(&mut check));
        block.terminator.for_each_use(&mut check);
    }
    if !is_known {
        return None;
    }
    new.substitute(&known);

    // The elements that something still reads.
    let written: FxHashSet<ArrayId> = checkpoint.arrays.iter().map(|(a, _)| *a).collect();
    let params: Vec<ArrayId> = f.array_params().collect();
    let is_written = |a| written.contains(&a);
    let live = ArrayLiveness::new(&new, &program.arrays, is_written, &params);
    let live: FxHashSet<ArrayId> = live.after(landing, at).collect();
    let mut stores = Vec::new();
    let mut count = 0;
    for (a, elements) in checkpoint.arrays.iter().filter(|(a, _)| live.contains(a)) {
        let array = &program.arrays[*a];
        let is_free = !params.contains(a) && is_table(&new, *a, elements);
        for (k, held) in elements.iter().enumerate() {
            let value = match held {
                None | Some(Held::Known(Operand::Undef(_))) => continue,
                Some(Held::Known(x)) => *x,
                Some(_) => return None,
            };
            let elem = new.new_value(Scalar::ElemRef);
            stores.push(Instr::Elem {
                dest: elem,
                array: *a,
                indices: indices(k, &array.dims),
                checked: false,
                is_unsafe: false,
            });
            stores.push(Instr::Store { elem, value });
            count += usize::from(!is_free);
        }
    }
    let size: usize = ran.iter().map(|b| f[*b].instrs.len() + 1).sum::<usize>()
        + match start {
            Start::At(b, at) => f[b].instrs.len() - at,
            Start::Edge(..) => 0,
        };
    let more = (2 * count).saturating_sub(size);
    if more > room {
        return None;
    }
    new[landing].instrs.splice(at..=at, stores);
    Some((new, more))
}

/// The index along each dimension of element `k`.
fn indices(mut k: usize, dims: &[u64]) -> Vec<Operand> {
    let mut found: Vec<Operand> = (dims.iter().rev())
        .map(|size| {
            let size = *size as usize;
            let index = k % size;
            k /= size;
            Operand::number(index as u64)
        })
        .collect();
    found.reverse();
    found
}

/// Whether storage keeps `a`, with these elements, in a constant string (STORAGE.md
/// §5.8), so that its stores cost nothing: nothing else writes it, or takes all of it.
fn is_table(f: &Function, a: ArrayId, elements: &Elements) -> bool {
    let is_character = |x: &Option<Held>| match x {
        None => true,
        Some(Held::Known(Operand::Const(Const::Number(n)))) => {
            n.is_integer() && (0.0..CHARACTERS).contains(&n.to_f64())
        }
        Some(Held::Known(x)) => bool_of(*x).is_some(),
        Some(_) => false,
    };
    if elements.len() > MAX_TABLE || !elements.iter().all(is_character) {
        return false;
    }
    let mut own: FxHashSet<ValueId> = FxHashSet::default();
    for i in f.instrs() {
        if let Instr::Elem { dest, array, .. } = i
            && *array == a
        {
            own.insert(*dest);
        }
    }
    !f.instrs().any(|i| match i {
        Instr::Store { elem, .. } => own.contains(elem),
        Instr::CopyArray { dest, src, .. } => *dest == a || *src == a,
        Instr::Call { args, dests, .. } => {
            args.contains(&Arg::Array(a)) || dests.contains(&Dest::Array(a))
        }
        _ => false,
    }) && !f
        .each_block()
        .any(|(_, b)| b.terminator.arrays().any(|x| x == a))
}
