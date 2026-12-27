//! The elements a function accesses, and how it uses its arrays.

use indexmap::{IndexMap, IndexSet};
use rustc_hash::{FxBuildHasher, FxHashMap};

use crate::analysis::fold::number_of;
use crate::bits::BitSet;
use crate::ir::*;

/// An index as it selects: a constant one is truncated.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Index {
    Value(ValueId),
    Constant(i64),
}

impl Index {
    pub fn of(x: Operand) -> Option<Index> {
        match x {
            Operand::Value(v) => Some(Index::Value(v)),
            _ => number_of(x)
                .filter(|n| n.is_finite())
                .map(|n| Index::Constant(n as i64)),
        }
    }

    /// The truncated values it may take, if known.
    fn bounds(self, f: &Function) -> Option<(f64, f64)> {
        match self {
            Index::Constant(n) => Some((n as f64, n as f64)),
            Index::Value(v) => f[v].range.map(|r| (r.lo.trunc(), r.hi.trunc())),
        }
    }

    /// Whether two indices are certainly different after truncation.
    fn differs(self, other: Index, f: &Function) -> bool {
        match (self, other) {
            (Index::Constant(a), Index::Constant(b)) => a != b,
            _ if self == other => false,
            _ => (self.bounds(f).zip(other.bounds(f))).is_some_and(|(a, b)| a.1 < b.0 || b.1 < a.0),
        }
    }
}

/// What names an element.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub array: ArrayId,
    pub indices: Vec<Index>,
}

/// The elements that a function's `elem` instructions select, numbered.
pub struct Elements {
    keys: IndexSet<Key, FxBuildHasher>,
    /// The element that each reference names, if known.
    of_reference: FxHashMap<ValueId, usize>,
    /// For each element at a run-time index, those that may be the same one, itself
    /// included. Two at constant indices alias only if they are one.
    aliases: IndexMap<usize, BitSet, FxBuildHasher>,
    of_array: FxHashMap<ArrayId, BitSet>,
}

impl Elements {
    pub fn new(f: &Function) -> Elements {
        let mut keys = IndexSet::<Key, FxBuildHasher>::default();
        let mut of_reference = FxHashMap::default();
        let mut of_array: FxHashMap<ArrayId, BitSet> = FxHashMap::default();
        for i in f.instrs() {
            if let Instr::Elem {
                dest,
                array,
                indices,
                ..
            } = i
                && let Some(indices) = indices.iter().map(|x| Index::of(*x)).collect()
            {
                let array = *array;
                let (k, _) = keys.insert_full(Key { array, indices });
                of_reference.insert(*dest, k);
                of_array.entry(array).or_default().insert(k);
            }
        }
        // Most have constant indices, in an unrolled loop or a large array: a set for each
        // would take memory for the square of their number.
        let of_key = |(k, key): (usize, &Key)| {
            let others = of_array[&key.array].iter();
            (k, others.filter(|&n| key.may_alias(&keys[n], f)).collect())
        };
        let varying = keys
            .iter()
            .enumerate()
            .filter(|(_, key)| !key.is_constant());
        let aliases = varying.map(of_key).collect();
        Elements {
            keys,
            of_reference,
            aliases,
            of_array,
        }
    }

    /// How many there are.
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// The element that the reference `e` names, or `None` if unknown.
    pub fn named_by(&self, e: ValueId) -> Option<usize> {
        self.of_reference.get(&e).copied()
    }

    pub fn array(&self, k: usize) -> ArrayId {
        self.keys[k].array
    }

    pub fn key(&self, k: usize) -> &Key {
        &self.keys[k]
    }

    /// The elements that may be the same as `k`, itself included.
    pub fn aliases(&self, k: usize) -> impl Iterator<Item = usize> + '_ {
        let own = self.aliases.get(&k);
        // One at a constant index is itself, or any other whose set has it.
        let itself = own.is_none().then_some(k);
        let others = self
            .aliases
            .iter()
            .filter(move |(_, set)| own.is_none() && set.contains(k));
        let others = others.map(|(&other, _)| other);
        own.into_iter()
            .flat_map(BitSet::iter)
            .chain(itself)
            .chain(others)
    }

    /// The elements of an array.
    pub fn of(&self, a: ArrayId) -> Option<&BitSet> {
        self.of_array.get(&a)
    }
}

impl Key {
    pub fn is_constant(&self) -> bool {
        self.indices.iter().all(|x| matches!(x, Index::Constant(_)))
    }

    /// Whether two elements of one array may be the same.
    fn may_alias(&self, other: &Key, f: &Function) -> bool {
        !(self.indices.iter().zip(&other.indices)).any(|(a, b)| a.differs(*b, f))
    }
}

/// How a function uses its arrays, apart from storing into them.
pub struct Usage {
    /// The array of each element reference.
    pub array_of: FxHashMap<ValueId, ArrayId>,
    /// The arrays that a `load` reads.
    pub loaded: BitSet,
    /// The arrays read in another way: parameters, copied from, passed,
    /// returned, or with an element reference used otherwise.
    pub escaping: BitSet,
}

impl Usage {
    pub fn of(f: &Function) -> Usage {
        let array_of: FxHashMap<ValueId, ArrayId> = (f.instrs())
            .filter_map(|i| match i {
                Instr::Elem { dest, array, .. } => Some((*dest, *array)),
                _ => None,
            })
            .collect();
        let mut loaded = BitSet::new();
        let mut escaping: BitSet = array_params(f).map(ArrayId::index).collect();
        let refer = |x: Operand| x.value().and_then(|v| array_of.get(&v)).map(|a| a.index());
        for (_, block) in f.each_block() {
            for i in &block.instrs {
                match i {
                    Instr::Load { elem, .. } => loaded.extend(refer((*elem).into())),
                    Instr::Store { value, .. } => escaping.extend(refer(*value)),
                    _ => i.for_each_use(|x| escaping.extend(refer(x))),
                }
                match i {
                    Instr::CopyArray { src, .. } => {
                        escaping.insert(src.index());
                    }
                    Instr::Call { args, .. } => escaping.extend(whole_arrays(args)),
                    _ => {}
                }
            }
            block.terminator.for_each_use(|x| escaping.extend(refer(x)));
            if let Terminator::Return(values) = &block.terminator {
                escaping.extend(whole_arrays(values));
            }
        }
        Usage {
            array_of,
            loaded,
            escaping,
        }
    }
}

pub fn array_params(f: &Function) -> impl Iterator<Item = ArrayId> + '_ {
    f.params.iter().filter_map(|p| match p {
        Dest::Array(a) => Some(*a),
        Dest::Value(_) => None,
    })
}

/// The numbers of the arrays among some arguments.
pub fn whole_arrays(args: &[Arg]) -> impl Iterator<Item = usize> + '_ {
    args.iter().filter_map(|a| match a {
        Arg::Array(a) => Some(a.index()),
        Arg::Scalar(_) => None,
    })
}
