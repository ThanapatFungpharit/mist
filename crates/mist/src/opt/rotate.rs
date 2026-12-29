//! Copying a loop's test to each way back to it (OPTIMIZE.md O26).

use rustc_hash::FxHashMap;

use crate::analysis::dominators::{Dominators, Loop};
use crate::ir::*;

/// The most instructions a copied block has besides its test, and the most copies of it.
const MAX_INSTRS: usize = 4;
const MAX_COPIES: usize = 8;

/// Copies the header of `l` to each edge back to it, so that the loop's body is
/// entered from its test, the first one or a copy: what the body needs can then be
/// computed on some of those ways only, and never when the loop ends. Every path
/// runs the same instructions. Returns the body's first block, or `None` with `f`
/// as it was where the header isn't such a test. `f` has no unreachable blocks.
pub(super) fn rotate(f: &mut Function, dom: &Dominators, l: &Loop) -> Option<BlockId> {
    let inside: Vec<BlockId> = (f[l.header].successors())
        .filter(|b| l.contains(*b))
        .collect();
    let [body] = inside[..] else {
        return None;
    };
    if body == l.header || !is_test(f, l.header) || dom.predecessors[body.index()].len() != 1 {
        return None;
    }
    let edges = f.incoming()[l.header.index()].clone();
    let back = edges.into_iter().filter(|(p, _)| l.contains(*p)).collect();
    copy(f, l.header, back).then_some(body)
}

/// Whether `b` only computes a little and branches on it.
fn is_test(f: &Function, b: BlockId) -> bool {
    let is_movable = |i: &Instr| match i {
        Instr::Op { .. } | Instr::TextRead { .. } | Instr::Copy { .. } => true,
        Instr::Mindustry { effect, name, .. } => *effect == Effect::Pure && *name != "link",
        _ => false,
    };
    let block = &f[b];
    b != f.entry()
        && matches!(block.terminator, Terminator::Branch { .. })
        && block.instrs.len() <= MAX_INSTRS
        && block.instrs.iter().all(is_movable)
}

/// Gives each of `edges` into `b` a copy of the block, if they aren't too many.
fn copy(f: &mut Function, b: BlockId, edges: Vec<(BlockId, usize)>) -> bool {
    if edges.len() > MAX_COPIES {
        return false;
    }
    let mut copies = Vec::new();
    for edge in edges {
        let copy = f.clone_blocks(&[b])[0];
        f.edge_mut(edge).target = copy;
        f.order.push(copy);
        copies.push(copy);
    }
    f.reorder();
    rejoin(f, b, &copies);
    true
}

/// What each block defines, in the order of the block that it copies.
fn defined(block: &Block) -> Vec<ValueId> {
    let params = block.params.iter().copied();
    (params.chain(block.instrs.iter().flat_map(Instr::defs))).collect()
}

/// Finds the value that holds in a block what one block, or a copy of it, defined
/// last.
struct Rejoining {
    /// The values of the original, whose places name them.
    values: Vec<ValueId>,
    incoming: Vec<Vec<(BlockId, usize)>>,
    /// The values of the original and of each copy.
    own: FxHashMap<BlockId, Vec<ValueId>>,
    /// The parameter that holds each value from a join on.
    passed: FxHashMap<(BlockId, usize), ValueId>,
    /// The parameters that no edge passes yet.
    work: Vec<(BlockId, usize)>,
}

impl Rejoining {
    /// Value `k` at the end of `b`.
    fn after(&mut self, f: &mut Function, mut b: BlockId, k: usize) -> ValueId {
        loop {
            if let Some(own) = self.own.get(&b) {
                return own[k];
            }
            if let [(p, _)] = self.incoming[b.index()][..] {
                b = p;
                continue;
            }
            return *self.passed.entry((b, k)).or_insert_with(|| {
                self.work.push((b, k));
                f.add_value(f[self.values[k]])
            });
        }
    }
}

/// Gives every use of a value that `original` defines the value that arrives there,
/// now that `copies` of the block run in its place on some ways: through a new
/// parameter where more than one does.
fn rejoin(f: &mut Function, original: BlockId, copies: &[BlockId]) {
    let values = defined(&f[original]);
    let place: FxHashMap<ValueId, usize> = values.iter().copied().zip(0..).collect();
    let blocks = [&[original], copies].concat();
    let mut rejoining = Rejoining {
        values: values.clone(),
        incoming: f.incoming(),
        own: blocks.iter().map(|b| (*b, defined(&f[*b]))).collect(),
        passed: FxHashMap::default(),
        work: Vec::new(),
    };
    for b in f.order.clone() {
        if blocks.contains(&b) {
            continue;
        }
        let mut used = Vec::new();
        let mut find = |x: Operand| {
            if let Some(k) = x.value().and_then(|v| place.get(&v))
                && !used.contains(k)
            {
                used.push(*k);
            }
        };
        f[b].instrs.iter().for_each(|i| i.for_each_use(&mut find));
        f[b].terminator.for_each_use(find);
        if used.is_empty() {
            continue;
        }
        let sub: Substitution = (used.into_iter())
            .map(|k| (values[k], rejoining.after(f, b, k).into()))
            .collect();
        let block = &mut f[b];
        for i in &mut block.instrs {
            i.map_uses(|x| replaced(&sub, x));
        }
        block.terminator.map_uses(|x| replaced(&sub, x));
    }
    while let Some((b, k)) = rejoining.work.pop() {
        let param = rejoining.passed[&(b, k)];
        f[b].params.push(param);
        for edge in rejoining.incoming[b.index()].clone() {
            let x = rejoining.after(f, edge.0, k);
            f.edge_mut(edge).args.push(x.into());
        }
    }
    f.remove_trivial_params();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::dominators::loops;
    use crate::opt::optimize;
    use crate::semantics::check_source;
    use crate::testing::programs;

    fn lowered(source: &str) -> Program {
        let (program, analysis) = check_source(source).expect("a program");
        assert!(analysis.is_ok(), "{source}: {:?}", analysis.errors);
        lower(&program, &analysis, false)
    }

    /// Copies the test of every loop that has one. Returns how many do.
    fn rotate_all(program: &mut Program) -> usize {
        let mut count = 0;
        for f in program.each_function_mut() {
            f.reorder();
            let mut seen: Vec<BlockId> = Vec::new();
            loop {
                let dom = Dominators::new(f);
                let mut found = loops(f, &dom).into_iter();
                let Some(l) = found.find(|l| !seen.contains(&l.header)) else {
                    break;
                };
                seen.push(l.header);
                if let Some(body) = rotate(f, &dom, &l) {
                    seen.push(body);
                    count += 1;
                }
            }
        }
        count
    }

    /// The compiler runs these whole, so what is left of each is what it prints.
    #[test]
    fn a_rotated_loop_keeps_its_results() {
        let sources = [
            // No lap at all, and values used after the loop.
            (
                "let mut i = 5; let mut s = 1; while i < 5 { s += i; i += 1; } print(i * 10 + s);",
                "51",
            ),
            (
                "let mut i = 0; let mut s = 0; while i < 5 { s += i; i += 1; } print(i * 100 + s);",
                "510",
            ),
            (
                "let mut i = 0; while i < 50 { if i * i > 90 { break; } i += 1; } print(i);",
                "10",
            ),
            (
                "let mut i = 0; let mut s = 0;
                while i < 9 { i += 1; if i % 3 == 0 { continue; } s += i; } print(s * 10 + i);",
                "279",
            ),
            (
                "let mut s = 0; let mut j = 0; let mut i = 0;
                while i < 4 { j = i; while j < 6 { s += j; j += 2; } i += 1; } print(s * 100 + j);",
                "2907",
            ),
            // The test works something out that is used in the loop and after it.
            (
                "let mut i = 1; let mut s = 0;
                while i * i + 1 < 40 { s += i * i + 1; i += 1; } print(s * 1000 + i * i + 1);",
                "97050",
            ),
        ];
        for (source, expected) in sources {
            let mut program = lowered(source);
            assert!(rotate_all(&mut program) > 0, "{source}");
            verify(&program).unwrap_or_else(|e| panic!("{source}: {e}"));
            optimize(&mut program);
            let text = printer::program(&program);
            assert!(text.contains(expected), "no {expected} in {text}");
            assert!(!text.contains("branch"), "{text}");
        }
    }

    #[test]
    fn every_rotated_program_is_valid() {
        let mut count = 0;
        for (name, source) in programs() {
            let mut program = lowered(&source);
            count += rotate_all(&mut program);
            verify(&program).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        assert!(count > 50, "only {count} loops");
    }
}
