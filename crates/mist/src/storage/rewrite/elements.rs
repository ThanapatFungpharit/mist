//! The place of one element, by the layout of its array (STORAGE.md §5).

use super::Context;
use super::emitter::Emitter;
use crate::intern::Name;
use crate::ir::*;
use crate::mlog::OpKind;
use crate::storage::choice::CONTENT;
use crate::storage::cost::is_adjusted;

/// An `elem`: `dest` refers to the element of `array` at `indices`.
pub(super) struct Selected<'a> {
    pub dest: ValueId,
    pub id: ArrayId,
    pub array: &'a Array,
    pub indices: &'a [Operand],
    pub checked: bool,
}

/// Whether to find the content of `e`, an element of a keyed array off base 0,
/// with one `read` of a string of its indices (§5.3). The read truncates the
/// index, and past either end it gives `null`, which checks both bounds in one
/// jump (§5.8): so it saves a step over an `add` of the base unless the index is
/// an integer proven in bounds. The `add` may then fold with the index's own
/// arithmetic.
fn reads_base(e: &Selected, f: &Function) -> bool {
    match e.indices {
        [Operand::Value(x)] => e.checked || f[*x].range.is_none_or(|r| !r.integer),
        _ => false,
    }
}

/// Element `e` of a keyed array, named after the content that has the run-time
/// index `content` in its category.
fn keyed_elem(e: &Selected, category: Name, content: Operand, em: &mut Emitter) {
    let found = lookup(category, content, em);
    let name = em.value(Scalar::Str, "key", None);
    em.out.push(Instr::Mindustry {
        dests: vec![name],
        name: Name::new("sensor"),
        args: vec![
            found.into(),
            Operand::Symbol(Name::new("name"), Scalar::Str),
        ],
        effect: Effect::Pure,
    });
    em.out.push(key(e, name.into()));
}

/// The content of `category` with run-time index `index`.
fn lookup(category: Name, index: Operand, em: &mut Emitter) -> ValueId {
    let (_, ty) = CONTENT.iter().find(|(c, _)| category == *c).expect("one");
    let found = em.value(*ty, "content", None);
    em.out.push(Instr::Mindustry {
        dests: vec![found],
        name: Name::new("lookup"),
        args: vec![Const::Str(category).into(), index],
        effect: Effect::Pure,
    });
    found
}

fn key(e: &Selected, name: Operand) -> Instr {
    Instr::Key {
        dest: e.dest,
        name,
        array: Some(e.id),
    }
}

fn address(e: &Selected, block: MemoryBlock, offset: Operand) -> Instr {
    Instr::Address {
        dest: e.dest,
        block,
        offset,
        array: Some(e.id),
    }
}

/// A constant index, which is in range.
fn constant(x: Operand) -> Option<u64> {
    match x {
        Operand::Const(Const::Number(n)) => u64::try_from(n.trunc()).ok(),
        _ => None,
    }
}

pub(super) fn rewrite_elem(
    e: &Selected,
    layout: Option<&Layout>,
    context: &Context,
    em: &mut Emitter,
) {
    let dims = &e.array.dims;
    if e.checked {
        em.checks(e.indices, dims);
    }
    let Some(layout) = layout else {
        return; // an array without storage: nothing reads or writes it
    };
    match layout {
        Layout::Scalar(_) => {
            let index = em.linear(e.indices, dims, false);
            em.out.push(Instr::Slot {
                dest: e.dest,
                array: e.id,
                index: constant(index).expect("a constant index"),
            });
        }
        Layout::Memory { block, base } => {
            let index = em.linear(e.indices, dims, *base == 0);
            let offset = em.plus(index, *base);
            em.out.push(address(e, MemoryBlock::Named(*block), offset));
        }
        Layout::Spanned(spanned) => {
            let index = em.linear(e.indices, dims, true);
            spanned_elem(e, spanned, index, em);
        }
        Layout::Table(table) => {
            let index = em.linear(e.indices, dims, true);
            if let Some(k) = constant(index) {
                let name = table.element(k as i64, context.content);
                let name = Const::Str(name.expect("an element in range"));
                em.out.push(key(e, name.into()));
                return;
            }
            // and -2 truncates; select and the hybrid's jump compare the index
            // itself, which agrees with truncating it from -1 up.
            let held = em.value(Scalar::Str, "key", None);
            em.out.push(Instr::TableName {
                dest: held,
                index,
                layout: *table,
            });
            em.out.push(key(e, held.into()));
        }
        Layout::Keyed { category, base } => {
            if *base > 0 && context.has_text && reads_base(e, em.f) {
                let last = base + e.array.size() - 1;
                // In range once the checks have passed.
                let range = Range::integers(*base as f64, last as f64);
                let content = em.value(Scalar::Number, "content", Some(range));
                em.out.push(Instr::TextRead {
                    dest: content,
                    codes: (*base..=last).map(|c| c as u16).collect(),
                    index: e.indices[0],
                });
                keyed_elem(e, *category, content.into(), em);
                return;
            }
            let index = em.linear(e.indices, dims, *base == 0);
            let content = em.plus(index, *base);
            if let Some(k) = constant(content) {
                let name = context.content[category][k as usize];
                em.out.push(key(e, Const::Str(name).into()));
                return;
            }
            keyed_elem(e, *category, content, em);
        }
        Layout::Packed { .. } | Layout::Text(_) => unreachable!("rewritten with its accesses"),
    }
}

fn spanned_elem(e: &Selected, spanned: &Spanned, index: Operand, em: &mut Emitter) {
    let capacity = spanned.capacity;
    if let Some(k) = constant(index) {
        let block = spanned.blocks[(k / capacity) as usize];
        let offset = Operand::number(k % capacity);
        em.out.push(address(e, MemoryBlock::Named(block), offset));
        return;
    }
    // shr and and cast to a long, truncating as read and write would.
    let shift = Operand::number(capacity.ilog2());
    let part = em.compute(OpKind::Shr, &[index, shift], "part");
    let held = em.value(Scalar::Building, "bank", None);
    em.out.push(Instr::Bank {
        dest: held,
        part: part.into(),
        layout: spanned.clone(),
    });
    let mask = Operand::number(capacity - 1);
    let offset = em.compute(OpKind::BitAnd, &[index, mask], "offset");
    em.out
        .push(address(e, MemoryBlock::Held(held), offset.into()));
}

/// The value of element `e` of an array in a constant string (§5.8), read where
/// the element is selected: it never changes.
pub(super) fn text_elem(e: &Selected, text: &Text, em: &mut Emitter) -> Operand {
    if e.checked {
        em.checks(e.indices, &e.array.dims);
    }
    let index = em.linear(e.indices, &e.array.dims, true);
    let ty = e.array.element;
    let is_adjusted = is_adjusted(text);
    let raw_ty = if is_adjusted { Scalar::Number } else { ty };
    // In range once the checks have passed.
    let bounds = (text.codes.iter().min()).zip(text.codes.iter().max());
    let range = bounds.map(|(lo, hi)| Range::integers((*lo).into(), (*hi).into()));
    let raw = em.value(raw_ty, "char", range.filter(|_| raw_ty == Scalar::Number));
    em.out.push(Instr::TextRead {
        dest: raw,
        codes: text.codes.clone(),
        index,
    });
    if let Some(category) = text.category {
        return lookup(category, raw.into(), em).into();
    }
    if !is_adjusted {
        return raw.into();
    }
    let (kind, by) = if text.offset == 0 {
        (OpKind::Div, text.divisor)
    } else {
        (OpKind::Sub, text.offset)
    };
    em.compute(kind, &[raw.into(), Operand::number(by)], "")
        .into()
}
