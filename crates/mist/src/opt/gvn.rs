//! Global value numbering (OPTIMIZE.md §3) and dynamic-key reuse (§4.3).
//!
//! A pure operation computed again where an identical one dominates it is
//! replaced by the first one's result. This covers:
//!
//! - `op`, with the operands of commutative operators in a fixed order;
//! - `pure` Mindustry operations;
//! - `elem`: two selections of the same array with the same indices name the
//!   same element (I4), so the element is selected, and later its key or
//!   address computed, once. The first `elem` dominates the second, so its
//!   bounds check (IR.md §4.2) still runs before either access.
//!
//! A bounds `check` (STORAGE.md M3) is dropped where a check of the same index
//! against the same or a smaller size dominates it: that one already stopped
//! the program unless this one passes.
//!
//! Loads, `reads` operations and calls are never merged: what they read may
//! change in between. Load and store elimination (`lse`) handles loads.
//!
//! The merged value keeps the range of the first definition. The second one's
//! range may rely on branch conditions that only hold where it was computed.

use std::hash::Hash;

use rustc_hash::FxHashMap;

use super::Context;
use crate::analysis::dominators::Dominators;
use crate::intern::Name;
use crate::ir::*;
use crate::mlog::OpKind;

/// What makes two instructions compute the same values.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Key {
    Op(OpKind, Vec<Operand>),
    Elem(ArrayId, Vec<Operand>),
    /// An access in an `unsafe` block (SEMANTICS.md S20).
    UnsafeElem(ArrayId, Vec<Operand>),
    Slot(ArrayId, u64),
    Address(MemoryBlock, Operand),
    Bank(Spanned, Operand),
    TableName(Table, Operand),
    Text(Vec<u16>, Operand, Scalar),
    Name(Operand),
    Mindustry(Name, Vec<Operand>, usize),
}

pub fn is_commutative(kind: OpKind) -> bool {
    use OpKind::*;
    matches!(
        kind,
        Add | Mul | Equal | NotEqual | BitAnd | BitOr | BitXor | And | Or
    )
}

/// The operands in an order that doesn't depend on how they were written.
fn sorted(args: &[Operand]) -> Vec<Operand> {
    let mut args = args.to_vec();
    if let [a, b] = &mut args[..] {
        let is_after = match (&*a, &*b) {
            (Operand::Value(a), Operand::Value(b)) => a > b,
            (Operand::Value(_), _) => false,
            (_, Operand::Value(_)) => true,
            // Two constants, which don't fold: any fixed order.
            (a, b) => format!("{a:?}") > format!("{b:?}"),
        };
        if is_after {
            std::mem::swap(a, b);
        }
    }
    args
}

/// The key of an instruction that can be merged.
fn key(f: &Function, i: &Instr) -> Option<Key> {
    let key = match i {
        Instr::Op { kind, args, .. } if is_commutative(*kind) => Key::Op(*kind, sorted(args)),
        Instr::Op { kind, args, .. } => Key::Op(*kind, args.clone()),
        Instr::Elem { array, indices, .. } => Key::Elem(*array, indices.clone()),
        Instr::Slot { array, index, .. } => Key::Slot(*array, *index),
        Instr::Address { block, offset, .. } => Key::Address(*block, *offset),
        Instr::Bank { part, layout, .. } => Key::Bank(layout.clone(), *part),
        Instr::TableName { index, layout, .. } => Key::TableName(*layout, *index),
        Instr::TextRead { dest, codes, index } => Key::Text(codes.clone(), *index, f[*dest].ty),
        Instr::Key { name, .. } => Key::Name(*name),
        Instr::Mindustry {
            dests,
            name,
            args,
            effect: Effect::Pure,
        } => Key::Mindustry(*name, args.clone(), dests.len()),
        _ => return None,
    };
    let mut is_defined = true;
    i.for_each_use(|x| is_defined &= !matches!(x, Operand::Undef(_)));
    is_defined.then_some(key)
}

/// What was found on the way down the dominator tree, for a walk of it in
/// preorder: once the walk leaves a block's subtree, it doesn't come back.
struct Scoped<K, V>(FxHashMap<K, Vec<(BlockId, V)>>);

impl<K: Hash + Eq, V: Clone> Scoped<K, V> {
    fn new() -> Self {
        Scoped(FxHashMap::default())
    }

    /// The last found in the blocks that dominate `b`, itself first.
    fn get(&mut self, key: &K, b: BlockId, dom: &Dominators) -> Option<V> {
        let found = self.0.get_mut(key)?;
        while found.last().is_some_and(|(a, _)| !dom.dominates(*a, b)) {
            found.pop();
        }
        found.last().map(|(_, v)| v.clone())
    }

    fn insert(&mut self, key: K, b: BlockId, value: V) {
        self.0.entry(key).or_default().push((b, value));
    }
}

/// Merges pure operations with a dominating twin.
pub fn gvn(f: &mut Function, _: &Context) -> bool {
    let dom = Dominators::new(f);
    // The results of each operation, and the size each index was checked
    // against.
    let mut available: Scoped<Key, Vec<ValueId>> = Scoped::new();
    let mut checked: Scoped<Operand, u64> = Scoped::new();
    let mut sub = Substitution::default();
    let mut removed = false;
    for b in dom.preorder() {
        let mut instrs = std::mem::take(&mut f[b].instrs);
        instrs.retain_mut(|i| {
            if !sub.is_empty() {
                i.map_uses(|x| replaced(&sub, x));
            }
            if let Instr::Check { index, size, .. } = i {
                if matches!(index, Operand::Undef(_)) {
                    return true;
                }
                if checked
                    .get(index, b, &dom)
                    .is_some_and(|first| first <= *size)
                {
                    removed = true;
                    return false;
                }
                checked.insert(*index, b, *size);
                return true;
            }
            let Some(mut key) = key(f, i) else {
                return true;
            };
            let mut first = available.get(&key, b, &dom);
            if first.is_none()
                && let Instr::Elem {
                    array,
                    indices,
                    is_unsafe: true,
                    ..
                } = i
            {
                // One `unsafe` access may stand for another, or a checked one
                // for it, but none for a checked one, which keeps its check
                // (SEMANTICS.md S20).
                key = Key::UnsafeElem(*array, indices.clone());
                first = available.get(&key, b, &dom);
            }
            let Some(first) = first else {
                available.insert(key, b, i.defs().collect());
                return true;
            };
            sub.extend(i.defs().zip(first).map(|(old, new)| (old, new.into())));
            false
        });
        f[b].instrs = instrs;
    }
    f.substitute(&sub);
    !sub.is_empty() || removed
}
