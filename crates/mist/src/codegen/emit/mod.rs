//! IR to lines of MLOG (CODEGEN.md §3).
//!
//! Each IR instruction becomes a fixed sequence of lines (G3); blocks are laid
//! out in reverse postorder (G4).

mod blocks;
mod bound;
mod calls;
mod elements;
mod instructions;

use indexmap::IndexMap;
use rustc_hash::{FxHashMap, FxHashSet};

use self::elements::Run;
use super::CodegenError;
use super::facts::{Facts, FunctionFacts};
use super::line::{Comparison, Item, Label, Line, Test, Weights, is_number};
use crate::analysis::frequency::{MAX_CYCLIC, solve};
use crate::intern::Name;
use crate::ir::*;
use crate::mlog::Cmp;
use crate::mlog::text::{number, quoted};
use crate::numbers::{Number, float_text, sum};

/// The stack pointer.
const STACK: &str = "_sp";
/// A table call's arguments and result (STORAGE.md §5.7).
const TABLE_INDEX: &str = "_tbi";
const TABLE_ENTRY: &str = "_tbe";
const TABLE_RETURN: &str = "_tbr";
const TABLE_NAME: &str = "_tbn";

/// A place in the flow that weighs lines (CODEGEN.md G11): a block, by its
/// number, or past those a loop test copied to the bottom of its loop.
type Node = usize;

/// How often lines run: a node's runs times a factor.
type Flow = (Node, f64);

/// An edge whose jump goes past a branch it settles: the node it leaves, where
/// the edge went, where it goes instead, and how much of its chance.
#[derive(Clone, Copy)]
struct Redirect {
    source: Node,
    old: BlockId,
    new: BlockId,
    chance: f64,
}

/// A loop test copied to the bottom of its loop (G4): it takes the edge from
/// `latch` to the header.
struct Rotated {
    header: BlockId,
    latch: Node,
    chance: f64,
}

/// How to lay the program out.
#[derive(Clone, Copy)]
pub struct Layout {
    /// Whether a loop's test is also put at its bottom (G4).
    pub rotate: bool,
    /// Whether the blocks of a loop stand together, with what runs after the
    /// loop past them (G4).
    pub nested: bool,
    /// Whether runs of equal stores become loops: when the program wouldn't fit
    /// otherwise (DECISIONS.md V8, "Later").
    pub loop_fills: bool,
}

pub struct Emitter<'a> {
    facts: &'a Facts<'a>,
    layout: Layout,
    pub out: Vec<Item>,
    pub weights: Weights,
    /// Why some operand can't be written, if one can't: the first.
    pub error: Option<CodegenError>,
    function_labels: Vec<Label>,
    /// The `@counter` table of each table array a lookup uses.
    pub tables: IndexMap<Table, Label>,
    /// Where checks that fail go.
    pub stop: Label,
    pub is_stop_used: bool,
    /// How often `stop` runs.
    stop_weight: f64,
    /// The stores of the entry block already emitted in the first-run block, by
    /// their place in it.
    pub once: FxHashSet<usize>,
    /// How many runs of stores became loops.
    pub fills: usize,
    /// Where each name is in the storage of a run of stores.
    positions: FxHashMap<Run, FxHashMap<Name, u64>>,

    // The function being emitted.
    function: &'a FunctionFacts<'a>,
    /// Its name, empty for the entry function.
    name: Name,
    block_labels: Vec<Label>,
    /// The flow of the lines being emitted.
    flow: Flow,
    /// The labels whose weight is known once the function is done.
    pending: Vec<(Label, Flow)>,
    redirects: Vec<Redirect>,
    copies: Vec<Rotated>,
    /// The flow sure to reach `stop`.
    stops: Vec<Flow>,
    is_rotating: bool,

    // The block being emitted.
    current: BlockId,
    /// The block laid out after it.
    next: Option<BlockId>,
    temporaries: usize,
    /// The variable that names the unit `@unit` holds (MINDUSTRY.md W5), and the
    /// same at the start of each block.
    bound: Option<Name>,
    bound_at_start: Vec<Option<Name>>,
    /// Reads of a constant string already emitted, as their own bounds check, by
    /// block and place.
    fused: FxHashSet<(BlockId, usize)>,
    /// The slot of the function's part of the stack that `_sp` is at, 0 when it is
    /// called and when it returns, and the same at the start of each block (CALLS.md C12).
    slot: u64,
    slot_at_start: Vec<u64>,
    /// How many slots the next call leaves, set by its `save`.
    left: Option<u64>,
    /// Parameters whose variables hold more than the parameter by this much, since a
    /// call: undone when something needs them (CALLS.md C10).
    shifted: Vec<(ValueId, i64)>,
}

fn integer(n: impl ToString) -> Name {
    Name::new(n.to_string())
}

/// What `cmp` gives for two number constants: equality is approximate in MLOG,
/// so it is left alone.
fn surely_holds(cmp: Cmp, x: Name, y: Name) -> bool {
    let compare = |f: fn(&f64, &f64) -> bool| {
        let constant = |t: Name| -> Option<f64> { t.parse().ok().filter(|_| is_number(&t)) };
        constant(x).zip(constant(y)).is_some_and(|(x, y)| f(&x, &y))
    };
    match cmp {
        Cmp::LessThan => compare(f64::lt),
        Cmp::LessThanEq => compare(f64::le),
        Cmp::GreaterThan => compare(f64::gt),
        Cmp::GreaterThanEq => compare(f64::ge),
        Cmp::Equal | Cmp::NotEqual => false,
    }
}

impl<'a> Emitter<'a> {
    pub fn new(facts: &'a Facts<'a>, layout: Layout) -> Emitter<'a> {
        let mut weights = Weights::default();
        let function = &facts.functions[0];
        Emitter {
            layout,
            out: Vec::new(),
            error: None,
            function_labels: facts.functions.iter().map(|_| weights.label()).collect(),
            tables: IndexMap::new(),
            stop: weights.label(),
            is_stop_used: false,
            stop_weight: 0.0,
            once: FxHashSet::default(),
            fills: 0,
            positions: FxHashMap::default(),
            function,
            name: Name::default(),
            block_labels: Vec::new(),
            flow: (0, 1.0),
            pending: Vec::new(),
            redirects: Vec::new(),
            copies: Vec::new(),
            stops: Vec::new(),
            is_rotating: false,
            current: function.f.entry(),
            next: None,
            temporaries: 0,
            bound: None,
            bound_at_start: Vec::new(),
            fused: FxHashSet::default(),
            slot: 0,
            slot_at_start: Vec::new(),
            left: None,
            shifted: Vec::new(),
            weights,
            facts,
        }
    }

    // Small helpers.

    pub fn emit(&mut self, line: Line) {
        self.out.push(line.into());
    }

    pub fn place_label(&mut self, label: Label) {
        self.out.push(Item::Label(label));
    }

    /// Emits a line of tokens.
    fn line<const N: usize>(&mut self, tokens: [Name; N]) {
        self.emit(Line::plain(tokens.to_vec()));
    }

    fn set(&mut self, dest: Name, value: Name) {
        self.emit(Line::set(dest, value));
    }

    fn op(&mut self, kind: &str, dest: Name, a: Name, b: Name) {
        self.line(["op".into(), kind.into(), dest, a, b]);
    }

    fn read(&mut self, dest: Name, target: Name, address: Name) {
        self.line(["read".into(), dest, target, address]);
    }

    pub fn write(&mut self, value: Name, target: Name, address: Name) {
        self.line(["write".into(), value, target, address]);
    }

    fn lookup(&mut self, category: Name, dest: Name, index: Name) {
        self.line(["lookup".into(), category, dest, index]);
    }

    fn sensor(&mut self, dest: Name, from: Name, property: Name) {
        self.line(["sensor".into(), dest, from, property]);
    }

    fn jump_if(&mut self, label: Label, cmp: Cmp, x: Name, y: Name) {
        self.emit(Line::jump_if(label, cmp, x, y));
    }

    fn temporary(&mut self) -> Name {
        self.temporaries += 1;
        Name::new(format!("_t{}", self.temporaries - 1))
    }

    /// The variable of a value, if it has one: nothing reads one that doesn't.
    fn named(&self, v: ValueId) -> Option<Name> {
        self.function.names[v.index()]
    }

    fn variable(&self, v: ValueId) -> Name {
        self.named(v).expect("a value that is read has a name")
    }

    fn fail(&mut self, error: CodegenError) {
        self.error.get_or_insert(error);
    }

    /// The token of an operand.
    pub fn operand(&mut self, x: Operand) -> Name {
        match x {
            Operand::Value(v) => {
                if let Some(link) = self.function.links.get(&v) {
                    return *link;
                }
                let name = self.variable(v);
                if self.bound == Some(name) {
                    "@unit".into() // the bound unit itself (MINDUSTRY.md W5)
                } else {
                    name
                }
            }
            Operand::Const(Const::Bool(x)) => integer(u8::from(x)),
            Operand::Const(Const::Variant { number, .. }) => {
                self.number(Number::Int(number.into()))
            }
            Operand::Const(Const::Str(text)) => {
                if text.contains('\r') {
                    self.fail(CodegenError::Invalid(format!(
                        "MLOG string literals cannot contain carriage returns: {text:?}"
                    )));
                }
                Name::new(quoted(&text))
            }
            Operand::Const(Const::Number(x)) => self.number(x),
            // MLOG's null (MINDUSTRY.md W5).
            Operand::Undef(_) => "null".into(),
            Operand::Symbol(name, _) if name == "null" => name,
            Operand::Symbol(name, _) => Name::new(format!("@{name}")),
        }
    }

    fn number(&mut self, constant: Number) -> Name {
        /// The literals of numbers this large, 2^63, don't read back.
        const LONG: f64 = 9_223_372_036_854_775_808.0;
        let x = constant.to_f64();
        if !x.is_finite() || x.abs() >= LONG {
            self.fail(CodegenError::Unfit(format!(
                "the constant {constant} can't be written as an MLOG number literal \
                 (CODEGEN.md §2.1)"
            )));
            return integer(0);
        }
        if let Some(text) = number(x) {
            Name::new(text)
        } else {
            self.fail(CodegenError::Invalid(format!(
                "no MLOG literal reads back as exactly {}",
                float_text(x)
            )));
            integer(0)
        }
    }

    /// The name of a memory block, which the program's options give.
    pub fn block(&mut self, name: Name) -> Name {
        let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '.';
        let is_first = |c: char| c.is_ascii_alphabetic() || c == '_';
        if !name.starts_with(is_first) || !name.chars().all(is_word) {
            self.fail(CodegenError::Invalid(format!(
                "Invalid building name: '{name}'"
            )));
        } else if matches!(name.as_str(), "true" | "false" | "null") {
            self.fail(CodegenError::Invalid(format!(
                "building name '{name}' is a reserved MLOG constant"
            )));
        }
        name
    }

    fn return_variable(&self, function: Name) -> Name {
        Name::new(format!("_ret{}", self.facts.number(function)))
    }

    /// Jumps to `stop` if `x cmp y`.
    fn stop_if(&mut self, cmp: Cmp, x: Name, y: Name) {
        self.is_stop_used = true;
        // A stack that overflows, or an index out of range, never happens by the
        // estimate, unless the jump is sure to be taken (G11).
        if surely_holds(cmp, x, y) {
            self.stops.push(self.flow);
        }
        self.jump_if(self.stop, cmp, x, y);
    }

    /// Jumps to `stop` if `x` is `null`.
    fn stop_if_null(&mut self, x: Name) {
        self.is_stop_used = true;
        let test = Test {
            cmp: Comparison::Strict,
            x,
            y: "null".into(),
        };
        self.emit(Line::jump(self.stop, Some(test)));
    }

    /// Copies that happen at once (G5).
    fn parallel_copy(&mut self, pairs: Vec<(Name, Name)>) {
        let mut pending = pairs;
        pending.retain(|(d, s)| s != d);
        while !pending.is_empty() {
            let free = (0..pending.len()).find(|n| {
                let mut others = pending.iter().enumerate().filter(|(k, _)| k != n);
                others.all(|(_, (_, s))| *s != pending[*n].0)
            });
            if let Some(n) = free {
                let (d, s) = pending.remove(n);
                self.set(d, s);
            } else {
                let (d, _) = pending[0];
                let t = self.temporary();
                self.set(t, d);
                for (_, s) in &mut pending {
                    if *s == d {
                        *s = t;
                    }
                }
            }
        }
    }

    // Functions.

    /// Emits a function: the entry function's name is empty.
    pub fn function(&mut self, name: Name) {
        let number = self.facts.number(name);
        self.function = &self.facts.functions[number];
        self.name = name;
        if number > 0 {
            self.place_label(self.function_labels[number]);
        }
        let blocks = self.function.f.block_count();
        self.bound_at_start = self.bound_at_starts();
        self.slot_at_start = self.slots_at_starts();
        self.block_labels = vec![Label::GONE; blocks];
        self.fused.clear();
        let order = self.function.order(self.layout.nested);
        for b in order {
            self.block_labels[b.index()] = self.weights.label();
        }
        for (n, b) in order.iter().enumerate() {
            self.current = *b;
            self.next = order.get(n + 1).copied();
            self.place_label(self.block_labels[b.index()]);
            self.flow = (b.index(), 1.0);
            if !self.function.absorbed[b.index()] {
                self.block_code(*b);
            }
        }
        // Each line weighs as often as it runs.
        let has_redirects = !self.redirects.is_empty();
        let runs = self.solved();
        debug_assert!(self.hands_out_its_runs());
        debug_assert!(has_redirects || self.copies_share_the_headers_runs(&runs));
        for b in order {
            let label = self.block_labels[b.index()];
            self.weights.set(label, runs[b.index()]);
        }
        for (label, (node, factor)) in self.pending.drain(..) {
            self.weights.set(label, runs[node] * factor);
        }
        self.stop_weight += sum(self
            .stops
            .drain(..)
            .map(|(node, factor)| runs[node] * factor));
        self.copies.clear();
    }

    /// How often each block, and each loop test copied to the bottom (G4), runs:
    /// the estimate's frequencies, solved again along the edges as they were
    /// emitted (G11). A copy takes its back edge from the header, with the
    /// header's chances; a jump past a branch it settles takes its chance to
    /// where it goes.
    fn solved(&mut self) -> Vec<f64> {
        let runs = &self.function.runs;
        if self.copies.is_empty() && self.redirects.is_empty() {
            return runs.clone();
        }
        let of = |b: BlockId| {
            let chances = self.function.chances[b.index()].iter();
            chances.map(|(s, p)| (s.index(), *p)).collect()
        };
        let blocks = (0..self.function.chances.len()).map(|b| of(BlockId::from(b)));
        let copies = self.copies.iter().map(|copy| of(copy.header));
        let mut chances: Vec<Vec<(Node, f64)>> = blocks.chain(copies).collect();
        let latches = self.copies.iter().enumerate();
        let latches = latches.map(|(k, copy)| {
            let new = self.function.chances.len() + k;
            (copy.latch, copy.header.index(), new, copy.chance)
        });
        let redirects = self.redirects.drain(..);
        let redirects = redirects.map(|r| (r.source, r.old.index(), r.new.index(), r.chance));
        for (source, old, new, chance) in latches.chain(redirects) {
            let row = &mut chances[source];
            if let Some(at) = row.iter().position(|(n, _)| *n == old) {
                row[at].1 -= chance;
                if row[at].1 <= 1e-12 {
                    row.remove(at);
                }
            }
            match row.iter_mut().find(|(n, _)| *n == new) {
                Some((_, p)) => *p += chance,
                None => row.push((new, chance)),
            }
        }
        let order = self.function.order(self.layout.nested);
        let copies = runs.len()..chances.len();
        let nodes: Vec<Node> = order.iter().map(|b| b.index()).chain(copies).collect();
        let entry = order[0].index();
        solve(&nodes, &chances, entry, runs[entry])
    }

    /// Whether the lines of each block's edges run, all told, no more often than
    /// the block: a jump straight to a block's label has no lines of its own.
    fn hands_out_its_runs(&self) -> bool {
        let mut handed: IndexMap<Node, f64> = IndexMap::new();
        for (_, (node, factor)) in &self.pending {
            *handed.entry(*node).or_default() += factor;
        }
        handed.values().all(|total| *total <= 1.0 + 1e-9)
    }

    /// Whether each loop header and its copies at the bottom run, all told, as
    /// often as the header did before it was copied (G4).
    fn copies_share_the_headers_runs(&self, runs: &[f64]) -> bool {
        let first = self.function.chances.len();
        self.copies.iter().all(|of| {
            let header = of.header.index();
            let copies = self.copies.iter().enumerate();
            let mine = copies.filter(|(_, copy)| copy.header == of.header);
            let total = runs[header] + sum(mine.map(|(k, _)| runs[first + k]));
            let before = self.function.runs[header];
            (total - before).abs() <= 2.0 * (1.0 - MAX_CYCLIC) * before.max(1.0)
        })
    }

    /// The code after every function that jumps reach: tables, then `stop`.
    pub fn stop_code(&mut self) -> usize {
        self.weights.set(self.stop, self.stop_weight);
        self.place_label(self.stop);
        if self.facts.program.helper {
            // The processor waiting for this one stops too (CALLS.md C7).
            self.set(crate::calls::remote::CALL.into(), integer(-1));
        }
        self.line(["stop".into()]);
        1 + usize::from(self.facts.program.helper)
    }
}
