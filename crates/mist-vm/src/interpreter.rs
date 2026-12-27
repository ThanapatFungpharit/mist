//! A reference interpreter for the IR, with MLOG's numeric semantics.
//!
//! It runs the entry function once and records what `print` prints. Tests use
//! it to check that optimization keeps behavior (DOCS §8.2: optimizations
//! must preserve source-language semantics): a program prints the same before
//! and after `optimize`.
//!
//! An `elem` out of range stops the program, as IR.md §4.2 requires.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::LazyLock;

use mist::codegen::operations;
use mist::content::{self, Content};
use mist::intern::Name;
use mist::ir::*;
use mist::mlog::{OpKind, Value, evaluate};
use mist::numbers::{is_integer, pack_color, unpack_color};
use mist::semantics::catalog::{EXPOSED_READ, EXPOSED_WRITE, Operation, SYNC, TEAM_OF, operation};
use rustc_hash::FxHashMap;

use crate::emulator::{locale_text, printed_char};
use crate::world::{block_name, content_id, lookup, object, team};
use crate::{Ending, Outcome, World, rand_stand_in};

/// The variable each value of each function is kept in.
pub type VariableNames = FxHashMap<(Name, ValueId), Name>;

pub struct Options<'a> {
    pub steps: u64,
    /// With names, each value is kept in the variable it is named, as MLOG
    /// would: a value that shares a name with another while both are live is
    /// then overwritten.
    pub names: Option<&'a VariableNames>,
    /// Whether every call shares one set of variables, as MLOG's static
    /// frames do (CALLS.md §7): a recursive call then writes over its
    /// caller's values unless `save` and `restore` keep them. Needs `names`.
    pub static_frames: bool,
    /// Whether a `bool` prints as `1` or `0` and an enum as its index, as
    /// MLOG prints their encodings (CODEGEN.md §9).
    pub mlog_print: bool,
    /// [`World::block`].
    pub block: Option<Name>,
    /// The values of built-in numbers, by their names without `@`: 1 without.
    pub builtins: FxHashMap<Name, f64>,
}

impl Default for Options<'_> {
    fn default() -> Self {
        Options {
            steps: 100_000,
            names: None,
            static_frames: false,
            mlog_print: false,
            block: None,
            builtins: FxHashMap::default(),
        }
    }
}

/// How often each branch went to its `then` side and to the other, by the name
/// of its function and its block.
pub type Branches = FxHashMap<(Name, BlockId), [u64; 2]>;

/// Runs the entry function of `program` once.
pub fn interpret(program: &Program, options: &Options) -> Outcome {
    profile(program, options).0
}

/// [`interpret`], also counting where its branches went.
pub fn profile(program: &Program, options: &Options) -> (Outcome, Branches) {
    let storage = program.storage.as_ref();
    let mut world = World::default();
    world.block = options.block;
    assert!(
        !options.static_frames || options.names.is_some(),
        "static frames need names"
    );
    let mut interpreter = Interpreter {
        program,
        storage,
        options,
        steps: options.steps,
        shared: options.static_frames.then(Values::default),
        frames: vec![Frame::of(&program.main)],
        stack: Vec::new(),
        printed: Vec::new(),
        variables: FxHashMap::default(),
        memory: FxHashMap::default(),
        exposed: FxHashMap::default(),
        world,
        branches: Branches::default(),
    };
    let halt = loop {
        if let Err(halt) = interpreter.step() {
            break halt;
        }
    };
    let (ending, overflow) = match halt {
        Halt::End => (Ending::End, false),
        Halt::Stop { overflow } => (Ending::Stop, overflow),
        Halt::Timeout => (Ending::Timeout, false),
    };
    let outcome = Outcome {
        printed: interpreter.printed,
        ending,
        log: interpreter.world.log,
        overflow,
    };
    (outcome, interpreter.branches)
}

enum Halt {
    End,
    /// A failing bounds check, or a full stack.
    Stop {
        overflow: bool,
    },
    Timeout,
}

const FAILED_CHECK: Halt = Halt::Stop { overflow: false };

/// The elements of an array, by their place in it, before storage selection.
/// One missing was never written.
type Elements = Rc<RefCell<FxHashMap<u64, Value>>>;

/// After storage selection: a processor variable, or a number in a memory
/// block.
#[derive(Clone, Copy)]
enum Place {
    Var(Name),
    Memory(Name, i64),
}

/// What a value of the IR holds.
#[derive(Clone)]
enum Held {
    Value(Value),
    /// One made of an `undef`, such as what a variant that isn't the value's holds
    /// (SEMANTICS.md S33): the program never uses it, so its range says nothing of it.
    Undefined(Value),
    Elem(Elements, u64),
    Place(Place),
    /// As in MLOG, the offset or key is read when the element is used, from
    /// the variable that holds it (STORAGE.md M7).
    Address(MemoryBlock, Operand),
    Key(Operand),
}

/// A set of variables: by name, or else by value.
#[derive(Default)]
struct Values {
    by_id: Vec<Option<Held>>,
    by_name: FxHashMap<Name, Held>,
    /// Values without a name, where every function shares the variables.
    unnamed: FxHashMap<(Name, ValueId), Held>,
}

struct Frame<'a> {
    f: &'a Function,
    values: Values,
    arrays: FxHashMap<ArrayId, Elements>,
    block: BlockId,
    /// The next instruction of `block`.
    at: usize,
    /// Where the call that runs in the meantime puts its results.
    awaited: &'a [Dest],
    /// Where its part of the stack starts, and how many slots the next call leaves
    /// (CALLS.md C12).
    base: u64,
    left: u64,
}

impl<'a> Frame<'a> {
    fn of(f: &'a Function) -> Frame<'a> {
        Frame {
            f,
            values: Values::default(),
            arrays: FxHashMap::default(),
            block: f.entry(),
            at: 0,
            awaited: &[],
            base: 0,
            left: 0,
        }
    }

    fn elements(&mut self, a: ArrayId) -> Elements {
        self.arrays.entry(a).or_default().clone()
    }
}

/// An argument or a result, passed between two frames.
enum Passed {
    /// With whether it is undefined.
    Value(Value, bool),
    Array(Option<Elements>),
}

struct Interpreter<'a> {
    program: &'a Program,
    /// After storage selection, arrays live in processor variables and memory
    /// blocks, shared by every function.
    storage: Option<&'a StorageInfo>,
    options: &'a Options<'a>,
    steps: u64,
    shared: Option<Values>,
    /// The calls running, innermost last: recursion in the program is none
    /// here.
    frames: Vec<Frame<'a>>,
    /// By slot, a value and whether it is undefined. The return addresses have slots
    /// that stay empty here.
    stack: Vec<Option<(Value, bool)>>,
    printed: Vec<String>,
    variables: FxHashMap<Name, Value>,
    memory: FxHashMap<Name, FxHashMap<i64, Value>>,
    /// Exposed variables: `null` until written, as any MLOG variable
    /// (MINDUSTRY.md W6).
    exposed: FxHashMap<Name, Value>,
    world: World,
    branches: Branches,
}

impl<'a> Interpreter<'a> {
    // Variables.

    fn frame(&mut self) -> &mut Frame<'a> {
        self.frames.last_mut().expect("a running call")
    }

    fn f(&self) -> &'a Function {
        self.frames.last().expect("a running call").f
    }

    fn held(&self, v: ValueId) -> &Held {
        let frame = self.frames.last().expect("a running call");
        let values = self.shared.as_ref().unwrap_or(&frame.values);
        let found = match self.options.names {
            None => values.by_id.get(v.index()).and_then(Option::as_ref),
            Some(names) => match names.get(&(frame.f.name, v)) {
                Some(name) => values.by_name.get(name),
                None => values.unnamed.get(&(frame.f.name, v)),
            },
        };
        found.unwrap_or_else(|| panic!("{} reads {v:?}, which nothing set", frame.f.name))
    }

    fn hold(&mut self, v: ValueId, held: Held) {
        let names = self.options.names;
        let frame = self.frames.last_mut().expect("a running call");
        let f = frame.f;
        if let Held::Value(x) = held {
            check_range(&f[v], x);
        }
        let values = self.shared.as_mut().unwrap_or(&mut frame.values);
        match names {
            None => {
                if values.by_id.len() < f.value_count() {
                    values.by_id.resize(f.value_count(), None);
                }
                values.by_id[v.index()] = Some(held);
            }
            Some(names) => {
                match names.get(&(f.name, v)) {
                    Some(name) => values.by_name.insert(*name, held),
                    None => values.unnamed.insert((f.name, v), held),
                };
            }
        }
    }

    fn set(&mut self, v: ValueId, x: Value) {
        self.put(v, x, false);
    }

    fn put(&mut self, v: ValueId, x: Value, is_undefined: bool) {
        let held = if is_undefined {
            Held::Undefined(x)
        } else {
            Held::Value(x)
        };
        self.hold(v, held);
    }

    /// A value, and whether it is undefined.
    fn read(&self, x: Operand) -> (Value, bool) {
        let is_undefined = match x {
            Operand::Undef(_) => true,
            Operand::Value(v) => matches!(self.held(v), Held::Undefined(_)),
            _ => false,
        };
        (self.get(x), is_undefined)
    }

    fn get(&self, x: Operand) -> Value {
        match x {
            Operand::Value(v) => match self.held(v) {
                Held::Value(x) | Held::Undefined(x) => *x,
                _ => panic!("{v:?} is an element reference"),
            },
            Operand::Const(Const::Number(x)) => Value::Number(x.to_f64()),
            Operand::Const(Const::Bool(b)) => Value::Bool(b),
            Operand::Const(Const::Str(text)) => Value::Object(text),
            Operand::Const(Const::Variant { variant, .. }) => Value::Object(variant),
            Operand::Symbol(..) if x.is_null() => Value::Null,
            // @thisx and the like: a stand-in, as for built-ins.
            Operand::Symbol(_, Scalar::Number) => Value::Number(1.0),
            Operand::Symbol(name, _) => object(format!("@{name}")),
            Operand::Undef(_) => Value::Null,
        }
    }

    fn index(&self, x: Operand) -> i64 {
        self.get(x).integer()
    }

    // Control flow.

    /// Runs one instruction or terminator.
    fn step(&mut self) -> Result<(), Halt> {
        self.steps = self.steps.checked_sub(1).ok_or(Halt::Timeout)?;
        let frame = self.frame();
        let block = &frame.f[frame.block];
        if let Some(instr) = block.instrs.get(frame.at) {
            frame.at += 1;
            return self.execute(instr);
        }
        match &block.terminator {
            Terminator::Jump(edge) => self.take(edge),
            Terminator::Branch {
                cmp,
                left,
                right,
                then,
                otherwise,
            } => {
                let taken = cmp.holds(self.get(*left), self.get(*right));
                let at = (self.f().name, self.frame().block);
                self.branches.entry(at).or_default()[usize::from(!taken)] += 1;
                self.take(if taken { then } else { otherwise });
            }
            Terminator::Return(values) => {
                let results = self.pass(values);
                self.frames.pop();
                let dests = std::mem::take(&mut self.frame().awaited);
                self.receive(dests, results, true);
            }
            Terminator::End => return Err(Halt::End),
            Terminator::Unreachable => panic!("reached 'unreachable' in {}", self.f().name),
        }
        Ok(())
    }

    fn take(&mut self, edge: &Edge) {
        let values: Vec<(Value, bool)> = edge.args.iter().map(|a| self.read(*a)).collect();
        let f = self.f();
        for (p, (x, is_undefined)) in f[edge.target].params.iter().zip(values) {
            self.put(*p, x, is_undefined);
        }
        let frame = self.frame();
        frame.block = edge.target;
        frame.at = 0;
    }

    fn pass(&mut self, args: &[Arg]) -> Vec<Passed> {
        args.iter()
            .map(|a| match a {
                Arg::Scalar(x) => {
                    let (x, is_undefined) = self.read(*x);
                    Passed::Value(x, is_undefined)
                }
                Arg::Array(_) if self.storage.is_some() => Passed::Array(None),
                Arg::Array(a) => Passed::Array(Some(self.frame().elements(*a))),
            })
            .collect()
    }

    /// Puts what was passed where it goes. A parameter is its argument's
    /// storage; a result (`copied`) is copied into the array there.
    fn receive(&mut self, dests: &[Dest], passed: Vec<Passed>, copied: bool) {
        assert_eq!(dests.len(), passed.len(), "as many values as places");
        for (d, x) in dests.iter().zip(passed) {
            match (d, x) {
                (Dest::Value(v), Passed::Value(x, is_undefined)) => self.put(*v, x, is_undefined),
                (Dest::Array(a), Passed::Array(Some(elements))) => {
                    if copied {
                        // Elements selected before the call stay those of the array (I6).
                        let values = elements.borrow().clone();
                        *self.frame().elements(*a).borrow_mut() = values;
                    } else {
                        self.frame().arrays.insert(*a, elements);
                    }
                }
                (Dest::Array(_), Passed::Array(None)) => {}
                _ => panic!("a value passed where an array goes"),
            }
        }
    }

    // Physical storage, after storage selection (STORAGE.md).

    fn content(&self) -> &'a Content {
        static DEFAULT: LazyLock<Content> = LazyLock::new(content::load);
        self.storage.map_or(&DEFAULT, |s| &s.content)
    }

    fn info(&self) -> &'a StorageInfo {
        self.storage.expect("storage was selected")
    }

    /// The indices, truncated, if each is in range of its dimension.
    fn leading(&self, a: ArrayId, indices: &[Operand]) -> Option<Vec<u64>> {
        let dims = &self.program.arrays[a].dims;
        (indices.iter().zip(dims))
            .map(|(i, size)| u64::try_from(self.index(*i)).ok().filter(|k| k < size))
            .collect()
    }

    /// The place in `a` of the sub-array `leading` selects, and its size.
    fn part(&self, a: ArrayId, leading: &[u64]) -> (u64, u64) {
        let dims = &self.program.arrays[a].dims;
        let at = (leading.iter().zip(dims)).fold(0, |at, (k, size)| at * size + k);
        let size: u64 = dims[leading.len()..].iter().product();
        (at * size, size)
    }

    /// Where element `k` of `a` lives.
    fn place(&self, a: ArrayId, k: u64) -> Place {
        let array = &self.program.arrays[a];
        match array.layout.as_ref() {
            Some(Layout::Scalar(id)) => Place::Var(Name::new(format!("_a{id}_{k}"))),
            Some(Layout::Memory { block, base }) => Place::Memory(*block, (base + k) as i64),
            Some(Layout::Spanned(s)) => {
                let block = s.blocks[(k / s.capacity) as usize];
                Place::Memory(block, (k % s.capacity) as i64)
            }
            Some(Layout::Keyed { category, base }) => {
                Place::Var(self.info().content[category][(base + k) as usize])
            }
            Some(Layout::Table(table)) => {
                let name = table.element(k as i64, &self.info().content);
                Place::Var(name.expect("an element of the array"))
            }
            _ => panic!("array without a layout: {}", array.hint),
        }
    }

    fn resolve(&self, elem: ValueId) -> Place {
        match self.held(elem) {
            Held::Place(place) => *place,
            Held::Address(MemoryBlock::Named(block), offset) => {
                Place::Memory(*block, self.index(*offset))
            }
            Held::Address(MemoryBlock::Held(v), offset) => {
                let block = block_name(self.get((*v).into())).expect("a block");
                Place::Memory(block, self.index(*offset))
            }
            Held::Key(name) => Place::Var(self.get(*name).object().expect("a name")),
            Held::Value(_) | Held::Undefined(_) | Held::Elem(..) => {
                panic!("not an element reference")
            }
        }
    }

    /// Loads through an element reference. Moved out of a loop, a load can
    /// run before the bounds check that guards its index (OPTIMIZE.md O7):
    /// past a block's end, or through a bank that holds no block, MLOG's
    /// `read` doesn't trap, and the check stops the program before the value
    /// is used. It reads as null here.
    fn load(&self, elem: ValueId, ty: Scalar) -> Value {
        if let Held::Address(block, _) = self.held(elem) {
            if let MemoryBlock::Held(v) = block
                && self.get((*v).into()) == Value::Null
            {
                return Value::Null;
            }
            if let Place::Memory(block, k) = self.resolve(elem)
                && !self.in_block(block, k)
            {
                return Value::Null;
            }
        }
        self.read_place(self.resolve(elem), ty)
    }

    fn in_block(&self, block: Name, k: i64) -> bool {
        u64::try_from(k).is_ok_and(|k| k < self.info().memory[&block])
    }

    /// Whether a variable of this name exists. One that doesn't reads as
    /// null, and a write to it is lost (DOCS §5.5).
    fn is_declared(&self, name: Name) -> bool {
        name.starts_with("_a") || self.info().declared.contains(&name)
    }

    fn read_place(&self, place: Place, ty: Scalar) -> Value {
        match place {
            Place::Var(name) if self.is_declared(name) => {
                self.variables.get(&name).copied().unwrap_or_default()
            }
            Place::Var(_) => Value::Null,
            Place::Memory(block, k) => {
                assert!(self.in_block(block, k), "read past {block}: {k}");
                let kept = self.memory.get(&block).and_then(|cells| cells.get(&k));
                self.decode(kept.copied().unwrap_or(Value::Number(0.0)), ty)
            }
        }
    }

    fn write_place(&mut self, place: Place, value: Value, ty: Scalar) {
        match place {
            Place::Var(name) => {
                if self.is_declared(name) {
                    self.variables.insert(name, value);
                }
            }
            Place::Memory(block, k) => {
                assert!(self.in_block(block, k), "write past {block}: {k}");
                let value = self.encode(value, ty);
                self.memory.entry(block).or_default().insert(k, value);
            }
        }
    }

    /// Memory holds bools as 1 or 0 and enums as their variant index (IR.md I2),
    /// and keeps every other value as it is (STORAGE.md §8.4).
    fn encode(&self, value: Value, ty: Scalar) -> Value {
        match (value, ty) {
            (Value::Null, _) => Value::Null,
            (Value::Bool(_), Scalar::Bool) => Value::Number(value.number()),
            (Value::Object(variant), Scalar::Enum(name)) => {
                Value::Number(self.variant_number(name, variant))
            }
            _ => value,
        }
    }

    /// The number that stands for a variant (IR.md I2).
    fn variant_number(&self, enumeration: Name, variant: Name) -> f64 {
        let mut variants = self.program.enums[&enumeration].iter();
        let found = variants.find(|(v, _)| *v == variant);
        found.expect("a variant of the enum").1 as f64
    }

    fn decode(&self, raw: Value, ty: Scalar) -> Value {
        match ty {
            _ if raw == Value::Null => Value::Null,
            Scalar::Bool => Value::Bool(raw.number() != 0.0),
            Scalar::Enum(name) => {
                let mut variants = self.program.enums[&name].iter();
                let found = variants.find(|(_, n)| *n == raw.integer());
                Value::Object(found.expect("a variant's number").0)
            }
            _ => raw,
        }
    }

    // Instructions.

    fn execute(&mut self, instr: &'a Instr) -> Result<(), Halt> {
        let f = self.f();
        match instr {
            Instr::Copy { dest, src } => {
                let (x, is_undefined) = self.read(*src);
                self.put(*dest, x, is_undefined);
            }
            Instr::Op { dest, kind, args } => {
                let ty = f.type_of(args[0]);
                let is_undefined = args.iter().any(|a| self.read(*a).1);
                let args: Vec<Value> = args.iter().map(|a| self.get(*a)).collect();
                let mut result = match (kind, args[0], ty) {
                    (OpKind::Number, Value::Object(variant), Scalar::Enum(name)) => {
                        Value::Number(self.variant_number(name, variant))
                    }
                    _ => evaluate(*kind, &args),
                };
                // A bool is 1 or 0 (CODEGEN.md G2): `and 1` gives one
                // (STORAGE.md §5.5).
                if f[*dest].ty == Scalar::Bool
                    && let Value::Number(x @ (0.0 | 1.0)) = result
                {
                    result = Value::Bool(x == 1.0);
                }
                self.put(*dest, result, is_undefined);
            }
            Instr::Elem {
                dest,
                array,
                indices,
                checked,
                is_unsafe,
            } => {
                let Some(leading) = self.leading(*array, indices) else {
                    // An unchecked elem was proven in range: reaching here is
                    // a compiler bug, not a program stop. In an `unsafe` block
                    // it is the program's mistake, and anything may follow
                    // (SEMANTICS.md S20).
                    assert!(*checked || *is_unsafe, "unchecked elem out of range");
                    return Err(FAILED_CHECK);
                };
                let (at, _) = self.part(*array, &leading);
                let elements = self.frame().elements(*array);
                self.hold(*dest, Held::Elem(elements, at));
            }
            Instr::Check { index, size, .. } => {
                if u64::try_from(self.index(*index)).is_ok_and(|k| k < *size) {
                    return Ok(());
                }
                return Err(FAILED_CHECK);
            }
            Instr::Slot { dest, array, index } => {
                let place = self.place(*array, *index);
                self.hold(*dest, Held::Place(place));
            }
            Instr::Save { saved, checked } => return self.save(saved, *checked),
            Instr::Restore(saved) => {
                self.restore(saved);
                if self.options.static_frames {
                    // Its variable holds what the call was given (CALLS.md C10).
                    for (p, by) in &saved.undone {
                        let x = self.get((*p).into()).number() - *by as f64;
                        self.set(*p, Value::Number(x));
                    }
                }
            }
            Instr::Bank { dest, part, layout } => {
                // Moved out of a loop, a bank can be read before the bounds
                // check that guards its use: past the table it holds no block,
                // and the check stops the program before it is used.
                let block = usize::try_from(self.index(*part))
                    .ok()
                    .and_then(|k| layout.blocks.get(k));
                let held = block.map_or(Value::Null, |b| object(format!("<{b}>")));
                self.set(*dest, held);
            }
            Instr::TableName {
                dest,
                index,
                layout,
            } => {
                let name = layout.element(self.index(*index), &self.info().content);
                self.set(*dest, name.map_or(Value::Null, Value::Object));
            }
            Instr::TextRead { dest, codes, index } => {
                let code = usize::try_from(self.index(*index))
                    .ok()
                    .and_then(|k| codes.get(k));
                let raw = code.map_or(Value::Null, |c| Value::Number(f64::from(*c)));
                self.set(*dest, self.decode(raw, f[*dest].ty));
            }
            Instr::Address {
                dest,
                block,
                offset,
                ..
            } => self.hold(*dest, Held::Address(*block, *offset)),
            Instr::Key { dest, name, .. } => self.hold(*dest, Held::Key(*name)),
            Instr::Load { dest, elem } => {
                let value = match self.held(*elem) {
                    Held::Elem(elements, at) => {
                        elements.borrow().get(at).copied().unwrap_or_default()
                    }
                    _ => self.load(*elem, f[*dest].ty),
                };
                self.set(*dest, value);
            }
            Instr::Store { elem, value } => {
                let x = self.get(*value);
                if let Held::Elem(elements, at) = self.held(*elem) {
                    elements.borrow_mut().insert(*at, x);
                } else {
                    let place = self.resolve(*elem);
                    self.write_place(place, x, f.type_of(*value));
                }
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
                let callee = &self.program.functions[function];
                let args = self.pass(args);
                self.frame().awaited = dests;
                let caller = self.frame();
                let base = caller.base + std::mem::take(&mut caller.left);
                self.frames.push(Frame {
                    base,
                    ..Frame::of(callee)
                });
                self.receive(&callee.params, args, false);
            }
            Instr::Mindustry {
                dests, name, args, ..
            } => self.mindustry(dests, *name, args)?,
        }
        Ok(())
    }

    fn copy_array(
        &mut self,
        (dest, dest_indices): (ArrayId, &[Operand]),
        (src, src_indices): (ArrayId, &[Operand]),
    ) -> Result<(), Halt> {
        // Leading indices are checked like an elem's (IR.md §4.3).
        let leading = self
            .leading(dest, dest_indices)
            .zip(self.leading(src, src_indices));
        let Some((to, from)) = leading else {
            assert!(self.storage.is_none(), "copy_array index out of range");
            return Err(FAILED_CHECK);
        };
        let (to, _) = self.part(dest, &to);
        let (from, size) = self.part(src, &from);
        if self.storage.is_some() {
            let arrays = &self.program.arrays;
            let values: Vec<Value> = (from..from + size)
                .map(|k| self.read_place(self.place(src, k), arrays[src].element))
                .collect();
            for (k, value) in (to..).zip(values) {
                self.write_place(self.place(dest, k), value, arrays[dest].element);
            }
            return Ok(());
        }
        let elements = self.frame().elements(src);
        let values: Vec<Option<Value>> = {
            let elements = elements.borrow();
            (from..from + size)
                .map(|k| elements.get(&k).copied())
                .collect()
        };
        let elements = self.frame().elements(dest);
        let mut elements = elements.borrow_mut();
        for (k, value) in (to..).zip(values) {
            match value {
                Some(value) => elements.insert(k, value),
                None => elements.remove(&k),
            };
        }
        Ok(())
    }

    fn save(&mut self, saved: &Saved, checked: bool) -> Result<(), Halt> {
        let stack = self.program.stack.as_ref().expect("a planned stack");
        let arrays = &self.program.arrays;
        let slots = saved.slots(arrays);
        let base = self.frame().base;
        if base + slots > stack.capacity {
            assert!(checked, "a save proved to fit overflowed");
            return Err(Halt::Stop { overflow: true }); // (CALLS.md C6)
        }
        self.frame().left = slots;
        let base = base as usize;
        if self.stack.len() < base + slots as usize {
            self.stack.resize(base + slots as usize, None);
        }
        for slot in saved.moves.iter().filter(|slot| **slot > 0) {
            self.stack[base + slot] = Some(self.read(saved.values[slot - 1].into()));
        }
        let mut slot = base + 1 + saved.values.len();
        for a in &saved.arrays {
            for k in 0..arrays[*a].size() {
                let value = self.read_place(self.place(*a, k), arrays[*a].element);
                self.stack[slot] = Some((value, false));
                slot += 1;
            }
        }
        Ok(())
    }

    fn restore(&mut self, saved: &Saved) {
        let arrays = &self.program.arrays;
        let base = self.frame().base as usize;
        for slot in saved.moves.iter().filter(|slot| **slot > 0) {
            let (x, is_undefined) = self.stack[base + slot].expect("a saved value");
            self.put(saved.values[slot - 1], x, is_undefined);
        }
        let mut slot = base + 1 + saved.values.len();
        for a in &saved.arrays {
            for k in 0..arrays[*a].size() {
                let (value, _) = self.stack[slot].expect("a saved element");
                self.write_place(self.place(*a, k), value, arrays[*a].element);
                slot += 1;
            }
        }
    }

    // The world (MINDUSTRY.md §5.1).

    fn mindustry(&mut self, dests: &[ValueId], name: Name, args: &[Operand]) -> Result<(), Halt> {
        let f = self.f();
        let result = match (name.as_str(), args) {
            ("print", [x]) => {
                let text = self.print_text(*x);
                self.printed.push(text);
                return Ok(());
            }
            (EXPOSED_WRITE, [Operand::Const(Const::Str(var)), x]) => {
                // MLOG holds a bool as 1 or 0 (IR.md I2).
                let value = as_mlog(self.get(*x));
                self.exposed.insert(*var, value);
                return Ok(());
            }
            (EXPOSED_READ, [Operand::Const(Const::Str(var))]) => {
                self.exposed.get(var).copied().unwrap_or_default()
            }
            (SYNC, [Operand::Const(Const::Str(var))]) => {
                let value = self.exposed.get(var).copied().unwrap_or_default();
                self.world.log.push(format!("sync {}", value.show()));
                return Ok(());
            }
            ("print_locale", [name]) => {
                let name = self.get(*name);
                self.printed.push(locale_text(name));
                return Ok(());
            }
            ("lookup", [category, index]) => {
                let category = self.get(*category).object().expect("a category");
                lookup(&category, self.get(*index), self.content())
            }
            (name, [index]) if name.starts_with("lookup_") => {
                lookup(&name["lookup_".len()..], self.get(*index), self.content())
            }
            ("print_char", [x]) => {
                self.printed.extend(printed_char(self.get(*x)));
                return Ok(());
            }
            ("stop", []) => return Err(Halt::Stop { overflow: false }),
            ("pack_color", [r, g, b, a]) => {
                let channels = [r, g, b, a].map(|x| self.get(*x).number());
                Value::Number(pack_color(channels))
            }
            ("unpack_color", [color]) => {
                let channels = unpack_color(self.get(*color).number());
                for (d, x) in dests.iter().zip(channels) {
                    self.set(*d, Value::Number(x));
                }
                return Ok(());
            }
            ("Content.sensor", [thing, Operand::Symbol(property, _)])
                if *property == "id"
                    && let Some(name) = self.get(*thing).object()
                    && let Some(id) = content_id(name, self.content()) =>
            {
                id
            }
            (TEAM_OF, [x]) => match self.get(*x) {
                Value::Null => Value::Null,
                id => team(id),
            },
            ("sensor", [c, Operand::Symbol(..)]) => {
                let content = self.get(*c).object();
                content.map_or(Value::Null, |c| object(&c[1..]))
            }
            ("builtin", [Operand::Symbol(name, _)]) => {
                // A fixed stand-in: the world isn't simulated.
                if *name == "unit" {
                    self.world.bound
                } else if f[dests[0]].ty == Scalar::Number {
                    let given = self.options.builtins.get(name);
                    Value::Number(given.copied().unwrap_or(1.0))
                } else {
                    object(format!("<{name}>"))
                }
            }
            ("rand", [x]) => rand_stand_in(self.get(*x)),
            ("link", [Operand::Const(Const::Str(block))]) => object(format!("<{block}>")),
            _ => {
                let op = operation(&name).unwrap_or_else(|| panic!("no operation {name}"));
                self.operation(op, dests, args);
                return Ok(());
            }
        };
        self.set(dests[0], result);
        Ok(())
    }

    fn print_text(&self, x: Operand) -> String {
        let value = self.get(x);
        if !self.options.mlog_print {
            return value.show();
        }
        match (value, self.f().type_of(x)) {
            (Value::Object(variant), Scalar::Enum(name)) => {
                self.variant_number(name, variant).to_string()
            }
            _ => value.printed(),
        }
    }

    /// Runs a Mindustry operation through the shared world model, as the MLOG
    /// it generates: its operands are given by placeholder names.
    fn operation(&mut self, op: &Operation, dests: &[ValueId], args: &[Operand]) {
        let mut known: FxHashMap<Name, Value> = FxHashMap::default();
        let mut operands = Vec::new();
        for (k, a) in args.iter().enumerate() {
            if let Operand::Const(Const::Variant { variant, .. }) = a {
                operands.push(*variant);
                continue;
            }
            let name = Name::new(format!("_o{k}"));
            known.insert(name, as_mlog(self.get(*a)));
            operands.push(name);
        }
        if op.binds() {
            // The checker made sure a unit method's receiver is the bound unit
            // (MINDUSTRY.md W5).
            assert_eq!(known[&operands[0]], self.world.bound, "{}", op.name);
        }
        let names: Vec<Name> = (0..dests.len().max(1) + op.temps)
            .map(|k| Name::new(format!("_d{k}")))
            .collect();
        for line in operations::lines(op, &names, &operands) {
            let bound = self.world.bound;
            let get = |token: Name| match known.get(&token) {
                Some(x) => *x,
                None if token == "@unit" => bound,
                None if token.starts_with('@') => Value::Object(token),
                None if token == "true" => Value::Number(1.0),
                None if token == "false" => Value::Number(0.0),
                None => token.parse().map_or(Value::Null, Value::Number),
            };
            let written = if line[0] == "set" {
                vec![(line[1], get(line[2]))]
            } else {
                let written = self.world.execute(&line, get);
                written.unwrap_or_else(|e| panic!("the world can't run {line:?}: {e}"))
            };
            known.extend(written);
        }
        let f = self.f();
        for (d, name) in dests.iter().zip(names) {
            let x = known.get(&name).copied().unwrap_or_default();
            self.set(
                *d,
                match f[*d].ty {
                    Scalar::Bool => Value::Bool(x.number() != 0.0),
                    _ => x,
                },
            );
        }
    }
}

/// A `bool` as MLOG holds it.
fn as_mlog(x: Value) -> Value {
    match x {
        Value::Bool(_) => Value::Number(x.number()),
        _ => x,
    }
}

/// A value with a range must be a number in it (I8, O10): anything else is a
/// compiler bug.
fn check_range(v: &mist::ir::Value, x: Value) {
    let Some(r) = v.range else {
        return;
    };
    let hint = v.hint;
    let Value::Number(x) = x else {
        panic!("'{hint}' has range {r} but is {x:?}");
    };
    assert!(r.lo <= x && x <= r.hi, "'{hint}' has range {r} but is {x}");
    assert!(
        !r.integer || is_integer(x),
        "'{hint}' is {x}, not an integer"
    );
}

/// The comparison a `branch` makes is the operation of the same name.
#[cfg(test)]
mod tests {
    use mist::mlog::{Cmp, OpKind};

    use super::*;

    #[test]
    fn comparisons_agree() {
        for cmp in Cmp::ALL {
            for (a, b) in [(0.0, 1.0), (1.0, 1.0), (2.0, 1.0)] {
                let (a, b) = (Value::Number(a), Value::Number(b));
                let op = OpKind::parse(cmp.text()).unwrap();
                assert_eq!(evaluate(op, &[a, b]), Value::Bool(cmp.holds(a, b)));
            }
        }
    }
}
