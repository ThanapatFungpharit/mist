//! Element accesses, once every array has a place (STORAGE.md M3).

mod elements;
mod emitter;
mod packed;

use rustc_hash::FxHashMap;

use self::elements::{Selected, rewrite_elem, text_elem};
use self::emitter::Emitter;
use self::packed::Packing;
use crate::analysis::dominators::Dominators;
use crate::content::Content;
use crate::intern::Name;
use crate::ir::*;
use crate::mlog::{Cmp, OpKind};
use crate::semantics::catalog::CONTENT_SENSOR;

/// What rewriting an access may ask of the program.
struct Context<'a> {
    arrays: &'a Arrays,
    content: &'a Content,
    /// Whether a constant string may give the content index of an element, which
    /// checks the bounds too (STORAGE.md §5.3).
    has_text: bool,
}

/// Turns each `elem` into `check`s and the place of the element, and each access
/// to a packed array into word accesses.
pub(super) fn rewrite(program: &mut Program) {
    let info = program.storage.as_ref().expect("storage is selected");
    let context = Context {
        arrays: &program.arrays,
        content: &info.content,
        has_text: true,
    };
    for f in program.functions.values_mut().chain([&mut program.main]) {
        // Dominators first: a packed element reference is defined before any
        // block that uses it (GVN and LICM can move it to another).
        let mut packing = Packing::new(f, context.arrays);
        let mut texts = FxHashMap::default();
        for b in Dominators::new(f).rpo {
            rewrite_block(f, b, &context, &mut packing, &mut texts);
        }
    }
}

/// `texts`: the value of each element selected from a constant string.
fn rewrite_block(
    f: &mut Function,
    b: BlockId,
    context: &Context,
    packing: &mut Packing,
    texts: &mut FxHashMap<ValueId, Operand>,
) {
    let instrs = std::mem::take(&mut f[b].instrs);
    let mut whole = packing.whole_words(&instrs);
    let mut em = Emitter::new(f);
    for (n, i) in instrs.into_iter().enumerate() {
        if let Some(word) = whole.remove(&n) {
            packing.store_word(&i, word, &mut em);
            continue;
        }
        match i {
            Instr::Elem {
                dest,
                array,
                indices,
                checked,
                ..
            } => {
                let array_id = array;
                let array = &context.arrays[array];
                if is_always_out_of_range(&indices, &array.dims) {
                    em.checks(&indices, &array.dims);
                    em.stop(b);
                    return;
                }
                let e = Selected {
                    dest,
                    id: array_id,
                    array,
                    indices: &indices,
                    checked,
                };
                match &array.layout {
                    Some(Layout::Packed { .. }) => packing.select(&e, context, &mut em),
                    Some(Layout::Text(text)) => {
                        let value = text_elem(&e, text, &mut em);
                        texts.insert(dest, value);
                    }
                    layout => rewrite_elem(&e, layout.as_ref(), context, &mut em),
                }
            }
            Instr::Load { dest, elem } => {
                if let Some(value) = texts.get(&elem) {
                    em.out.push(Instr::Copy { dest, src: *value });
                } else if !packing.load(dest, elem, &mut em) {
                    em.out.push(Instr::Load { dest, elem });
                }
            }
            Instr::Store { elem, value } => {
                // A constant string holds what is stored already.
                if !texts.contains_key(&elem) && !packing.store(elem, value, &mut em) {
                    em.out.push(Instr::Store { elem, value });
                }
            }
            Instr::CopyArray {
                dest,
                ref dest_indices,
                src,
                ref src_indices,
                is_unsafe,
            } => {
                let sides = [(dest, dest_indices), (src, src_indices)];
                let stops = (sides.iter())
                    .any(|(a, indices)| is_always_out_of_range(indices, &context.arrays[*a].dims));
                if stops || !is_unsafe {
                    for (a, indices) in sides {
                        em.checks(indices, &context.arrays[a].dims);
                    }
                }
                if stops {
                    em.stop(b);
                    return;
                }
                em.out.push(i);
            }
            i => em.out.push(i),
        }
    }
    let out = em.out;
    f[b].instrs = out;
}

/// Whether a constant index is out of range, so the `check` before the access
/// always stops the program. Inlining can make such an index constant (CALLS.md
/// C2); the checker rejects one in the source.
fn is_always_out_of_range(indices: &[Operand], dims: &[u64]) -> bool {
    indices.iter().zip(dims).any(|(x, size)| match x {
        Operand::Const(Const::Number(n)) => !(0..i128::from(*size)).contains(&n.trunc()),
        _ => false,
    })
}

/// Names an element that content selects by that content itself, where the category that
/// the array is keyed in is the content's own: `lookup item (sensor x @id)` is `x`
/// (STORAGE.md §5.3). Returns whether anything changed.
pub(super) fn name_directly(program: &mut Program) -> bool {
    let mut changed = false;
    for f in program.functions.values_mut().chain([&mut program.main]) {
        let ids = sensed_ids(f);
        let mut content: FxHashMap<ValueId, Operand> = FxHashMap::default();
        for i in f.instrs() {
            if let Instr::Mindustry {
                dests, name, args, ..
            } = i
                && *name == "lookup"
                && let ([d], [Operand::Const(Const::Str(category)), Operand::Value(x)]) =
                    (&dests[..], &args[..])
                && let Some((x, own)) = ids.get(x)
                && own == category
            {
                content.insert(*d, *x);
            }
        }
        if content.is_empty() {
            continue;
        }
        for k in 0..f.order.len() {
            let b = f.order[k];
            for i in &mut f[b].instrs {
                if let Instr::Mindustry { name, args, .. } = i
                    && *name == "sensor"
                    && let Some(x) = args[0].value().and_then(|v| content.get(&v))
                {
                    args[0] = *x;
                    changed = true;
                }
            }
        }
    }
    changed
}

/// Each value that is the id of an item or a liquid, with that and its category. Those
/// have an id of their own each; blocks and unit types that `lookup` doesn't know have
/// that of the first (MINDUSTRY.md §5.3).
pub(super) fn sensed_ids(f: &Function) -> FxHashMap<ValueId, (Operand, Name)> {
    let mut ids = FxHashMap::default();
    for i in f.instrs() {
        if let Instr::Mindustry {
            dests, name, args, ..
        } = i
            && *name == CONTENT_SENSOR
            && let ([d], [Operand::Value(x), Operand::Symbol(property, _)]) =
                (&dests[..], &args[..])
            && *property == "id"
        {
            let category = match f[*x].ty {
                Scalar::Item => "item",
                Scalar::Liquid => "liquid",
                _ => continue,
            };
            ids.insert(*d, ((*x).into(), Name::new(category)));
        }
    }
    ids
}

/// Compares the `lookup` index of content, not the content, with a constant: the
/// `lookup` then goes if nothing else needs it, and a `match` is one on a small
/// integer (CODEGEN.md G4). Only where the index is proven in range: past it,
/// `lookup` gives `null`. Returns whether anything changed.
pub(super) fn compare_indices(program: &mut Program) -> bool {
    let info = program.storage.as_ref().expect("storage is selected");
    let mut changed = false;
    for f in program.functions.values_mut().chain([&mut program.main]) {
        changed |= compare_indices_in(f, &info.content);
    }
    changed
}

fn compare_indices_in(f: &mut Function, content: &Content) -> bool {
    // For each value a `lookup` gives, the category's names and the index.
    let mut index: FxHashMap<ValueId, (&[Name], Scalar, Operand)> = FxHashMap::default();
    for i in f.instrs() {
        if let Instr::Mindustry {
            dests, name, args, ..
        } = i
            && *name == "lookup"
            && let ([d], [Operand::Const(Const::Str(category)), Operand::Value(x)]) =
                (&dests[..], &args[..])
            && let Some(names) = content.get(category)
            && (f[*x].range).is_some_and(|r| r.integer && 0.0 <= r.lo && r.hi < names.len() as f64)
        {
            index.insert(*d, (names, f[*d].ty, (*x).into()));
        }
    }
    if index.is_empty() {
        return false;
    }
    // The index of content `v` and that of the constant `c`.
    let compared = |v: Operand, c: Operand| {
        let (names, ty, x) = index.get(&v.value()?)?;
        let Operand::Symbol(name, symbol_ty) = c else {
            return None;
        };
        let k = names.iter().position(|n| *n == name)?;
        (symbol_ty == *ty).then(|| (*x, Operand::number(k as u64)))
    };
    let either = |a, b| compared(a, b).or_else(|| compared(b, a));
    let mut changed = false;
    for k in 0..f.order.len() {
        let b = f.order[k];
        let block = &mut f[b];
        for i in &mut block.instrs {
            if let Instr::Op {
                kind: OpKind::Equal | OpKind::NotEqual,
                args,
                ..
            } = i
                && let Some((x, c)) = either(args[0], args[1])
            {
                *args = vec![x, c];
                changed = true;
            }
        }
        if let Terminator::Branch {
            cmp: Cmp::Equal | Cmp::NotEqual,
            left,
            right,
            ..
        } = &mut block.terminator
            && let Some((x, c)) = either(*left, *right)
        {
            (*left, *right) = (x, c);
            changed = true;
        }
    }
    changed
}
