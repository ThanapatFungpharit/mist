//! Packed arrays: each access becomes word accesses (STORAGE.md §5.5).

use rustc_hash::FxHashMap;

use super::elements::{Selected, rewrite_elem};
use super::emitter::Emitter;
use super::{Context, is_always_out_of_range};
use crate::ir::*;
use crate::mlog::OpKind;

/// An element at a constant index in range: its array, that array's words, and
/// the row-major index.
#[derive(Clone, Copy)]
struct Bit {
    words: ArrayId,
    per_word: u64,
    size: u64,
    index: u64,
}

impl Bit {
    /// The word that holds it.
    fn word(self) -> (ArrayId, u64) {
        (self.words, self.index / self.per_word)
    }

    /// How many elements that word holds.
    fn count(self) -> u64 {
        let first = self.index / self.per_word * self.per_word;
        self.per_word.min(self.size - first)
    }
}

/// The packed elements of a function.
pub(super) struct Packing {
    /// For each element reference, its word's reference and the element's bit.
    refs: FxHashMap<ValueId, (ValueId, Operand)>,
    /// The references at constant indices in range.
    constant: FxHashMap<ValueId, Bit>,
}

impl Packing {
    pub fn new(f: &Function, arrays: &Arrays) -> Packing {
        let mut constant = FxHashMap::default();
        for i in f.instrs() {
            let Instr::Elem {
                dest,
                array,
                indices,
                ..
            } = i
            else {
                continue;
            };
            let a = &arrays[*array];
            let Some(Layout::Packed {
                words, per_word, ..
            }) = a.layout
            else {
                continue;
            };
            if is_always_out_of_range(indices, &a.dims) {
                continue;
            }
            let index = indices.iter().zip(&a.dims).try_fold(0, |flat, (x, size)| {
                let Operand::Const(Const::Number(n)) = x else {
                    return None;
                };
                Some(flat * size + n.trunc() as u64)
            });
            if let Some(index) = index {
                let size = a.size();
                let bit = Bit {
                    words,
                    per_word,
                    size,
                    index,
                };
                constant.insert(*dest, bit);
            }
        }
        Packing {
            refs: FxHashMap::default(),
            constant,
        }
    }

    /// The stores of `instrs`, by number, that go together in runs of constant
    /// stores to constant elements, as array initializations are lowered. A
    /// store may go through a reference made earlier, or in a block that
    /// dominates this one, as when GVN shares it with a later store; nothing in
    /// the run reads a word.
    ///
    /// For each store that is the last of its run to a word every element of
    /// which the run's stores set, together, that word's value, the later store
    /// to an element winning. The run's other stores of those words have none:
    /// they are left out.
    pub fn whole_words(&self, instrs: &[Instr]) -> FxHashMap<usize, Option<u64>> {
        let mut found = FxHashMap::default();
        if self.constant.is_empty() {
            return found;
        }
        let mut run: Vec<(usize, Bit, bool)> = Vec::new();
        for (n, i) in instrs.iter().enumerate() {
            match i {
                Instr::Elem { dest, .. } if self.constant.contains_key(dest) => {}
                Instr::Store {
                    elem,
                    value: Operand::Const(value),
                } if self.constant.contains_key(elem) => {
                    let is_set = *value == Const::Bool(true);
                    run.push((n, self.constant[elem], is_set));
                }
                _ => join_run(&std::mem::take(&mut run), &mut found),
            }
        }
        join_run(&run, &mut found);
        found
    }

    /// Writes what is left of store `i`, one of the `whole_words`.
    pub fn store_word(&self, i: &Instr, word: Option<u64>, em: &mut Emitter) {
        let Instr::Store { elem, .. } = i else {
            unreachable!("a store of a whole word");
        };
        if let Some(word) = word {
            em.out.push(Instr::Store {
                elem: self.refs[elem].0,
                value: Operand::number(word),
            });
        }
    }

    pub fn select(&mut self, e: &Selected, context: &Context, em: &mut Emitter) {
        let Some(Layout::Packed {
            words, per_word, ..
        }) = e.array.layout
        else {
            unreachable!("a packed array");
        };
        if e.checked {
            em.checks(e.indices, &e.array.dims);
        }
        let index = match e.indices {
            // Not negative: `idiv` and `mod`, then the shifts, which take the
            // bit as an integer, agree with truncating it first. Between -1 and
            // 0, `idiv` would give word -1: there it is truncated.
            [Operand::Value(x)] if em.f[*x].range.is_some_and(|r| r.lo >= 0.0) => e.indices[0],
            _ => em.linear(e.indices, &e.array.dims, false),
        };
        let (word, bit) = match index {
            Operand::Const(Const::Number(n)) => {
                let (n, p) = (n.trunc(), i128::from(per_word));
                (Operand::number(n / p), Operand::number(n % p))
            }
            _ => {
                let p = Operand::number(per_word);
                let word = em.compute(OpKind::IDiv, &[index, p], "word");
                let bit = em.compute(OpKind::Mod, &[index, p], "bit");
                (word.into(), bit.into())
            }
        };
        let dest = em.value(Scalar::ElemRef, "", None);
        let array = &context.arrays[words];
        let e_word = Selected {
            dest,
            id: words,
            array,
            indices: &[word],
            checked: false,
        };
        // A string would need the index proven in bounds, or a check of its
        // own.
        let context = Context {
            has_text: false,
            ..*context
        };
        rewrite_elem(&e_word, array.layout.as_ref(), &context, em);
        self.refs.insert(e.dest, (dest, bit));
    }

    /// Loads a packed element. Returns whether `elem` refers to one.
    pub fn load(&self, dest: ValueId, elem: ValueId, em: &mut Emitter) -> bool {
        let Some((word, bit)) = self.refs.get(&elem) else {
            return false;
        };
        let mut x = load_word(*word, em);
        if *bit != Operand::number(0) {
            x = em.compute(OpKind::Shr, &[x, *bit], "").into();
        }
        // 1 or 0, which is the bool itself (CODEGEN.md G2).
        em.compute_into(dest, OpKind::BitAnd, &[x, Operand::number(1)]);
        true
    }

    /// Stores a packed element. Returns whether `elem` refers to one.
    pub fn store(&self, elem: ValueId, value: Operand, em: &mut Emitter) -> bool {
        let Some((word_ref, bit)) = self.refs.get(&elem) else {
            return false;
        };
        let word = load_word(*word_ref, em);
        let mask = match bit {
            Operand::Const(Const::Number(n)) => Operand::number(1_u64 << n.trunc()),
            _ => em
                .compute(OpKind::Shl, &[Operand::number(1), *bit], "mask")
                .into(),
        };
        let new = if value == Const::Bool(true).into() {
            em.compute(OpKind::BitOr, &[word, mask], "")
        } else {
            let others = em.compute(OpKind::BitNot, &[mask], "").into();
            let cleared = em.compute(OpKind::BitAnd, &[word, others], "");
            if matches!(value, Operand::Const(_)) {
                cleared
            } else {
                // true is 1, false 0: shift it into place.
                let number = em.compute(OpKind::Shl, &[value, *bit], "bit");
                em.compute(OpKind::BitOr, &[cleared.into(), number.into()], "")
            }
        };
        em.out.push(Instr::Store {
            elem: *word_ref,
            value: new.into(),
        });
        true
    }
}

fn load_word(elem: ValueId, em: &mut Emitter) -> Operand {
    let dest = em.value(Scalar::Number, "word", None);
    em.out.push(Instr::Load { dest, elem });
    dest.into()
}

/// Joins the stores of a run that together set every element of a word.
fn join_run(run: &[(usize, Bit, bool)], found: &mut FxHashMap<usize, Option<u64>>) {
    // Each word's last store, the elements set, and their values.
    let mut words: FxHashMap<(ArrayId, u64), (usize, u64, u64)> = FxHashMap::default();
    for (n, bit, is_set) in run {
        let (last, known, value) = words.entry(bit.word()).or_default();
        let mask = 1 << (bit.index % bit.per_word);
        *last = *n;
        *known |= mask;
        *value = if *is_set {
            *value | mask
        } else {
            *value & !mask
        };
    }
    for (n, bit, _) in run {
        let (last, known, value) = words[&bit.word()];
        if u64::from(known.count_ones()) == bit.count() {
            found.insert(*n, (last == *n).then_some(value));
        }
    }
}
