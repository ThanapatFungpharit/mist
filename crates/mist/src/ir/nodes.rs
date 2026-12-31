//! The nodes of the intermediate representation (IR.md).
//!
//! A program is a set of functions. A function is a control-flow graph of
//! basic blocks in SSA form, with block parameters instead of phi nodes (I1).
//! Values keep their Mist scalar types (I2). Arrays are storage objects,
//! accessed through a selected element (I4).
//!
//! A function owns its values and blocks and the program owns the arrays,
//! which functions pass to each other: ids tell them apart.

use std::fmt;
use std::ops::{Index, IndexMut};

use indexmap::IndexMap;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::content::Content;
use crate::intern::Name;
use crate::mlog::{Cmp, OpKind};
use crate::numbers::{Number, short_text};
use crate::processors::Allocation;
use crate::semantics::Type;

macro_rules! ids {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => { $(
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub u32);

        impl $name {
            pub fn index(self) -> usize {
                self.0 as usize
            }
        }

        impl From<usize> for $name {
            fn from(n: usize) -> $name {
                $name(u32::try_from(n).expect("fewer than 2^32"))
            }
        }
    )* };
}

ids! {
    /// A value of one function.
    ValueId,
    /// A block of one function.
    BlockId,
    /// An array of the program.
    ArrayId,
}

// Types.

/// The type of a value: what one variable holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scalar {
    Number,
    Bool,
    Str,
    Item,
    Liquid,
    UnitType,
    Block,
    Team,
    StatusEffect,
    Weather,
    Sound,
    /// `Unit`: a unit of the game.
    Unit,
    Building,
    /// What `sensor` reads, such as `@health`.
    Property,
    Enum(Name),
    /// An element reference made by `elem` (I4).
    ElemRef,
}

impl Scalar {
    /// The scalar type that is `ty`, if it is one.
    pub fn of(ty: &Type) -> Option<Scalar> {
        Some(match ty {
            // A marker is its number.
            Type::Number | Type::Marker => Scalar::Number,
            Type::Bool => Scalar::Bool,
            Type::Str => Scalar::Str,
            Type::Item => Scalar::Item,
            Type::Liquid => Scalar::Liquid,
            Type::UnitType => Scalar::UnitType,
            Type::Block => Scalar::Block,
            Type::Team => Scalar::Team,
            Type::StatusEffect => Scalar::StatusEffect,
            Type::Weather => Scalar::Weather,
            Type::Sound => Scalar::Sound,
            Type::UnitRef | Type::Null => Scalar::Unit,
            // A canvas is the display that it is sent to.
            Type::Building | Type::Canvas => Scalar::Building,
            Type::Property => Scalar::Property,
            Type::Enum(name) => Scalar::Enum(Name::new(&**name)),
            Type::ElemRef => Scalar::ElemRef,
            Type::Unit
            | Type::Array(..)
            | Type::Ref { .. }
            | Type::Struct(_)
            | Type::Closure(_)
            | Type::Error
            | Type::Never => return None,
        })
    }

    pub fn is_content(self) -> bool {
        matches!(
            self,
            Scalar::Item | Scalar::Liquid | Scalar::UnitType | Scalar::Block | Scalar::Team
        )
    }

    /// What has a constant for each value (`Type::is_named`).
    pub fn is_named(self) -> bool {
        self.is_content() || matches!(self, Scalar::StatusEffect | Scalar::Weather | Scalar::Sound)
    }

    pub fn is_enum(self) -> bool {
        matches!(self, Scalar::Enum(_))
    }
}

impl fmt::Display for Scalar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Scalar::Number => "number",
            Scalar::Bool => "bool",
            Scalar::Str => "str",
            Scalar::Item => "Item",
            Scalar::Liquid => "Liquid",
            Scalar::UnitType => "UnitType",
            Scalar::Block => "Block",
            Scalar::Team => "Team",
            Scalar::StatusEffect => "StatusEffect",
            Scalar::Weather => "Weather",
            Scalar::Sound => "Sound",
            Scalar::Unit => "Unit",
            Scalar::Building => "Building",
            Scalar::Property => "Property",
            Scalar::Enum(name) => name,
            Scalar::ElemRef => "elemref",
        })
    }
}

/// The element type and dimensions of an array, without an object.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ArrayShape {
    pub element: Scalar,
    pub dims: Vec<u64>,
}

impl fmt::Display for ArrayShape {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let dims: Vec<String> = self.dims.iter().map(u64::to_string).collect();
        write!(f, "[{}; {}]", self.element, dims.join(", "))
    }
}

/// What a function takes or returns at one place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shape {
    Scalar(Scalar),
    Array(ArrayShape),
}

impl fmt::Display for Shape {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Shape::Scalar(t) => t.fmt(f),
            Shape::Array(a) => a.fmt(f),
        }
    }
}

// Operands.

/// Numeric range metadata (I8): every value lies in `[lo, hi]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Range {
    pub lo: f64,
    pub hi: f64,
    pub integer: bool,
}

impl fmt::Display for Range {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = if self.integer { "int " } else { "" };
        write!(
            f,
            "{kind}[{}, {}]",
            short_text(self.lo),
            short_text(self.hi)
        )
    }
}

/// An SSA value: defined once, by an instruction or as a block parameter.
#[derive(Clone, Copy, Debug)]
pub struct Value {
    pub ty: Scalar,
    /// A source name, for reading printed IR only. Never emitted (DOCS §5.1).
    pub hint: Name,
    pub range: Option<Range>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Const {
    Number(Number),
    Bool(bool),
    Str(Name),
    Variant {
        enumeration: Name,
        variant: Name,
        /// The number that stands for it (I2).
        number: i64,
    },
}

impl Const {
    pub fn int(n: impl Into<i128>) -> Const {
        Const::Number(Number::Int(n.into()))
    }

    pub fn ty(self) -> Scalar {
        match self {
            Const::Number(_) => Scalar::Number,
            Const::Bool(_) => Scalar::Bool,
            Const::Str(_) => Scalar::Str,
            Const::Variant { enumeration, .. } => Scalar::Enum(enumeration),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Operand {
    Value(ValueId),
    Const(Const),
    /// A built-in MLOG constant such as `@copper` or `@this`. The name `null`
    /// stands for MLOG's `null`, written without `@`.
    Symbol(Name, Scalar),
    /// No value: an operand on a path where the source never assigned one.
    /// The checker's definite-assignment rule (S10) means no undef is ever
    /// read.
    Undef(Scalar),
}

impl Operand {
    pub fn null(ty: Scalar) -> Operand {
        Operand::Symbol(Name::new("null"), ty)
    }

    pub fn number(n: impl Into<i128>) -> Operand {
        Operand::Const(Const::int(n))
    }

    pub fn value(self) -> Option<ValueId> {
        match self {
            Operand::Value(v) => Some(v),
            _ => None,
        }
    }

    pub fn constant(self) -> Option<Const> {
        match self {
            Operand::Const(c) => Some(c),
            _ => None,
        }
    }

    pub fn is_null(self) -> bool {
        matches!(self, Operand::Symbol(name, _) if name == "null")
    }
}

impl From<ValueId> for Operand {
    fn from(v: ValueId) -> Operand {
        Operand::Value(v)
    }
}

impl From<Const> for Operand {
    fn from(c: Const) -> Operand {
        Operand::Const(c)
    }
}

// Arrays.

/// Where an array lives, once storage selection has chosen.
#[derive(Clone, Debug, PartialEq)]
pub enum Layout {
    /// One processor variable per element (STORAGE.md §5.1). The number is
    /// the one in the elements' names.
    Scalar(u32),
    /// Numbers `base` to `base + size - 1` of a memory block (STORAGE.md
    /// §5.2).
    Memory {
        block: Name,
        base: u64,
    },
    /// Element `i` is the processor variable named after content `base + i`
    /// of a `lookup` category (STORAGE.md §5.3).
    Keyed {
        category: Name,
        base: u64,
    },
    Spanned(Spanned),
    /// `per_word` elements of `bits` bits each in every number of `words`, an
    /// array of numbers with its own layout: element `i` is bits
    /// `(i % per_word) * bits` and up of word `i / per_word` (STORAGE.md
    /// §5.5). Storage selection turns each access into word accesses, so no
    /// `elem` of a packed array is left.
    Packed {
        words: ArrayId,
        per_word: u64,
        bits: u32,
    },
    Table(Table),
    Text(Text),
}

/// Element `i` is number `i % capacity` of memory block
/// `blocks[i / capacity]`, each block holding `capacity` (a power of two).
/// Which block is read at run time from `table`: numbers `table_base` to
/// `table_base + blocks.len() - 1` of it hold the blocks themselves, written
/// once on the first run (STORAGE.md §5.4). Needs memory that keeps
/// objects (STORAGE.md §8.4).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Spanned {
    pub blocks: Vec<Name>,
    pub capacity: u64,
    pub table: Name,
    pub table_base: u64,
}

/// One processor variable per element, as scalarized arrays have, found at
/// run time through a `@counter` table of their names (STORAGE.md §5.7).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Table {
    /// The number in the table elements' names, `_a<id>_<k>`.
    pub id: u32,
    pub size: u64,
    /// For a hybrid: elements `0` to `prefix - 1` are keyed, named after
    /// content of this `lookup` category, and only the rest are in the table.
    pub keyed: Option<Name>,
    /// How many elements are keyed: even, so table entries pair up.
    pub prefix: u64,
}

impl Table {
    /// The variable of element `k`: a content name for a hybrid's keyed
    /// elements, `_a<id>_<k>` for the rest; `None` past the array, where the
    /// bounds check stops the program first.
    pub fn element(&self, k: i64, content: &Content) -> Option<Name> {
        let k = u64::try_from(k).ok().filter(|k| *k < self.size)?;
        if k < self.prefix {
            let category = self.keyed.expect("a hybrid's category");
            return Some(content[&category][k as usize]);
        }
        Some(element_name(self.id, k))
    }
}

/// The variable of element `index` of the scalarized array or table `id`.
pub fn element_name(id: u32, index: u64) -> Name {
    Name::new(format!("_a{id}_{index}"))
}

/// The characters of a constant string, for an array nothing but its
/// initialization writes (STORAGE.md §5.8). Element `i` is `codes[i]`,
/// divided by `divisor` and less `offset`, or the content of `category` with
/// that `lookup` index.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Text {
    pub codes: Vec<u16>,
    pub offset: i64,
    pub divisor: i64,
    pub category: Option<Name>,
}

/// An array object: storage, not an SSA value (I4).
#[derive(Clone, Debug)]
pub struct Array {
    pub element: Scalar,
    pub dims: Vec<u64>,
    pub hint: Name,
    pub layout: Option<Layout>,
}

impl Array {
    pub fn size(&self) -> u64 {
        self.dims.iter().product()
    }

    pub fn shape(&self) -> ArrayShape {
        ArrayShape {
            element: self.element,
            dims: self.dims.clone(),
        }
    }
}

/// The arrays of a program.
#[derive(Clone, Debug, Default)]
pub struct Arrays(Vec<Array>);

impl Arrays {
    pub fn add(&mut self, array: Array) -> ArrayId {
        self.0.push(array);
        ArrayId::from(self.0.len() - 1)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Array> {
        self.0.iter()
    }
}

impl Index<ArrayId> for Arrays {
    type Output = Array;

    fn index(&self, a: ArrayId) -> &Array {
        &self.0[a.index()]
    }
}

impl IndexMut<ArrayId> for Arrays {
    fn index_mut(&mut self, a: ArrayId) -> &mut Array {
        &mut self.0[a.index()]
    }
}

// Instructions (I5).

/// What a Mindustry operation may touch (I7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Pure,
    Reads,
    Writes,
}

impl fmt::Display for Effect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Effect::Pure => "pure",
            Effect::Reads => "reads",
            Effect::Writes => "writes",
        })
    }
}

/// An argument or a result: a scalar, or a whole array.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arg {
    Scalar(Operand),
    Array(ArrayId),
}

/// Where a scalar or a whole array goes: a parameter or a call's result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dest {
    Value(ValueId),
    Array(ArrayId),
}

/// The block an `address` is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MemoryBlock {
    Named(Name),
    /// A value holding the block (from `bank`).
    Held(ValueId),
}

/// What a call leaves on the stack: its function's return address, in slot 0, then
/// `values`, a slot each, then the elements of `arrays` (CALLS.md C12).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    pub values: Vec<ValueId>,
    /// The slots of the return address and of `values` that this `save` writes or this
    /// `restore` reads, in order. The others are there already, or aren't needed yet.
    pub moves: Vec<usize>,
    /// Whole arrays local to the function, saved element by element after
    /// `values` (CALLS.md §6).
    pub arrays: Vec<ArrayId>,
    /// Parameters that aren't saved: after the call the variable of each holds the
    /// parameter plus this number (CALLS.md C10).
    pub undone: Vec<(ValueId, i64)>,
}

impl Saved {
    pub fn slots(&self, arrays: &Arrays) -> u64 {
        let elements: u64 = self.arrays.iter().map(|a| arrays[*a].size()).sum();
        1 + self.values.len() as u64 + elements
    }
}

/// How often a branch went each way in trial runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tried {
    pub ways: [u32; 2],
    /// Whether the runs once couldn't tell which way it goes, or came to it by a way that
    /// they had made up.
    pub is_vague: bool,
}

#[derive(Clone, Debug)]
pub enum Instr {
    Copy {
        dest: ValueId,
        src: Operand,
    },
    Op {
        dest: ValueId,
        kind: OpKind,
        args: Vec<Operand>,
    },
    /// Select one element of an array, with one index per dimension (I4).
    Elem {
        dest: ValueId,
        array: ArrayId,
        indices: Vec<Operand>,
        /// Whether the indices need a run-time bounds check (IR.md §4.2).
        /// Range analysis clears it when it proves them in range.
        checked: bool,
        /// Whether it is unchecked because the program said so, in an
        /// `unsafe` block (SEMANTICS.md S20), and not because anything was
        /// proven.
        is_unsafe: bool,
    },
    /// Stop the program unless `0 <= trunc(index) < size` (STORAGE.md M3).
    Check {
        index: Operand,
        size: u64,
        /// Whether `0 <= trunc(index)` still needs its test: range analysis
        /// clears it where that is proven (OPTIMIZE.md O20).
        low: bool,
        /// The same for `trunc(index) < size`.
        high: bool,
    },
    /// Element `index` of a scalarized array: its own variable.
    Slot {
        dest: ValueId,
        array: ArrayId,
        index: u64,
    },
    /// Number `offset` of a memory block.
    Address {
        dest: ValueId,
        block: MemoryBlock,
        offset: Operand,
        /// The array the element belongs to, for call planning (CALLS.md §6).
        array: Option<ArrayId>,
    },
    /// The memory block holding part `part` of a spanned array: read from its
    /// table, which is written once and never changes, so this is pure.
    Bank {
        dest: ValueId,
        part: Operand,
        layout: Spanned,
    },
    /// The name of element `index` of a `Table` array: a string, for a `key`.
    /// Pure, but never moved ahead of the bounds check that guards it: past
    /// the table, the `@counter` jump that finds the name would go to any
    /// line (STORAGE.md §5.7).
    TableName {
        dest: ValueId,
        index: Operand,
        layout: Table,
    },
    /// Character `trunc(index)` of a constant string, as its code:
    /// `read dest "<codes>" index` (`ReadI`). `null` past either
    /// end, so it is pure and may run before the bounds check that guards it.
    /// The result is a number, a bool (code 1 or 0) or an enum (its variant's
    /// index).
    TextRead {
        dest: ValueId,
        codes: Vec<u16>,
        index: Operand,
    },
    /// The processor variable named by the string `name`.
    Key {
        dest: ValueId,
        name: Operand,
        /// The array the element belongs to, for call planning (CALLS.md §6).
        array: Option<ArrayId>,
    },
    Load {
        dest: ValueId,
        elem: ValueId,
    },
    Store {
        elem: ValueId,
        value: Operand,
    },
    /// Copy a whole array, or the sub-array selected by leading indices.
    CopyArray {
        dest: ArrayId,
        dest_indices: Vec<Operand>,
        src: ArrayId,
        src_indices: Vec<Operand>,
        /// Whether its leading indices aren't checked, in an `unsafe` block
        /// (SEMANTICS.md S20).
        is_unsafe: bool,
    },
    /// Call a function (I6). `dests` receive its results: the return value's
    /// leaves, then the final values of its `&mut` scalar parameters.
    Call {
        dests: Vec<Dest>,
        function: Name,
        args: Vec<Arg>,
        /// Set by call planning: the caller returns the results right away,
        /// so code generation forwards its return address (CALLS.md C4).
        tail: bool,
    },
    /// A Mindustry operation (I7).
    Mindustry {
        dests: Vec<ValueId>,
        name: Name,
        args: Vec<Operand>,
        effect: Effect,
    },
    /// Push values onto the stack before a call that can re-enter the
    /// function (CALLS.md C5). Stops the program when the stack is full.
    Save {
        saved: Saved,
        /// Whether code generation checks for room first; cleared when the
        /// recursion depth is proved bounded (CALLS.md §6).
        checked: bool,
    },
    /// Pop what the matching `save` pushed back into the same variables. The
    /// one instruction that writes values already defined: it comes after all
    /// optimization (CALLS.md C5).
    Restore(Saved),
}

impl Instr {
    /// The values the instruction defines.
    pub fn defs(&self) -> impl Iterator<Item = ValueId> + '_ {
        let (one, many, dests): (Option<ValueId>, &[ValueId], &[Dest]) = match self {
            Instr::Copy { dest, .. }
            | Instr::Op { dest, .. }
            | Instr::Elem { dest, .. }
            | Instr::Slot { dest, .. }
            | Instr::Address { dest, .. }
            | Instr::Bank { dest, .. }
            | Instr::TableName { dest, .. }
            | Instr::TextRead { dest, .. }
            | Instr::Key { dest, .. }
            | Instr::Load { dest, .. } => (Some(*dest), &[], &[]),
            Instr::Mindustry { dests, .. } => (None, dests, &[]),
            Instr::Call { dests, .. } => (None, &[], dests),
            Instr::Check { .. }
            | Instr::Store { .. }
            | Instr::CopyArray { .. }
            | Instr::Save { .. }
            | Instr::Restore(_) => (None, &[], &[]),
        };
        let values = dests.iter().filter_map(|d| match d {
            Dest::Value(v) => Some(*v),
            Dest::Array(_) => None,
        });
        one.into_iter().chain(many.iter().copied()).chain(values)
    }

    /// Calls `f` with each value the instruction defines, to rename it.
    pub fn for_each_def_mut(&mut self, mut f: impl FnMut(&mut ValueId)) {
        match self {
            Instr::Copy { dest, .. }
            | Instr::Op { dest, .. }
            | Instr::Elem { dest, .. }
            | Instr::Slot { dest, .. }
            | Instr::Address { dest, .. }
            | Instr::Bank { dest, .. }
            | Instr::TableName { dest, .. }
            | Instr::TextRead { dest, .. }
            | Instr::Key { dest, .. }
            | Instr::Load { dest, .. } => f(dest),
            Instr::Mindustry { dests, .. } => dests.iter_mut().for_each(f),
            Instr::Call { dests, .. } => {
                for d in dests {
                    if let Dest::Value(v) = d {
                        f(v);
                    }
                }
            }
            Instr::Check { .. }
            | Instr::Store { .. }
            | Instr::CopyArray { .. }
            | Instr::Save { .. }
            | Instr::Restore(_) => {}
        }
    }

    /// Calls `f` with each operand the instruction reads, in order.
    pub fn for_each_use(&self, mut f: impl FnMut(Operand)) {
        match self {
            Instr::Copy { src, .. } => f(*src),
            Instr::Op { args, .. } | Instr::Mindustry { args, .. } => {
                args.iter().copied().for_each(f);
            }
            Instr::Elem { indices, .. } => indices.iter().copied().for_each(f),
            Instr::Check { index, .. }
            | Instr::TableName { index, .. }
            | Instr::TextRead { index, .. } => f(*index),
            Instr::Address { block, offset, .. } => {
                f(*offset);
                if let MemoryBlock::Held(v) = block {
                    f(Operand::Value(*v));
                }
            }
            Instr::Bank { part, .. } => f(*part),
            Instr::Key { name, .. } => f(*name),
            Instr::Load { elem, .. } => f(Operand::Value(*elem)),
            Instr::Store { elem, value } => {
                f(Operand::Value(*elem));
                f(*value);
            }
            Instr::CopyArray {
                dest_indices,
                src_indices,
                ..
            } => dest_indices.iter().chain(src_indices).copied().for_each(f),
            Instr::Call { args, .. } => for_each_scalar(args, f),
            Instr::Save { saved, .. } => {
                saved.values.iter().for_each(|v| f(Operand::Value(*v)));
            }
            Instr::Slot { .. } | Instr::Restore(_) => {}
        }
    }

    pub fn uses(&self) -> Vec<Operand> {
        let mut out = Vec::new();
        self.for_each_use(|x| out.push(x));
        out
    }

    /// Puts what `f` gives in the place of each operand the instruction
    /// reads. A `save` keeps the values it names.
    pub fn map_uses(&mut self, mut f: impl FnMut(Operand) -> Operand) {
        match self {
            Instr::Copy { src: x, .. }
            | Instr::Check { index: x, .. }
            | Instr::TableName { index: x, .. }
            | Instr::TextRead { index: x, .. }
            | Instr::Bank { part: x, .. }
            | Instr::Key { name: x, .. } => *x = f(*x),
            Instr::Op { args: xs, .. }
            | Instr::Mindustry { args: xs, .. }
            | Instr::Elem { indices: xs, .. } => xs.iter_mut().for_each(|x| *x = f(*x)),
            Instr::Address { block, offset, .. } => {
                *offset = f(*offset);
                if let MemoryBlock::Held(v) = block {
                    map_value(v, f);
                }
            }
            Instr::Load { elem, .. } => map_value(elem, f),
            Instr::Store { elem, value } => {
                map_value(elem, &mut f);
                *value = f(*value);
            }
            Instr::CopyArray {
                dest_indices,
                src_indices,
                ..
            } => dest_indices
                .iter_mut()
                .chain(src_indices)
                .for_each(|x| *x = f(*x)),
            Instr::Call { args, .. } => map_scalars(args, f),
            Instr::Slot { .. } | Instr::Save { .. } | Instr::Restore(_) => {}
        }
    }
}

impl Instr {
    /// Calls `f` with each array the instruction names, results first. A
    /// `load` or `store` names none: it goes through an element reference.
    pub fn for_each_array(&self, mut f: impl FnMut(ArrayId)) {
        match self {
            Instr::Elem { array, .. } | Instr::Slot { array, .. } => f(*array),
            Instr::Address { array, .. } | Instr::Key { array, .. } => {
                array.iter().copied().for_each(f);
            }
            Instr::CopyArray { dest, src, .. } => {
                f(*dest);
                f(*src);
            }
            Instr::Call { dests, args, .. } => {
                for d in dests {
                    if let Dest::Array(a) = d {
                        f(*a);
                    }
                }
                for a in args {
                    if let Arg::Array(a) = a {
                        f(*a);
                    }
                }
            }
            Instr::Save { saved, .. } | Instr::Restore(saved) => {
                saved.arrays.iter().copied().for_each(f);
            }
            Instr::Copy { .. }
            | Instr::Op { .. }
            | Instr::Check { .. }
            | Instr::Bank { .. }
            | Instr::TableName { .. }
            | Instr::TextRead { .. }
            | Instr::Load { .. }
            | Instr::Store { .. }
            | Instr::Mindustry { .. } => {}
        }
    }

    /// The same, to put others in their place.
    pub fn for_each_array_mut(&mut self, mut f: impl FnMut(&mut ArrayId)) {
        match self {
            Instr::Elem { array, .. } | Instr::Slot { array, .. } => f(array),
            Instr::Address { array, .. } | Instr::Key { array, .. } => {
                array.iter_mut().for_each(f);
            }
            Instr::CopyArray { dest, src, .. } => {
                f(dest);
                f(src);
            }
            Instr::Call { dests, args, .. } => {
                for d in dests {
                    if let Dest::Array(a) = d {
                        f(a);
                    }
                }
                for a in args {
                    if let Arg::Array(a) = a {
                        f(a);
                    }
                }
            }
            Instr::Save { saved, .. } | Instr::Restore(saved) => {
                saved.arrays.iter_mut().for_each(f);
            }
            Instr::Copy { .. }
            | Instr::Op { .. }
            | Instr::Check { .. }
            | Instr::Bank { .. }
            | Instr::TableName { .. }
            | Instr::TextRead { .. }
            | Instr::Load { .. }
            | Instr::Store { .. }
            | Instr::Mindustry { .. } => {}
        }
    }
}

fn map_value(v: &mut ValueId, mut f: impl FnMut(Operand) -> Operand) {
    *v = f(Operand::Value(*v)).value().expect("a value");
}

fn for_each_scalar(args: &[Arg], mut f: impl FnMut(Operand)) {
    for a in args {
        if let Arg::Scalar(x) = a {
            f(*x);
        }
    }
}

fn map_scalars(args: &mut [Arg], mut f: impl FnMut(Operand) -> Operand) {
    for a in args {
        if let Arg::Scalar(x) = a {
            *x = f(*x);
        }
    }
}

// Terminators.

/// A control-flow edge, with the arguments for the target's parameters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edge {
    pub target: BlockId,
    pub args: Vec<Operand>,
}

impl Edge {
    pub fn to(target: BlockId) -> Edge {
        Edge {
            target,
            args: Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub enum Terminator {
    Jump(Edge),
    /// Go to `then` if `left cmp right`, otherwise to `otherwise`.
    Branch {
        cmp: Cmp,
        left: Operand,
        right: Operand,
        then: Edge,
        otherwise: Edge,
    },
    Return(Vec<Arg>),
    /// The entry function is finished; MLOG restarts the program.
    End,
    Unreachable,
}

impl Terminator {
    pub fn edges(&self) -> impl DoubleEndedIterator<Item = &Edge> {
        let (a, b) = match self {
            Terminator::Jump(edge) => (Some(edge), None),
            Terminator::Branch {
                then, otherwise, ..
            } => (Some(then), Some(otherwise)),
            Terminator::Return(_) | Terminator::End | Terminator::Unreachable => (None, None),
        };
        a.into_iter().chain(b)
    }

    pub fn edges_mut(&mut self) -> impl DoubleEndedIterator<Item = &mut Edge> {
        let (a, b) = match self {
            Terminator::Jump(edge) => (Some(edge), None),
            Terminator::Branch {
                then, otherwise, ..
            } => (Some(then), Some(otherwise)),
            Terminator::Return(_) | Terminator::End | Terminator::Unreachable => (None, None),
        };
        a.into_iter().chain(b)
    }

    pub fn for_each_use(&self, mut f: impl FnMut(Operand)) {
        match self {
            Terminator::Branch { left, right, .. } => {
                f(*left);
                f(*right);
            }
            Terminator::Return(values) => for_each_scalar(values, &mut f),
            Terminator::Jump(_) | Terminator::End | Terminator::Unreachable => {}
        }
        self.edges().flat_map(|e| &e.args).copied().for_each(f);
    }

    pub fn uses(&self) -> Vec<Operand> {
        let mut out = Vec::new();
        self.for_each_use(|x| out.push(x));
        out
    }

    /// The whole arrays it returns.
    pub fn arrays(&self) -> impl Iterator<Item = ArrayId> + '_ {
        let values = match self {
            Terminator::Return(values) => &values[..],
            _ => &[],
        };
        values.iter().filter_map(|v| match v {
            Arg::Array(a) => Some(*a),
            Arg::Scalar(_) => None,
        })
    }

    pub fn map_uses(&mut self, mut f: impl FnMut(Operand) -> Operand) {
        match self {
            Terminator::Branch { left, right, .. } => {
                *left = f(*left);
                *right = f(*right);
            }
            Terminator::Return(values) => map_scalars(values, &mut f),
            Terminator::Jump(_) | Terminator::End | Terminator::Unreachable => {}
        }
        for edge in self.edges_mut() {
            edge.args.iter_mut().for_each(|x| *x = f(*x));
        }
    }
}

// Structure.

#[derive(Clone, Debug)]
pub struct Block {
    pub params: Vec<ValueId>,
    pub instrs: Vec<Instr>,
    pub terminator: Terminator,
}

impl Default for Block {
    fn default() -> Block {
        Block {
            params: Vec::new(),
            instrs: Vec::new(),
            terminator: Terminator::Unreachable,
        }
    }
}

impl Block {
    pub fn successors(&self) -> impl DoubleEndedIterator<Item = BlockId> + '_ {
        self.terminator.edges().map(|e| e.target)
    }
}

/// How the function gets back to its caller, once calls are planned
/// (CALLS.md C4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strategy {
    Address,
    Stack,
}

impl fmt::Display for Strategy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Strategy::Address => "address",
            Strategy::Stack => "stack",
        })
    }
}

#[derive(Clone, Debug)]
pub struct Function {
    pub name: Name,
    /// Scalar parameters and array objects, in order: each Mist parameter's
    /// leaves (I3), looking through references (I6).
    pub params: Vec<Dest>,
    pub results: Vec<Shape>,
    /// The blocks the function has, in order; the first is the entry block.
    /// It has no parameters: the function's `params` are defined on entry.
    pub order: Vec<BlockId>,
    /// Whether the body may read or change world state (§6 exclusivity).
    pub world_effects: bool,
    /// Always inlined: a loop that was a function for a while goes back (CALLS.md C14).
    pub inline: bool,
    /// Set by call planning.
    pub strategy: Option<Strategy>,
    /// Set by call planning: the scalar parameters whose variables naming keeps
    /// for them alone, as they hold the parameter's value whenever the function
    /// calls or returns: those that every call in its cycle passes on unchanged
    /// (CALLS.md C9), and those that it undoes after its calls (C10).
    pub kept_params: Vec<ValueId>,
    /// The headers of the loops that have their test at the end of each lap, with a first
    /// one before the loop (OPTIMIZE.md O26).
    pub rotated: Vec<BlockId>,
    /// What trial runs saw of each block's branch (CODEGEN.md G11), if there were any.
    pub tried: Vec<Tried>,
    /// Every value and block made so far, those no longer in use included.
    values: Vec<Value>,
    blocks: Vec<Block>,
}

impl Function {
    pub fn new(name: Name) -> Function {
        Function {
            name,
            params: Vec::new(),
            results: Vec::new(),
            order: Vec::new(),
            world_effects: false,
            inline: false,
            strategy: None,
            kept_params: Vec::new(),
            rotated: Vec::new(),
            tried: Vec::new(),
            values: Vec::new(),
            blocks: Vec::new(),
        }
    }

    pub fn entry(&self) -> BlockId {
        self.order[0]
    }

    pub fn add_value(&mut self, value: Value) -> ValueId {
        self.values.push(value);
        ValueId::from(self.values.len() - 1)
    }

    /// A new value without a name or a range.
    pub fn new_value(&mut self, ty: Scalar) -> ValueId {
        self.add_value(Value {
            ty,
            hint: Name::default(),
            range: None,
        })
    }

    /// A new block, not yet in `order`.
    pub fn add_block(&mut self, block: Block) -> BlockId {
        self.blocks.push(block);
        BlockId::from(self.blocks.len() - 1)
    }

    /// One more than the highest value id: the length of a table by value.
    pub fn value_count(&self) -> usize {
        self.values.len()
    }

    /// One more than the highest block id: the length of a table by block.
    pub fn block_count(&self) -> usize {
        self.blocks.len()
    }

    /// Every value made so far, by id.
    pub fn each_value(&self) -> impl Iterator<Item = &Value> {
        self.values.iter()
    }

    /// The function's blocks, in order.
    pub fn each_block(&self) -> impl DoubleEndedIterator<Item = (BlockId, &Block)> {
        self.order.iter().map(|b| (*b, &self[*b]))
    }

    /// The instructions of every block, in order.
    pub fn instrs(&self) -> impl Iterator<Item = &Instr> {
        self.order.iter().flat_map(|b| &self[*b].instrs)
    }

    pub fn type_of(&self, x: Operand) -> Scalar {
        match x {
            Operand::Value(v) => self[v].ty,
            Operand::Const(c) => c.ty(),
            Operand::Symbol(_, ty) | Operand::Undef(ty) => ty,
        }
    }

    pub fn scalar_params(&self) -> impl Iterator<Item = ValueId> + '_ {
        self.params.iter().filter_map(|p| match p {
            Dest::Value(v) => Some(*v),
            Dest::Array(_) => None,
        })
    }

    /// Has everything but the parameters use the array `new` in the place of `old`.
    pub fn rename_array(&mut self, old: ArrayId, new: ArrayId) {
        let rename = |a: &mut ArrayId| {
            if *a == old {
                *a = new;
            }
        };
        for k in 0..self.order.len() {
            let b = self.order[k];
            for i in &mut self[b].instrs {
                i.for_each_array_mut(rename);
            }
            if let Terminator::Return(values) = &mut self[b].terminator {
                for v in values {
                    if let Arg::Array(a) = v {
                        rename(a);
                    }
                }
            }
        }
    }

    pub fn array_params(&self) -> impl Iterator<Item = ArrayId> + '_ {
        self.params.iter().filter_map(|p| match p {
            Dest::Array(a) => Some(*a),
            Dest::Value(_) => None,
        })
    }
}

impl Index<ValueId> for Function {
    type Output = Value;

    fn index(&self, v: ValueId) -> &Value {
        &self.values[v.index()]
    }
}

impl IndexMut<ValueId> for Function {
    fn index_mut(&mut self, v: ValueId) -> &mut Value {
        &mut self.values[v.index()]
    }
}

impl Index<BlockId> for Function {
    type Output = Block;

    fn index(&self, b: BlockId) -> &Block {
        &self.blocks[b.index()]
    }
}

impl IndexMut<BlockId> for Function {
    fn index_mut(&mut self, b: BlockId) -> &mut Block {
        &mut self.blocks[b.index()]
    }
}

/// What storage selection decided for the whole program (STORAGE.md).
#[derive(Clone, Debug, Default)]
pub struct StorageInfo {
    pub content: Content,
    /// The key names the program declares for keyed arrays.
    pub declared: FxHashSet<Name>,
    /// The capacity of each memory block in use.
    pub memory: IndexMap<Name, u64>,
    /// The content categories keyed arrays use.
    pub categories: FxHashSet<Name>,
    /// The spanned arrays' layouts, whose tables the first run writes.
    pub spans: Vec<Spanned>,
    /// Each packed array's name, elements and words, for the report.
    pub packed: Vec<(Name, u64, u64)>,
    /// Each array kept in a constant string: its name and elements, for the
    /// report (STORAGE.md §5.8).
    pub texts: Vec<(Name, u64)>,
    /// The processor variables that hold the words of packed arrays: each is
    /// `null` before its first write and an integer in `[0, 2^53)` after, as
    /// storage writes nothing else there (STORAGE.md §5.5). The line optimizer
    /// merges constant bitwise steps on them (CODEGEN.md G10).
    pub words: FxHashSet<Name>,
}

/// Where saved values go (CALLS.md C6).
#[derive(Clone, Debug)]
pub struct Stack {
    /// `Memory` or `Keyed`.
    pub layout: Layout,
    /// How many values fit.
    pub capacity: u64,
}

#[derive(Clone, Debug)]
pub struct Program {
    pub functions: IndexMap<Name, Function>,
    /// The entry point: the top-level statements, ending in `end`.
    pub main: Function,
    pub arrays: Arrays,
    /// Each enum's variants, in order, and the numbers that stand for them (I2).
    pub enums: FxHashMap<Name, Vec<(Name, i64)>>,
    /// Set by call planning when some call re-enters a function.
    pub stack: Option<Stack>,
    /// The blocks the program links (MINDUSTRY.md W1).
    pub links: Vec<Name>,
    /// For each inlined function, its call sites inlined and its size then
    /// (CALLS.md C2), for the size report (CODEGEN.md G6).
    pub inlined: IndexMap<Name, (usize, usize)>,
    /// The processors that the program declares (CALLS.md C8).
    pub allocation: Option<Allocation>,
    /// A helper processor's program (CALLS.md C7): before it stops, it writes
    /// -1 to `mistcall`, so the processor that called it stops too.
    pub helper: bool,
    /// The arrays that hold something only right before and right after a call: the
    /// parameters and the results that a call copies (STORAGE.md §3).
    pub transfers: FxHashSet<ArrayId>,
    /// How many array accesses went through a jump table of their own
    /// (STORAGE.md §5.9).
    pub split: usize,
    /// How many of their tables have arms that end with a branch.
    pub branched: usize,
    /// Whether elements are reused on other laps and ways (OPTIMIZE.md O26).
    pub carried: bool,
    /// What lowering found that the user should know (MINDUSTRY.md §6).
    pub notes: Vec<String>,
    /// Set by storage selection. From then on no `elem` is left, and data
    /// moves only through `load`, `store`, `copy_array` and layouts shared
    /// between arrays: a call's array arguments and results are shapes.
    pub storage: Option<StorageInfo>,
}

impl Program {
    /// A program that is only its entry point.
    pub fn new(main: Function) -> Program {
        Program {
            functions: IndexMap::new(),
            main,
            arrays: Arrays::default(),
            enums: FxHashMap::default(),
            stack: None,
            links: Vec::new(),
            notes: Vec::new(),
            inlined: IndexMap::new(),
            allocation: None,
            helper: false,
            transfers: FxHashSet::default(),
            split: 0,
            branched: 0,
            carried: false,
            storage: None,
        }
    }

    /// Every function, `main` last.
    pub fn each_function(&self) -> impl DoubleEndedIterator<Item = &Function> {
        self.functions.values().chain([&self.main])
    }

    pub fn each_function_mut(&mut self) -> impl DoubleEndedIterator<Item = &mut Function> {
        self.functions.values_mut().chain([&mut self.main])
    }

    /// Function number `n`, `main` being the one past the last.
    pub fn nth_function_mut(&mut self, n: usize) -> &mut Function {
        match self.functions.get_index_mut(n) {
            Some((_, f)) => f,
            None => &mut self.main,
        }
    }
}
