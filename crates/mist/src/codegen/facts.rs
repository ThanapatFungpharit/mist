//! What code generation knows of a program before it emits a line: the same for
//! every layout it tries.

use crate::mlog::OpKind;
use indexmap::IndexMap;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::analysis::calls::CallGraph;
use crate::analysis::conditions::Conditions;
use crate::analysis::dispatch::{Dispatch, Dispatches};
use crate::analysis::dominators::{Dominators, Loop, loops};
use crate::analysis::frequency::Frequencies;
use crate::analysis::names::name_values;
use crate::analysis::ranges::integral_values;
use crate::calls::stacked_returns;
use crate::intern::Name;
use crate::ir::*;
use crate::semantics::catalog::TEAM_OF;

/// The longest string written where it is read: a longer one, or one read in
/// several places, is held in a variable, as tail duplication may copy the line
/// and the game limits the code's length.
const TEXT_REPEAT: usize = 64;

pub struct FunctionFacts<'a> {
    pub f: &'a Function,
    /// The variable of each value that has one.
    pub names: Vec<Option<Name>>,
    pub predecessors: Vec<Vec<BlockId>>,
    pub conditions: Conditions,
    /// The loop each header starts.
    pub loops: FxHashMap<BlockId, Loop>,
    /// The dispatches, by the block each starts in.
    pub dispatches: IndexMap<BlockId, Dispatch>,
    /// Tests that a dispatch makes: they have no code of their own, so nothing
    /// may jump to one.
    pub absorbed: Vec<bool>,
    /// How often each block runs per run of the program (CODEGEN.md G11).
    pub runs: Vec<f64>,
    /// For each block, the chance of going on to each successor.
    pub chances: Vec<Vec<(BlockId, f64)>>,
    /// The `slot`, `address` or `key` each element reference comes from.
    pub elements: FxHashMap<ValueId, &'a Instr>,
    /// The blocks that values name (MINDUSTRY.md W1).
    pub links: FxHashMap<ValueId, Name>,
    /// The longest text each string value holds, for those that only hold constant
    /// ones without a `{`.
    pub longest: FxHashMap<ValueId, usize>,
    /// The blocks with those of a loop together ([`nested_order`]).
    nested: Vec<BlockId>,
}

impl FunctionFacts<'_> {
    /// The blocks in the order they are laid out, with those of a loop together
    /// if `nested` (CODEGEN.md G4).
    pub fn order(&self, nested: bool) -> &[BlockId] {
        if nested {
            &self.nested
        } else {
            &self.conditions.dom.rpo
        }
    }
}

/// The blocks in a reverse postorder that keeps the blocks of a loop together
/// (CODEGEN.md G4): of the ways out of a block, those that leave the most loops
/// are followed first, and so come last. What runs after a loop then stands
/// right after it, where the loop's test at the bottom falls through to it.
fn nested_order(f: &Function, loops: &[Loop]) -> Vec<BlockId> {
    let mut order = f.postorder(|b| {
        let around: Vec<&Loop> = loops.iter().filter(|l| l.contains(b)).collect();
        let mut next: Vec<BlockId> = f[b].successors().collect();
        next.sort_by_key(|s| around.iter().filter(|l| l.contains(*s)).count());
        next
    });
    order.reverse();
    order
}

pub struct Facts<'a> {
    pub program: &'a Program,
    pub storage: &'a StorageInfo,
    /// The entry function under an empty name, then the others.
    pub functions: IndexMap<Name, FunctionFacts<'a>>,
    /// The functions the program calls, in order.
    pub called: Vec<Name>,
    /// Functions whose return addresses live on the stack.
    pub stacked: FxHashSet<Name>,
    /// Functions that may bind a unit, themselves or through a call: only a call
    /// to one of them changes `@unit` (MINDUSTRY.md W5).
    pub binders: FxHashSet<Name>,
    /// The variable that holds each constant string read in more than one place,
    /// or too long to repeat.
    pub texts: IndexMap<&'a [u16], Name>,
    /// Whether the program relies on memory that keeps objects or `null`, or on
    /// an instruction of build 160 (CODEGEN.md G9).
    pub needs_build_160: bool,
}

/// Operations whose instruction build 160 has and builds before it don't.
const NEW_IN_160: [&str; 10] = [
    TEAM_OF,
    "lookup_team",
    "print_char",
    "unpack_color",
    "Unit.deconstruct",
    "draw_print",
    "draw_translate",
    "draw_scale",
    "draw_rotate",
    "draw_reset",
];

impl<'a> Facts<'a> {
    pub fn new(program: &'a Program, storage: &'a StorageInfo) -> Facts<'a> {
        let graph = CallGraph::new(program);
        let mut frequencies = Frequencies::new(program);
        let functions: IndexMap<Name, FunctionFacts<'a>> = (name_values(program).into_iter())
            .map(|(name, names)| {
                let f = program.functions.get(&name).unwrap_or(&program.main);
                let frequency = frequencies.blocks.swap_remove(&name).expect("a function");
                let calls = frequencies.calls[&name];
                let mut facts = function_facts(program, storage, f, names);
                facts.runs = frequency.runs.iter().map(|x| calls * x).collect();
                facts.chances = frequency.chances;
                (name, facts)
            })
            .collect();
        let instrs = || program.each_function().flat_map(Function::instrs);
        let needs_build_160 = !storage.spans.is_empty()
            || storage.objects
            || program.stack.as_ref().is_some_and(|s| s.objects)
            || instrs().any(|i| match i {
                Instr::TableName { layout, .. } => layout.prefix < layout.size,
                Instr::TextRead { .. } => true,
                Instr::Mindustry { name, .. } => NEW_IN_160.contains(&name.as_str()),
                Instr::Op { kind, .. } => {
                    use OpKind::*;
                    matches!(kind, EMod | LogN | Round | Sign)
                }
                _ => false,
            })
            || functions.values().any(|f| !f.dispatches.is_empty());
        Facts {
            program,
            storage,
            called: called(program, &graph),
            stacked: stacked_returns(program),
            binders: binders(program, &graph),
            texts: held_texts(program),
            needs_build_160,
            functions,
        }
    }

    /// The number of a function, the entry function's being 0.
    pub fn number(&self, name: Name) -> usize {
        self.functions.get_index_of(&name).expect("a function")
    }
}

fn function_facts<'a>(
    program: &'a Program,
    storage: &StorageInfo,
    f: &'a Function,
    names: Vec<Option<Name>>,
) -> FunctionFacts<'a> {
    let conditions = Conditions::new(f);
    let dom: &Dominators = &conditions.dom;
    let predecessors = f.predecessors();
    // On build 160 only.
    let dispatches = if storage.keeps_object {
        let found = Dispatches {
            f,
            predecessors: &predecessors,
            integral: &integral_values(f),
            enums: &program.enums,
            content: &storage.content,
        };
        found.all(&dom.rpo)
    } else {
        IndexMap::new()
    };
    let mut absorbed = vec![false; f.block_count()];
    for t in dispatches.values().flat_map(|d| &d.tests) {
        absorbed[t.index()] = true;
    }
    let mut elements = FxHashMap::default();
    let mut links = FxHashMap::default();
    for i in f.instrs() {
        match i {
            Instr::Slot { dest, .. } | Instr::Address { dest, .. } | Instr::Key { dest, .. } => {
                elements.insert(*dest, i);
            }
            Instr::Mindustry {
                dests, name, args, ..
            } if *name == "link" => {
                if let [Operand::Const(Const::Str(block))] = args[..] {
                    links.insert(dests[0], block);
                }
            }
            _ => {}
        }
    }
    let loops = loops(f, dom);
    FunctionFacts {
        f,
        names,
        nested: nested_order(f, &loops),
        longest: constant_texts(f, &predecessors),
        loops: loops.into_iter().map(|l| (l.header, l)).collect(),
        dispatches,
        absorbed,
        predecessors,
        runs: Vec::new(),
        chances: Vec::new(),
        elements,
        links,
        conditions,
    }
}

/// The functions reached from the entry point, in the program's order.
fn called(program: &Program, graph: &CallGraph) -> Vec<Name> {
    let mut seen = FxHashSet::default();
    let mut work = vec![Name::default()];
    while let Some(name) = work.pop() {
        for callee in &graph.edges[&name] {
            if seen.insert(*callee) {
                work.push(*callee);
            }
        }
    }
    let names = program.functions.keys().copied();
    names.filter(|name| seen.contains(name)).collect()
}

/// Functions with a `ubind`, or that call one.
fn binders(program: &Program, graph: &CallGraph) -> FxHashSet<Name> {
    let mut found: FxHashSet<Name> = (program.functions.iter())
        .filter(|(_, f)| {
            f.instrs()
                .any(|i| matches!(i, Instr::Mindustry { name, .. } if *name == "ubind"))
        })
        .map(|(name, _)| *name)
        .collect();
    let mut changed = true;
    while changed {
        changed = false;
        for name in &graph.postorder {
            if !found.contains(name) && graph.edges[name].iter().any(|c| found.contains(c)) {
                changed |= found.insert(*name);
            }
        }
    }
    found
}

/// The longest text of each string value that only holds constant texts without a
/// `{`: a copy of one, or a block parameter that every edge passes one.
fn constant_texts(f: &Function, predecessors: &[Vec<BlockId>]) -> FxHashMap<ValueId, usize> {
    let mut sources: Vec<(ValueId, Vec<Operand>)> = Vec::new();
    let is_text = |v: ValueId| f[v].ty == Scalar::Str;
    for (b, block) in f.each_block() {
        for (n, p) in block
            .params
            .iter()
            .enumerate()
            .filter(|(_, p)| is_text(**p))
        {
            let mut from = predecessors[b.index()].clone();
            from.sort_unstable();
            from.dedup();
            let edges = from.iter().flat_map(|p| f[*p].terminator.edges());
            let edges = edges.filter(|edge| edge.target == b);
            sources.push((*p, edges.map(|edge| edge.args[n]).collect()));
        }
        for i in &block.instrs {
            if let Instr::Copy { dest, src } = i
                && is_text(*dest)
            {
                sources.push((*dest, vec![*src]));
            }
        }
    }
    // Every one is taken to hold constants until a source says otherwise.
    let mut longest: FxHashMap<ValueId, usize> = sources.iter().map(|(v, _)| (*v, 0)).collect();
    let mut changed = true;
    while changed {
        changed = false;
        for (v, from) in &sources {
            let Some(old) = longest.get(v).copied() else {
                continue;
            };
            let lengths = from.iter().map(|x| match x {
                Operand::Const(Const::Str(text)) => {
                    (!text.contains('{')).then(|| text.encode_utf16().count())
                }
                Operand::Value(from) => longest.get(from).copied(),
                _ => None,
            });
            let new = lengths.collect::<Option<Vec<_>>>();
            let new = new.and_then(|lengths| lengths.into_iter().max());
            if new != Some(old) {
                changed = true;
                match new {
                    Some(new) => longest.insert(*v, new),
                    None => longest.remove(v),
                };
            }
        }
    }
    longest
}

/// The variable of each constant string that is held in one.
fn held_texts(program: &Program) -> IndexMap<&[u16], Name> {
    let mut reads: IndexMap<&[u16], usize> = IndexMap::new();
    let functions = [&program.main]
        .into_iter()
        .chain(program.functions.values());
    for i in functions.flat_map(Function::instrs) {
        if let Instr::TextRead { codes, index, .. } = i
            && index.constant().is_none()
        {
            *reads.entry(codes).or_default() += 1;
        }
    }
    let held = (reads.into_iter()).filter(|(codes, n)| *n > 1 || codes.len() > TEXT_REPEAT);
    (held.enumerate())
        .map(|(k, (codes, _))| (codes, Name::new(format!("_s{k}"))))
        .collect()
}
