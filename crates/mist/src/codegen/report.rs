//! What code generation gives, and its size report (CODEGEN.md G6).

use std::fmt::Write;

use indexmap::IndexMap;

use super::LIMIT;
use super::connections::Connections;
use super::post::TEXT_BUFFER;
use crate::analysis::calls::CallGraph;
use crate::analysis::dominators::{Dominators, loops};
use crate::calls::{FEW_CALLS, room_for_calls};
use crate::intern::Name;
use crate::ir::*;
use crate::processors::{Helper, Kind};
use crate::semantics::catalog::{CANVAS_FLUSH, Operation, operation};
use crate::syntax::ast::without_versions;

/// The commands the draw buffer holds (MINDUSTRY.md §6).
const DRAW_BUFFER: usize = 256;

/// Generated MLOG.
#[derive(Clone, Debug)]
pub struct Output {
    pub text: String,
    /// How many instructions it has.
    pub lines: usize,
    /// Lines per function (the entry function's name is empty), plus
    /// `(declarations)`, `(tables)` and `(stop)` when present.
    pub sizes: IndexMap<Name, usize>,
    /// For each inlined function, its call sites and its size in the IR.
    pub inlined: IndexMap<Name, (usize, usize)>,
    /// An estimate of the instructions each function executes per run of the
    /// program: each line weighed by how often it runs (G11), calls included.
    pub executed: IndexMap<Name, f64>,
    /// What the program needs besides instructions: memory blocks, content
    /// categories for keyed arrays, the stack.
    pub resources: Vec<String>,
    /// A stack for only a few calls (CALLS.md C6), and buffers that may overflow
    /// (MINDUSTRY.md §6).
    pub warnings: Vec<String>,
    /// Whether the final `end` was left out: every jump to line 0 then starts
    /// the program over (G8).
    pub restarts_at_zero: bool,
    /// The estimated instructions the whole program runs per run (G11), what
    /// each tail-duplicated copy saves included.
    pub estimate: f64,
    /// How often each line is estimated to run per run of the program (G11).
    pub weights: Vec<f64>,
    /// The program of each helper processor that runs functions for this one,
    /// with the processor it runs on (CALLS.md C8).
    pub helpers: Vec<(Helper, Output)>,
    /// Whether a `select` could replace some jump (G17): always `false` for a
    /// program generated with them.
    pub is_selectable: bool,
    /// The kind of processor this program is for, where it has helpers.
    pub processor: Option<Kind>,
    /// What to link to that processor, where the program declares helpers, used or
    /// not.
    pub connections: Option<Connections>,
    /// With helpers, the estimated ticks per run of the program (C8).
    pub ticks: f64,
}

impl Output {
    /// The size report, without a newline at the end.
    pub fn report(&self) -> String {
        let mut out = format!(
            "{} of {LIMIT} instructions\n  lines  executed  function \
             (executed: estimated per run, G11)",
            self.lines
        );
        let mut row = |text: std::fmt::Arguments<'_>| {
            write!(out, "\n{text}").expect("written to a string");
        };
        let mut sizes: Vec<(&Name, &usize)> = self.sizes.iter().collect();
        sizes.sort_by(|a, b| b.1.cmp(a.1));
        for (name, n) in sizes {
            let shown = if name.is_empty() { "(entry)" } else { name };
            match self.executed.get(name) {
                Some(run) => row(format_args!("  {n:5}  {run:8.1}  {shown}")),
                None => row(format_args!("  {n:5}  {:8}  {shown}", "")),
            }
        }
        let mut inlined: Vec<_> = self.inlined.iter().collect();
        inlined.sort_by_key(|(name, _)| **name);
        for (name, (sites, size)) in inlined {
            row(format_args!(
                "  inlined {name}: {sites} call site(s), {size} IR instructions"
            ));
        }
        for resource in &self.resources {
            row(format_args!("  {resource}"));
        }
        if let Some(kind) = self.processor {
            row(format_args!("  runs on a {kind} processor"));
        }
        if !self.helpers.is_empty() {
            row(format_args!(
                "  {:.1} ticks per run, estimated (CALLS.md C8)",
                self.ticks
            ));
        }
        for (helper, output) in &self.helpers {
            row(format_args!("{} ({} processor):", helper.name, helper.kind));
            for line in output.report().lines() {
                row(format_args!("  {line}"));
            }
        }
        without_versions(&out)
    }
}

/// What the program uses, for the report.
pub fn resources(program: &Program, storage: &StorageInfo) -> Vec<String> {
    let memory = storage.memory.iter();
    let mut out: Vec<String> = memory
        .map(|(block, n)| format!("memory block {block} ({n} numbers) for arrays"))
        .collect();
    let mut categories: Vec<Name> = Vec::new();
    categories.extend(
        storage
            .content
            .keys()
            .filter(|c| storage.categories.contains(*c)),
    );
    categories.sort_unstable();
    out.extend((categories.iter()).map(|c| format!("content category {c} for keyed arrays")));
    if !storage.declared.is_empty() {
        out.push(format!("{} keyed names declared", storage.declared.len()));
    }
    out.extend(storage.packed.iter().map(|(name, n, words)| {
        format!("array {name} packed: {n} bools in {words} numbers (slower to access)")
    }));
    out.extend(
        (storage.texts.iter()).map(|(name, n)| format!("array {name} in a string: {n} constants")),
    );
    out.extend(storage.spans.iter().map(|s| {
        let blocks: Vec<&str> = s.blocks.iter().map(|b| b.as_str()).collect();
        format!(
            "array spanning memory blocks {}, its table in {}",
            blocks.join(", "),
            s.table
        )
    }));
    if let Some(stack) = &program.stack {
        let slots = stack.capacity;
        match stack.layout {
            Layout::Memory { block, .. } => {
                out.push(format!("stack in memory block {block}, {slots} slots"));
            }
            Layout::Keyed { category, .. } => out.push(format!(
                "stack keyed in content category {category}, {slots} slots"
            )),
            _ => {}
        }
    }
    out
}

/// The functions with an operation `is_one` accepts, or that call one.
fn reaching(
    program: &Program,
    graph: &CallGraph,
    is_one: impl Fn(&str) -> bool,
) -> IndexMap<Name, bool> {
    let has = |f: &Function| {
        f.instrs()
            .any(|i| matches!(i, Instr::Mindustry { name, .. } if is_one(name)))
    };
    let mut found: IndexMap<Name, bool> = (program.functions.iter())
        .map(|(name, f)| (*name, has(f)))
        .collect();
    let mut changed = true;
    while changed {
        changed = false;
        for k in 0..found.len() {
            let (name, is_found) = found.get_index(k).expect("a function");
            if !is_found && graph.edges[name].iter().any(|c| found[c]) {
                found[k] = true;
                changed = true;
            }
        }
    }
    found
}

/// A stack for only a few calls (CALLS.md C6), and buffers the compiler can't always count
/// (MINDUSTRY.md §6).
pub fn warnings(program: &Program) -> Vec<String> {
    let graph = CallGraph::new(program);
    let is_flush = |name: &str| name == CANVAS_FLUSH;
    let is_draw = |name: &str| name.starts_with("Canvas.") && !is_flush(name);
    let draws = reaching(program, &graph, is_draw);
    let flushes = reaching(program, &graph, is_flush);
    let mut out = program.notes.clone();
    if let Some(calls) = room_for_calls(program).filter(|calls| *calls < FEW_CALLS) {
        out.push(format!(
            "the stack holds only {calls} call(s) inside each other, and the program stops where \
             it needs more: give it a memory block with --stack (CALLS.md C6)"
        ));
    }
    let entry = (String::from("the entry point"), &program.main);
    let functions = program.functions.iter();
    let functions = functions.map(|(name, f)| (format!("function '{name}'"), f));
    for (place, f) in [entry].into_iter().chain(functions) {
        let dom = Dominators::new(f);
        let overflows = loops(f, &dom).iter().any(|l| {
            let (mut is_drawn, mut is_flushed) = (false, false);
            for i in l.blocks().flat_map(|b| &f[b].instrs) {
                match i {
                    Instr::Call { function, .. } => {
                        is_drawn |= draws[function];
                        is_flushed |= flushes[function];
                    }
                    Instr::Mindustry { name, .. } => {
                        is_drawn |= is_draw(name);
                        is_flushed |= is_flush(name);
                    }
                    _ => {}
                }
            }
            is_drawn && !is_flushed
        });
        if overflows {
            out.push(format!(
                "{place}: a loop draws, and the draw buffer holds {DRAW_BUFFER} commands: if there \
                 may be more, call 'flush' on the canvas in the loop"
            ));
        }
        for (_, block) in f.each_block() {
            if prints_too_much(block) {
                out.push(format!(
                    "{place}: more than {TEXT_BUFFER} characters are printed before a \
                     printflush; the text buffer holds {TEXT_BUFFER}"
                ));
            }
        }
    }
    out.iter().map(|text| without_versions(text)).collect()
}

/// Whether the constant strings a block prints overflow the text buffer.
fn prints_too_much(block: &Block) -> bool {
    let mut printed = 0;
    block.instrs.iter().any(|i| {
        match i {
            Instr::Call { .. } => printed = 0,
            Instr::Mindustry { name, .. }
                if operation(name).is_some_and(Operation::takes_printed) =>
            {
                printed = 0;
            }
            Instr::Mindustry { name, args, .. } if *name == "print" => {
                if let [Operand::Const(Const::Str(text))] = args[..] {
                    printed += text.chars().count();
                }
            }
            _ => {}
        }
        printed > TEXT_BUFFER
    })
}
