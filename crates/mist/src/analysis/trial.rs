//! Trial runs: where a program's branches go when it runs for a while on stand-ins for
//! what the compiler can't know (CODEGEN.md G11).
//!
//! A guess from the spreads of values (`guess`) tells nothing of what arrays hold, nor of
//! an index that doesn't move evenly. Running the program does. It runs with a few
//! counts for `@links`, and numbers that look random for `rand`. What only the world
//! knows, such as what a sensor gives, is *unknown*, and so is all that is worked out
//! from it. A test on it goes each way as often as the guess says, and keeps the guess.
//! So does each test that a run comes to before the ways of that one meet: which are
//! run, and how often, was made up. Where they meet, what depends on the way taken is
//! unknown too.
//!
//! What is counted only weighs lines. Nothing here may be relied on for what the program
//! does, and a run just ends at anything it doesn't model.

use std::cell::OnceCell;
use std::rc::Rc;

use rustc_hash::FxHashMap;

use super::dominators::{Dominators, joins, loops};
use super::frequency::BlockFrequencies;
use super::guess::COUNT;
use crate::bits::BitSet;
use crate::content::Content;
use crate::intern::Name;
use crate::ir::*;
use crate::mlog::{OpKind, Value as Mlog, evaluate};

/// What `@links` is in each run: about what the guess takes it to be. With one alone, a
/// program that happens to do nothing on it would be taken to never do anything.
const COUNTS: [f64; 3] = [COUNT / 2.0, COUNT, COUNT * 2.0];
/// The most instructions of a run.
const STEPS: usize = 100_000;
/// How deep the calls of a run may go.
const MAX_DEPTH: usize = 1_000;
/// How many values of a function take as long to set up for a call as an instruction.
const VALUES_PER_STEP: usize = 16;

/// Runs `program`, whose storage is selected and calls are planned, and keeps in each
/// function how often its branches went each way.
pub fn try_out(program: &mut Program) {
    let counted = {
        let functions: Vec<&Function> = program.each_function().collect();
        let guessed = functions.iter().map(|f| BlockFrequencies::new(f).sides);
        let mut trial = Trial {
            program,
            guessed: guessed.collect(),
            numbers: (functions.iter().enumerate())
                .map(|(n, f)| (f.name, n))
                .collect(),
            counted: (functions.iter())
                .map(|f| vec![Tried::default(); f.block_count()])
                .collect(),
            shapes: functions.iter().map(|_| OnceCell::new()).collect(),
            regions: FxHashMap::default(),
            functions,
            names: Names::default(),
        };
        for (seed, count) in COUNTS.into_iter().enumerate() {
            trial.run(count, seed as u64);
        }
        trial.counted
    };
    for (f, counted) in program.each_function_mut().zip(counted) {
        f.tried = counted;
    }
}

/// Something ends the run.
struct Ended;

/// Where an element is.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Place {
    /// The variable of that name.
    Named(Name),
    Memory(Name, i64),
    /// A number of a memory block that the program itself reads and writes.
    Linked(Name, i64),
    /// Some element of an array, if it is known of which.
    Unknown(Option<ArrayId>),
}

/// How deep the calculations of two values are compared.
const MAX_COMPARED: usize = 4;

/// Where a value of a function comes from.
#[derive(Clone, Copy)]
enum Source<'a> {
    Instr(&'a Instr),
    /// What every way into its block passes for it.
    Passed(Operand),
    /// Something else, or not the same on every way.
    Other,
}

/// What of a function's shape is needed to tell what an unknown test decides.
struct Shape<'a> {
    /// Where the ways from each block meet.
    joins: Vec<Option<BlockId>>,
    sources: Vec<Source<'a>>,
}

impl<'a> Shape<'a> {
    fn new(f: &'a Function) -> Shape<'a> {
        let mut sources = vec![Source::Other; f.value_count()];
        let mut seen = vec![false; f.value_count()];
        for (_, block) in f.each_block() {
            for i in &block.instrs {
                i.defs().for_each(|v| sources[v.index()] = Source::Instr(i));
            }
            for e in block.terminator.edges() {
                for (p, x) in f[e.target].params.iter().zip(&e.args) {
                    let is_first = !std::mem::replace(&mut seen[p.index()], true);
                    let source = &mut sources[p.index()];
                    let is_same = matches!(source, Source::Passed(y) if y == x);
                    *source = if is_first || is_same {
                        Source::Passed(*x)
                    } else {
                        Source::Other
                    };
                }
            }
        }
        Shape {
            joins: joins(f),
            sources,
        }
    }

    /// The first value that `x` is a copy of.
    fn root(&self, mut x: Operand) -> Operand {
        // Blocks that can't be reached may pass a value to themselves.
        for _ in 0..self.sources.len() {
            x = match x.value().map(|v| self.sources[v.index()]) {
                Some(Source::Passed(from)) => from,
                Some(Source::Instr(Instr::Copy { src, .. })) => *src,
                _ => break,
            };
        }
        x
    }

    /// Whether `a` and `b` are the same value, or the same calculation: the copies of a
    /// loop's step in the arms of a jump table are.
    fn is_same(&self, a: Operand, b: Operand, depth: usize) -> bool {
        let (a, b) = (self.root(a), self.root(b));
        let made = |x: Operand| match self.sources[x.value()?.index()] {
            Source::Instr(Instr::Op { kind, args, .. }) => Some((kind, args)),
            _ => None,
        };
        a == b
            || depth > 0
                && made(a).zip(made(b)).is_some_and(|((k, a), (l, b))| {
                    let mut both = a.iter().zip(b);
                    k == l && both.all(|(a, b)| self.is_same(*a, *b, depth - 1))
                })
    }
}

/// What lies between a branch and where its ways meet.
struct Region {
    join: Option<BlockId>,
    /// The values that depend on the way taken, and are there after it.
    vague: Vec<ValueId>,
    /// The arrays that some way writes, or the one element of each that it does. What
    /// calls write is only known of those that ran.
    stored: Vec<(ArrayId, Option<u64>)>,
}

/// A region that the run is in by a way that it had to choose.
struct Open {
    /// How many calls were running, the region's own function included.
    depth: usize,
    region: Rc<Region>,
    /// The elements written since.
    written: Vec<Place>,
}

/// What a value holds.
#[derive(Clone, Copy)]
enum Held {
    Known(Mlog),
    /// Something of the world, or worked out from it.
    Unknown,
    Element(Place),
}

/// Names made from others, each once.
#[derive(Default)]
struct Names {
    /// Content, such as `@copper`, by category and index.
    content: FxHashMap<(Name, usize), Name>,
    /// The name without its `@`.
    plain: FxHashMap<Name, Name>,
    elements: FxHashMap<(u32, u64), Name>,
}

struct Trial<'a> {
    program: &'a Program,
    functions: Vec<&'a Function>,
    /// The place of each function in `functions`.
    numbers: FxHashMap<Name, usize>,
    /// For each function, the guessed chance of each side of its blocks' branches.
    guessed: Vec<Vec<[f64; 2]>>,
    counted: Vec<Vec<Tried>>,
    /// For each function, once it is needed.
    shapes: Vec<OnceCell<Shape<'a>>>,
    /// The regions after branches of functions.
    regions: FxHashMap<(usize, BlockId), Rc<Region>>,
    names: Names,
}

struct Frame<'a> {
    f: &'a Function,
    number: usize,
    values: Vec<Held>,
    /// The block before `block`.
    last: BlockId,
    block: BlockId,
    at: usize,
    /// Where the call that runs in the meantime puts its results.
    awaited: &'a [Dest],
    /// The elements of whole arrays saved over a call (CALLS.md §6).
    saved: FxHashMap<ArrayId, Vec<Held>>,
}

struct Run<'t, 'a> {
    trial: &'t mut Trial<'a>,
    content: &'a Content,
    links: f64,
    random: u64,
    steps: usize,
    frames: Vec<Frame<'a>>,
    /// What each element written holds.
    elements: FxHashMap<Place, Held>,
    /// The innermost last.
    open: Vec<Open>,
    /// What an edge passes, all read before any is set.
    passed: Vec<Held>,
    /// For each function, the way that each block's branch was last counted to go, and
    /// how many times in a row.
    streaks: Vec<Vec<(usize, u32)>>,
}

impl<'a> Trial<'a> {
    fn run(&mut self, links: f64, seed: u64) {
        let Some(storage) = &self.program.storage else {
            return;
        };
        let main = &self.program.main;
        let own = self.frame(main, self.numbers[&main.name]);
        let mut run = Run {
            content: &storage.content,
            links,
            random: seed,
            steps: STEPS,
            frames: vec![own],
            elements: FxHashMap::default(),
            open: Vec::new(),
            passed: Vec::new(),
            streaks: (self.functions.iter())
                .map(|f| vec![(0, 0); f.block_count()])
                .collect(),
            trial: self,
        };
        while run.step().is_ok() {}
        run.leave_out_last_laps();
    }

    fn frame(&self, f: &'a Function, number: usize) -> Frame<'a> {
        Frame {
            f,
            number,
            values: vec![Held::Unknown; f.value_count()],
            last: f.entry(),
            block: f.entry(),
            at: 0,
            awaited: &[],
            saved: FxHashMap::default(),
        }
    }

    /// What lies between the branch at the end of `b` in function `number` and where its
    /// ways meet.
    fn region(&mut self, number: usize, b: BlockId) -> Rc<Region> {
        if let Some(region) = self.regions.get(&(number, b)) {
            return region.clone();
        }
        let f = self.functions[number];
        let shape = self.shapes[number].get_or_init(|| Shape::new(f));
        let join = shape.joins[b.index()];
        let mut inside = BitSet::new();
        let mut rest: Vec<BlockId> = f[b].successors().collect();
        while let Some(x) = rest.pop() {
            if Some(x) != join && inside.insert(x.index()) {
                rest.extend(f[x].successors());
            }
        }
        let mut vague = Vec::new();
        if let Some(join) = join {
            // What the ways into the join pass, if it isn't the same.
            let ways = inside.iter().map(BlockId::from).chain([b]);
            let ways = ways.flat_map(|x| f[x].terminator.edges());
            let ways: Vec<&Edge> = ways.filter(|e| e.target == join).collect();
            for (n, p) in f[join].params.iter().enumerate() {
                let is_first = |e: &&Edge| shape.is_same(e.args[n], ways[0].args[n], MAX_COMPARED);
                if !ways.iter().all(is_first) {
                    vague.push(*p);
                }
            }
            // What was set on the way, as often as a loop there went round.
            let mut set = BitSet::new();
            for x in inside.iter().map(BlockId::from) {
                let defs = f[x].instrs.iter().flat_map(Instr::defs);
                for v in f[x].params.iter().copied().chain(defs) {
                    set.insert(v.index());
                }
            }
            for (x, block) in f.each_block() {
                if !inside.contains(x.index()) {
                    let mut read = |x: Operand| {
                        if let Some(v) = x.value()
                            && set.remove(v.index())
                        {
                            vague.push(v);
                        }
                    };
                    block.instrs.iter().for_each(|i| i.for_each_use(&mut read));
                    block.terminator.for_each_use(&mut read);
                }
            }
        }
        let mut stored = Vec::new();
        for i in inside.iter().flat_map(|x| &f[BlockId::from(x)].instrs) {
            let to = match i {
                Instr::Store { elem, .. } => match shape.sources[elem.index()] {
                    Source::Instr(Instr::Slot { array, index, .. }) => Some((*array, Some(*index))),
                    Source::Instr(Instr::Address { array, .. } | Instr::Key { array, .. }) => {
                        array.map(|a| (a, None))
                    }
                    _ => None,
                },
                Instr::CopyArray { dest, .. } => Some((*dest, None)),
                _ => None,
            };
            stored.extend(to.filter(|to| !stored.contains(to)));
        }
        let region = Rc::new(Region {
            join,
            vague,
            stored,
        });
        self.regions.insert((number, b), region.clone());
        region
    }
}

impl<'a> Run<'_, 'a> {
    /// A number in `[0, 1)` that looks random (SplitMix64).
    fn share(&mut self) -> f64 {
        self.random = self.random.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.random;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 11) as f64 / (1_u64 << 53) as f64
    }

    fn frame(&mut self) -> &mut Frame<'a> {
        self.frames.last_mut().expect("a frame")
    }

    fn set(&mut self, v: ValueId, held: Held) {
        self.frame().values[v.index()] = held;
    }

    fn get(&self, x: Operand) -> Held {
        let known = match x {
            Operand::Value(v) => {
                return self.frames[self.frames.len() - 1].values[v.index()];
            }
            Operand::Const(Const::Number(x)) => Mlog::Number(x.to_f64()),
            Operand::Const(Const::Bool(b)) => Mlog::Bool(b),
            Operand::Const(Const::Str(text)) => Mlog::Object(text),
            Operand::Const(Const::Variant { variant, .. }) => Mlog::Object(variant),
            Operand::Symbol(..) if x.is_null() => Mlog::Null,
            Operand::Symbol(_, Scalar::Number) => return Held::Unknown,
            Operand::Symbol(name, _) => Mlog::Object(name),
            Operand::Undef(_) => Mlog::Null,
        };
        Held::Known(known)
    }

    /// The value of `x`, if it is known.
    fn known(&self, x: Operand) -> Option<Mlog> {
        match self.get(x) {
            Held::Known(x) => Some(x),
            _ => None,
        }
    }

    fn spend(&mut self, steps: usize) -> Result<(), Ended> {
        self.steps = self.steps.checked_sub(steps).ok_or(Ended)?;
        Ok(())
    }

    /// Runs one instruction or terminator.
    fn step(&mut self) -> Result<(), Ended> {
        self.spend(1)?;
        let frame = self.frame();
        let (f, number, b) = (frame.f, frame.number, frame.block);
        if let Some(i) = f[b].instrs.get(frame.at) {
            frame.at += 1;
            return self.execute(f, i);
        }
        match &f[b].terminator {
            Terminator::Jump(edge) => self.take(edge),
            Terminator::Branch {
                cmp,
                left,
                right,
                then,
                otherwise,
            } => {
                let is_then = match (self.known(*left), self.known(*right)) {
                    (Some(left), Some(right)) => {
                        let holds = cmp.holds(left, right);
                        let is_vague = !self.open.is_empty();
                        let tried = &mut self.trial.counted[number][b.index()];
                        let way = usize::from(!holds);
                        tried.ways[way] += 1;
                        let streak = &mut self.streaks[number][b.index()];
                        *streak = (way, if streak.0 == way { streak.1 + 1 } else { 1 });
                        tried.is_vague |= is_vague;
                        holds
                    }
                    _ => {
                        // As in the estimate, never where the program stops, if it can go
                        // on.
                        let stops =
                            |e: &Edge| matches!(f[e.target].terminator, Terminator::Unreachable);
                        match (stops(then), stops(otherwise)) {
                            (true, false) => false,
                            (false, true) => true,
                            _ => {
                                self.trial.counted[number][b.index()].is_vague = true;
                                self.choose(number, b);
                                self.share() < self.trial.guessed[number][b.index()][0]
                            }
                        }
                    }
                };
                self.take(if is_then { then } else { otherwise });
            }
            Terminator::Return(results) => {
                let mut results: Vec<Option<Held>> = self.pass(results);
                while self.is_open_at(None) {
                    self.close();
                    (results.iter_mut().flatten()).for_each(|held| *held = Held::Unknown);
                }
                self.frames.pop();
                let dests = std::mem::take(&mut self.frames.last_mut().ok_or(Ended)?.awaited);
                self.receive(dests, results);
            }
            Terminator::End | Terminator::Unreachable => return Err(Ended),
        }
        Ok(())
    }

    fn take(&mut self, edge: &Edge) {
        let mut passed = std::mem::take(&mut self.passed);
        passed.clear();
        passed.extend(edge.args.iter().map(|x| self.get(*x)));
        let frame = self.frame();
        for (p, held) in frame.f[edge.target].params.iter().zip(&passed) {
            frame.values[p.index()] = *held;
        }
        frame.last = std::mem::replace(&mut frame.block, edge.target);
        frame.at = 0;
        self.passed = passed;
        while self.is_open_at(Some(edge.target)) {
            let region = self.close();
            for v in &region.vague {
                self.set(*v, Held::Unknown);
            }
        }
    }

    /// The run has ended, maybe inside loops: how many laps those would have gone on for
    /// isn't known, so the laps since they were last left don't count.
    fn leave_out_last_laps(&mut self) {
        for frame in &self.frames {
            let (f, n) = (frame.f, frame.number);
            let at = match f[frame.block].terminator {
                // In no loop.
                Terminator::End | Terminator::Return(_) => continue,
                // The program stopped there, maybe in the middle of a lap.
                Terminator::Unreachable => frame.last,
                _ => frame.block,
            };
            let found = loops(f, &Dominators::new(f));
            for l in found.iter().filter(|l| l.contains(at)) {
                for b in l.blocks() {
                    let ways: Vec<bool> = f[b].successors().map(|s| l.contains(s)).collect();
                    let (way, times) = self.streaks[n][b.index()];
                    if ways.len() == 2 && ways[way] && !ways[1 - way] {
                        self.trial.counted[n][b.index()].ways[way] -= times;
                        self.streaks[n][b.index()].1 = 0;
                    }
                }
            }
        }
    }

    /// The run goes one way of the branch at the end of `b`, but might have gone another.
    fn choose(&mut self, number: usize, b: BlockId) {
        let region = self.trial.region(number, b);
        // One that ends at the same place holds all of this one.
        if !self.is_open_at(region.join) {
            self.open.push(Open {
                depth: self.frames.len(),
                region,
                written: Vec::new(),
            });
        }
    }

    /// Whether the innermost open region is one of this call that ends at `join`.
    fn is_open_at(&self, join: Option<BlockId>) -> bool {
        let depth = self.frames.len();
        (self.open.last()).is_some_and(|open| open.depth == depth && open.region.join == join)
    }

    /// Leaves the innermost open region: another way might not have written what this one
    /// did.
    fn close(&mut self) -> Rc<Region> {
        let open = self.open.pop().expect("an open region");
        for place in open.written {
            self.write(place, Held::Unknown);
        }
        for (a, k) in &open.region.stored {
            match k {
                Some(k) => {
                    let place = self.place(*a, *k);
                    self.write(place, Held::Unknown);
                }
                None => self.forget(*a),
            }
        }
        open.region
    }

    /// Something may have been written to any element of `a`.
    fn forget(&mut self, a: ArrayId) {
        let size = self.trial.program.arrays[a].size();
        self.steps = self.steps.saturating_sub(size as usize);
        for k in 0..size {
            let place = self.place(a, k);
            self.write(place, Held::Unknown);
        }
    }

    fn write(&mut self, place: Place, held: Held) {
        if let Some(open) = self.open.last_mut() {
            open.written.push(place);
        }
        self.elements.insert(place, held);
    }

    /// The scalars among `args`: arrays are where storage put them.
    fn pass(&self, args: &[Arg]) -> Vec<Option<Held>> {
        let passed = args.iter().map(|a| match a {
            Arg::Scalar(x) => Some(self.get(*x)),
            Arg::Array(_) => None,
        });
        passed.collect()
    }

    fn receive(&mut self, dests: &[Dest], passed: Vec<Option<Held>>) {
        for (d, held) in dests.iter().zip(passed) {
            if let (Dest::Value(v), Some(held)) = (d, held) {
                self.set(*v, held);
            }
        }
    }

    fn execute(&mut self, f: &'a Function, i: &'a Instr) -> Result<(), Ended> {
        let (dest, held) = match i {
            Instr::Copy { dest, src } => (*dest, self.get(*src)),
            Instr::Op { dest, kind, args } => (*dest, self.operation(f, *dest, *kind, args)),
            Instr::Check { index, size, .. } => {
                let index = self.known(*index).map(Mlog::integer);
                let is_in = index.is_none_or(|k| u64::try_from(k).is_ok_and(|k| k < *size));
                return if is_in { Ok(()) } else { Err(Ended) };
            }
            Instr::Slot { dest, array, index } => {
                (*dest, Held::Element(self.place(*array, *index)))
            }
            Instr::Address {
                dest,
                block,
                offset,
                array,
            } => {
                let block = match block {
                    MemoryBlock::Named(name) => Some(*name),
                    MemoryBlock::Held(v) => self.known((*v).into()).and_then(Mlog::object),
                };
                let at = block.zip(self.known(*offset));
                let place = at.map_or(Place::Unknown(*array), |(b, k)| {
                    Place::Memory(b, k.integer())
                });
                (*dest, Held::Element(place))
            }
            Instr::Key { dest, name, array } => {
                let name = self.known(*name).and_then(Mlog::object);
                (
                    *dest,
                    Held::Element(name.map_or(Place::Unknown(*array), Place::Named)),
                )
            }
            Instr::Bank { dest, part, layout } => {
                let block = self.known(*part).map(|part| {
                    let block = usize::try_from(part.integer()).ok();
                    let block = block.and_then(|k| layout.blocks.get(k));
                    block.map_or(Mlog::Null, |b| Mlog::Object(*b))
                });
                (*dest, block.map_or(Held::Unknown, Held::Known))
            }
            Instr::TableName {
                dest,
                index,
                layout,
            } => {
                let name = self.known(*index).map(|index| {
                    let name = layout.element(index.integer(), self.content);
                    name.map_or(Mlog::Null, Mlog::Object)
                });
                (*dest, name.map_or(Held::Unknown, Held::Known))
            }
            Instr::TextRead { dest, codes, index } => {
                let held = self.known(*index).map(|index| {
                    let code = usize::try_from(index.integer()).ok();
                    let code = code.and_then(|k| codes.get(k));
                    code.map_or(Mlog::Null, |c| self.decoded(*c, f[*dest].ty))
                });
                (*dest, held.map_or(Held::Unknown, Held::Known))
            }
            Instr::Load { dest, elem } => {
                let held = match self.frame().values[elem.index()] {
                    Held::Element(place) => self.load(place),
                    _ => Held::Unknown,
                };
                (*dest, held)
            }
            Instr::Store { elem, value } => {
                let held = self.get(*value);
                match self.frame().values[elem.index()] {
                    Held::Element(Place::Unknown(Some(a))) => self.forget(a),
                    Held::Element(Place::Unknown(None)) | Held::Known(_) | Held::Unknown => {}
                    Held::Element(place) => self.write(place, held),
                }
                return Ok(());
            }
            Instr::CopyArray {
                dest,
                dest_indices,
                src,
                src_indices,
                ..
            } => return self.copy_array((*dest, dest_indices), (*src, src_indices)),
            Instr::Call {
                dests,
                function,
                args,
                ..
            } => {
                let number = *self.trial.numbers.get(function).ok_or(Ended)?;
                let callee = self.trial.functions[number];
                self.spend(callee.value_count() / VALUES_PER_STEP)?;
                if self.frames.len() == MAX_DEPTH {
                    return Err(Ended);
                }
                let args = self.pass(args);
                self.frame().awaited = dests;
                let frame = self.trial.frame(callee, number);
                self.frames.push(frame);
                self.receive(&callee.params, args);
                return Ok(());
            }
            // Each call has values of its own here, so only arrays need saving.
            Instr::Save { saved, .. } => {
                for a in &saved.arrays {
                    let size = self.trial.program.arrays[*a].size();
                    self.spend(size as usize)?;
                    let held = (0..size).map(|k| self.element(*a, k)).collect();
                    self.frame().saved.insert(*a, held);
                }
                return Ok(());
            }
            Instr::Restore(saved) => {
                for a in &saved.arrays {
                    let held = self.frame().saved.get(a).cloned().unwrap_or_default();
                    for (k, held) in (0..).zip(held) {
                        let place = self.place(*a, k);
                        self.write(place, held);
                    }
                }
                return Ok(());
            }
            Instr::Mindustry {
                dests, name, args, ..
            } => return self.mindustry(dests, *name, args),
            Instr::Elem { .. } => return Err(Ended),
        };
        self.set(dest, held);
        Ok(())
    }

    fn operation(&self, f: &Function, dest: ValueId, kind: OpKind, args: &[Operand]) -> Held {
        let known: Option<Vec<Mlog>> = args.iter().map(|x| self.known(*x)).collect();
        let Some(known) = known else {
            return Held::Unknown;
        };
        let result = match (kind, known[0], f.type_of(args[0])) {
            (OpKind::Number, Mlog::Object(variant), Scalar::Enum(name)) => {
                let mut variants = self.trial.program.enums[&name].iter();
                let found = variants.find(|(v, _)| *v == variant);
                found.map_or(Mlog::Null, |(_, n)| Mlog::Number(*n as f64))
            }
            _ => evaluate(kind, &known),
        };
        Held::Known(match result {
            Mlog::Number(x) if f[dest].ty == Scalar::Bool => Mlog::Bool(x != 0.0),
            x => x,
        })
    }

    /// What the code of a character stands for (IR.md I2).
    fn decoded(&self, code: u16, ty: Scalar) -> Mlog {
        match ty {
            Scalar::Bool => Mlog::Bool(code != 0),
            Scalar::Enum(name) => {
                let mut variants = self.trial.program.enums[&name].iter();
                let found = variants.find(|(_, n)| *n == i64::from(code));
                found.map_or(Mlog::Null, |(v, _)| Mlog::Object(*v))
            }
            _ => Mlog::Number(f64::from(code)),
        }
    }

    // Arrays.

    /// Where element `k` of `a` lives.
    fn place(&mut self, a: ArrayId, k: u64) -> Place {
        match self.trial.program.arrays[a].layout.as_ref() {
            Some(Layout::Scalar(id)) => {
                let elements = &mut self.trial.names.elements;
                let name = elements.entry((*id, k));
                Place::Named(*name.or_insert_with(|| element_name(*id, k)))
            }
            Some(Layout::Memory { block, base }) => Place::Memory(*block, (base + k) as i64),
            Some(Layout::Spanned(s)) => {
                let block = s.blocks.get((k / s.capacity) as usize);
                block.map_or(Place::Unknown(None), |b| {
                    Place::Memory(*b, (k % s.capacity) as i64)
                })
            }
            Some(Layout::Keyed { category, base }) => {
                let names = self.content.get(category);
                let name = names.and_then(|names| names.get((base + k) as usize));
                name.map_or(Place::Unknown(None), |name| Place::Named(*name))
            }
            Some(Layout::Table(table)) => {
                let name = table.element(k as i64, self.content);
                name.map_or(Place::Unknown(None), Place::Named)
            }
            _ => Place::Unknown(None),
        }
    }

    fn load(&self, place: Place) -> Held {
        match (self.elements.get(&place), place) {
            (Some(held), _) => *held,
            (None, Place::Named(_)) => Held::Known(Mlog::Null),
            (None, Place::Memory(..)) => Held::Known(Mlog::Number(0.0)),
            (None, Place::Linked(..) | Place::Unknown(_)) => Held::Unknown,
        }
    }

    fn element(&mut self, a: ArrayId, k: u64) -> Held {
        let place = self.place(a, k);
        self.load(place)
    }

    fn copy_array(
        &mut self,
        (dest, dest_indices): (ArrayId, &[Operand]),
        (src, src_indices): (ArrayId, &[Operand]),
    ) -> Result<(), Ended> {
        let to = self.part(dest, dest_indices)?;
        let from = self.part(src, src_indices)?;
        let dims = &self.trial.program.arrays[src].dims;
        let size: u64 = dims[src_indices.len()..].iter().product();
        self.spend(size as usize)?;
        let held: Vec<Held> = (0..size)
            .map(|k| from.map_or(Held::Unknown, |from| self.element(src, from + k)))
            .collect();
        let Some(to) = to else {
            return Ok(());
        };
        for (k, held) in (to..).zip(held) {
            let place = self.place(dest, k);
            self.write(place, held);
        }
        Ok(())
    }

    /// The first element of the part of `a` that `leading` selects, or `None` if that
    /// isn't known.
    fn part(&self, a: ArrayId, leading: &[Operand]) -> Result<Option<u64>, Ended> {
        let dims = &self.trial.program.arrays[a].dims;
        let mut at = Some(0);
        for (i, size) in leading.iter().zip(dims) {
            let Some(k) = self.known(*i).map(Mlog::integer) else {
                at = None;
                continue;
            };
            let k = u64::try_from(k).ok().filter(|k| k < size).ok_or(Ended)?;
            at = at.map(|at| at * size + k);
        }
        let rest: u64 = dims[leading.len()..].iter().product();
        Ok(at.map(|at| at * rest))
    }

    // The world.

    fn mindustry(&mut self, dests: &[ValueId], name: Name, args: &[Operand]) -> Result<(), Ended> {
        let held = match (name.as_str(), args) {
            ("stop", []) => return Err(Ended),
            ("builtin", [Operand::Symbol(name, _)]) if *name == "links" => {
                Held::Known(Mlog::Number(self.links))
            }
            ("rand", [most]) => match self.known(*most) {
                Some(most) => Held::Known(Mlog::Number(self.share() * most.number())),
                None => Held::Unknown,
            },
            ("link", [Operand::Const(Const::Str(block))]) => Held::Known(Mlog::Object(*block)),
            ("lookup", [category, index]) => match (self.known(*category), self.known(*index)) {
                (Some(Mlog::Object(category)), Some(index)) => {
                    self.content_at(category, index.integer())
                }
                _ => Held::Unknown,
            },
            ("sensor", [thing, Operand::Symbol(property, _)]) if *property == "name" => {
                match self.known(*thing) {
                    Some(Mlog::Object(name)) => {
                        let plain = self.trial.names.plain.entry(name);
                        let plain = plain.or_insert_with(|| {
                            Name::new(name.strip_prefix('@').unwrap_or(&name).to_owned())
                        });
                        Held::Known(Mlog::Object(*plain))
                    }
                    Some(_) => Held::Known(Mlog::Null),
                    None => Held::Unknown,
                }
            }
            ("Building.read", [block, at]) => {
                let place = self.linked_place(*block, *at);
                place.map_or(Held::Unknown, |place| self.load(place))
            }
            ("Building.write", [block, at, x]) => {
                if let Some(place) = self.linked_place(*block, *at) {
                    let held = self.get(*x);
                    self.write(place, held);
                } else {
                    // It may be any number of any block.
                    let is_linked = |place: &Place| matches!(place, Place::Linked(..));
                    self.elements.retain(|place, _| !is_linked(place));
                }
                return Ok(());
            }
            _ => Held::Unknown,
        };
        for d in dests {
            self.set(*d, held);
        }
        Ok(())
    }

    fn linked_place(&self, block: Operand, at: Operand) -> Option<Place> {
        let block = self.known(block)?.object()?;
        Some(Place::Linked(block, self.known(at)?.integer()))
    }

    fn content_at(&mut self, category: Name, index: i64) -> Held {
        let Some(names) = self.content.get(&category) else {
            return Held::Unknown;
        };
        let found = usize::try_from(index).ok();
        let found = found.and_then(|k| Some((k, names.get(k)?)));
        Held::Known(found.map_or(Mlog::Null, |(k, name)| {
            let content = self.trial.names.content.entry((category, k));
            Mlog::Object(*content.or_insert_with(|| Name::new(format!("@{name}"))))
        }))
    }
}
