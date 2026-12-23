//! Structural checks on the IR (IR.md §8, "Tooling").
//!
//! The verifier runs in tests after lowering, and after every pass. A failure
//! is a compiler bug, never a user error.

use super::nodes::*;
use super::printer;
use crate::bits::BitSet;

/// The first function that breaks an IR invariant: what is wrong, and its
/// text.
pub fn verify(program: &Program) -> Result<(), String> {
    program
        .each_function()
        .try_for_each(|f| verify_function(f, program, std::ptr::eq(f, &raw const program.main)))
}

pub fn verify_function(f: &Function, program: &Program, is_main: bool) -> Result<(), String> {
    let mut v = Verifier {
        f,
        program,
        is_main,
        errors: Vec::new(),
    };
    v.run();
    if v.errors.is_empty() {
        return Ok(());
    }
    let text = printer::function(f, &program.arrays);
    Err(format!("{}\n\nin:\n{text}", v.errors.join("\n")))
}

struct Verifier<'a> {
    f: &'a Function,
    program: &'a Program,
    is_main: bool,
    errors: Vec<String>,
}

/// Where a value is defined: by the function's parameters or its block's,
/// before every instruction, or by an instruction.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Position {
    Param,
    Instr(usize),
}

impl Verifier<'_> {
    fn error(&mut self, message: impl Into<String>) {
        self.errors.push(message.into());
    }

    fn run(&mut self) {
        let f = self.f;
        if f.order.is_empty() {
            self.error("function has no blocks");
            return;
        }
        if !f[f.entry()].params.is_empty() {
            self.error("the entry block has parameters");
        }
        let mut place = vec![None; f.block_count()];
        for (i, b) in f.order.iter().enumerate() {
            place[b.index()] = Some(i);
        }

        let mut seen = BitSet::with_capacity(f.order.len());
        seen.insert(0);
        let mut work = vec![0];
        while let Some(i) = work.pop() {
            for s in f[f.order[i]].successors() {
                match place[s.index()] {
                    None => self.error(format!("b{i} jumps to a block outside the function")),
                    Some(s) => {
                        if seen.insert(s) {
                            work.push(s);
                        }
                    }
                }
            }
        }
        for i in 0..f.order.len() {
            if !seen.contains(i) {
                self.error(format!("b{i} is unreachable"));
            }
        }
        if !self.errors.is_empty() {
            return;
        }

        let defined = self.definitions();
        let dominators = dominators(f, &place);
        for (i, (_, block)) in f.each_block().enumerate() {
            let check_use = |x: Operand, at: usize| -> Option<String> {
                let Some((def, position)) = defined[x.value()?.index()] else {
                    return Some(format!("b{i} uses a value that is never defined"));
                };
                if def == i {
                    (position >= Position::Instr(at))
                        .then(|| format!("b{i} uses a value before its definition"))
                } else {
                    (!dominators[i].contains(def)).then(|| {
                        format!("b{i} uses a value whose definition in b{def} doesn't dominate it")
                    })
                }
            };
            for (n, instr) in block.instrs.iter().enumerate() {
                instr.for_each_use(|x| self.errors.extend(check_use(x, n)));
                self.instr(instr, i);
            }
            let end = block.instrs.len();
            block
                .terminator
                .for_each_use(|x| self.errors.extend(check_use(x, end)));
            self.terminator(&block.terminator, i, &place);
        }
    }

    /// The block and position that define each value, once each.
    fn definitions(&mut self) -> Vec<Option<(usize, Position)>> {
        let f = self.f;
        let mut defined = vec![None; f.value_count()];
        let mut define = |v: ValueId, b: usize, position: Position| {
            let twice = defined[v.index()].replace((b, position)).is_some();
            if twice {
                self.errors
                    .push(format!("a value is defined twice (in b{b})"));
            }
        };
        for p in f.scalar_params() {
            define(p, 0, Position::Param);
        }
        for (i, (_, block)) in f.each_block().enumerate() {
            for p in &block.params {
                define(*p, i, Position::Param);
            }
            for (n, instr) in block.instrs.iter().enumerate() {
                for d in instr.defs() {
                    define(d, i, Position::Instr(n));
                }
            }
        }
        defined
    }

    fn shapes<'x>(&self, args: impl IntoIterator<Item = &'x Arg>) -> Vec<Shape> {
        args.into_iter()
            .map(|a| match a {
                Arg::Scalar(x) => Shape::Scalar(self.f.type_of(*x)),
                Arg::Array(a) => Shape::Array(self.program.arrays[*a].shape()),
            })
            .collect()
    }

    fn dest_shapes(&self, f: &Function, dests: &[Dest]) -> Vec<Shape> {
        dests
            .iter()
            .map(|d| match d {
                Dest::Value(v) => Shape::Scalar(f[*v].ty),
                Dest::Array(a) => Shape::Array(self.program.arrays[*a].shape()),
            })
            .collect()
    }

    fn instr(&mut self, instr: &Instr, at: usize) {
        if self.program.storage.is_some() {
            self.after_storage(instr, at);
        }
        let f = self.f;
        let arrays = &self.program.arrays;
        match instr {
            Instr::Elem {
                dest,
                array,
                indices,
                ..
            } => {
                if f[*dest].ty != Scalar::ElemRef {
                    self.error(format!("b{at}: elem defines a non-elemref value"));
                }
                let dims = arrays[*array].dims.len();
                if indices.len() != dims {
                    let given = indices.len();
                    self.error(format!("b{at}: elem needs {dims} indices, got {given}"));
                }
                if indices.iter().any(|i| f.type_of(*i) != Scalar::Number) {
                    self.error(format!("b{at}: an index is not a number"));
                }
            }
            Instr::Load { dest, elem } => {
                if f[*elem].ty != Scalar::ElemRef {
                    self.error(format!("b{at}: load from a non-elemref value"));
                }
                if f[*dest].ty == Scalar::ElemRef {
                    self.error(format!("b{at}: load defines an elemref value"));
                }
            }
            Instr::Store { elem, .. } => {
                if f[*elem].ty != Scalar::ElemRef {
                    self.error(format!("b{at}: store to a non-elemref value"));
                }
            }
            Instr::CopyArray {
                dest,
                dest_indices,
                src,
                src_indices,
                ..
            } => {
                let (d, s) = (&arrays[*dest], &arrays[*src]);
                if d.element != s.element
                    || d.dims[dest_indices.len()..] != s.dims[src_indices.len()..]
                {
                    self.error(format!("b{at}: copy_array between different shapes"));
                }
            }
            Instr::Call {
                dests,
                function,
                args,
                ..
            } => {
                let Some(callee) = self.program.functions.get(function) else {
                    self.error(format!("b{at}: call to unknown function '{function}'"));
                    return;
                };
                if self.shapes(args) != self.dest_shapes(callee, &callee.params) {
                    self.error(format!("b{at}: call to '{function}' has wrong arguments"));
                }
                if self.dest_shapes(f, dests) != callee.results {
                    self.error(format!("b{at}: call to '{function}' has wrong results"));
                }
            }
            _ => {}
        }
    }

    /// After storage selection (STORAGE.md M3).
    fn after_storage(&mut self, instr: &Instr, at: usize) {
        let f = self.f;
        let arrays = &self.program.arrays;
        let is = |x: Operand, ty: Scalar| f.type_of(x) == ty;
        let problem = match instr {
            Instr::Elem { .. } => Some("elem after storage selection"),
            Instr::Check { index, .. } => {
                (!is(*index, Scalar::Number)).then_some("check of a non-number")
            }
            Instr::Slot { dest, array, index } => {
                let array = &arrays[*array];
                if !matches!(array.layout, Some(Layout::Scalar(_))) || *index >= array.size() {
                    Some("slot of an array that isn't scalarized")
                } else {
                    (f[*dest].ty != Scalar::ElemRef).then_some("slot defines a non-elemref value")
                }
            }
            Instr::Address {
                dest,
                block,
                offset,
                ..
            } => {
                if !is(*offset, Scalar::Number) || f[*dest].ty != Scalar::ElemRef {
                    Some("malformed address")
                } else {
                    matches!(block, MemoryBlock::Held(v) if f[*v].ty != Scalar::Building)
                        .then_some("address in a value that isn't a block")
                }
            }
            Instr::Bank { dest, part, .. } => (!is(*part, Scalar::Number)
                || f[*dest].ty != Scalar::Building)
                .then_some("malformed bank"),
            Instr::TableName { dest, index, .. } => (!is(*index, Scalar::Number)
                || f[*dest].ty != Scalar::Str)
                .then_some("malformed table name"),
            Instr::TextRead { dest, codes, index } => {
                let ty = f[*dest].ty;
                let holds = matches!(ty, Scalar::Number | Scalar::Bool | Scalar::Enum(_));
                if !is(*index, Scalar::Number) || !holds {
                    Some("malformed text read")
                } else {
                    codes.is_empty().then_some("text read of an empty string")
                }
            }
            Instr::Key { dest, name, .. } => (!is(*name, Scalar::Str)
                || f[*dest].ty != Scalar::ElemRef)
                .then_some("malformed key"),
            Instr::CopyArray { dest, src, .. } => (arrays[*dest].layout.is_none()
                || arrays[*src].layout.is_none())
            .then_some("copy_array of an array without a layout"),
            _ => None,
        };
        if let Some(problem) = problem {
            self.error(format!("b{at}: {problem}"));
        }
    }

    fn terminator(&mut self, t: &Terminator, at: usize, place: &[Option<usize>]) {
        let f = self.f;
        for e in t.edges() {
            let params = &f[e.target].params;
            let to = place[e.target.index()].expect("a block of the function");
            if e.args.len() != params.len() {
                let (given, taken) = (e.args.len(), params.len());
                self.error(format!(
                    "b{at}: jump to b{to} passes {given} arguments for {taken} parameters"
                ));
                continue;
            }
            for (a, p) in e.args.iter().zip(params) {
                let (given, taken) = (f.type_of(*a), f[*p].ty);
                if given != taken {
                    self.error(format!(
                        "b{at}: jump to b{to} passes {given} for a {taken} parameter"
                    ));
                }
            }
        }
        match t {
            Terminator::Return(values) => {
                if self.is_main {
                    self.error(format!("b{at}: the entry function returns"));
                }
                if self.shapes(values) != f.results {
                    self.error(format!(
                        "b{at}: return doesn't match the function's results"
                    ));
                }
            }
            Terminator::End if !self.is_main => {
                self.error(format!("b{at}: 'end' outside the entry function"));
            }
            _ => {}
        }
    }
}

/// The blocks that dominate each block, by their place in the order.
fn dominators(f: &Function, place: &[Option<usize>]) -> Vec<BitSet> {
    let size = f.order.len();
    let mut preds = vec![Vec::new(); size];
    for (i, (_, block)) in f.each_block().enumerate() {
        for s in block.successors() {
            preds[place[s.index()].expect("a block of the function")].push(i);
        }
    }
    let all: BitSet = (0..size).collect();
    let mut found = vec![all; size];
    found[0] = std::iter::once(0).collect();
    let mut changed = true;
    while changed {
        changed = false;
        for i in 1..size {
            let mut new = found[preds[i][0]].clone();
            for p in &preds[i][1..] {
                new.intersect_with(&found[*p]);
            }
            new.insert(i);
            if new != found[i] {
                found[i] = new;
                changed = true;
            }
        }
    }
    found
}
