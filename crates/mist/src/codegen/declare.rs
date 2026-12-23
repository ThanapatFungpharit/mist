//! Naming the variables of keyed arrays, so that `read` and `write` find them
//! by name (CODEGEN.md G7, G16; STORAGE.md §8.3), and the block that runs only
//! on the first run.

use std::sync::Arc;

use rustc_hash::FxHashSet;

use super::emit::Emitter;
use super::facts::Facts;
use super::line::{Code, Item, Kind, Label, Line, Role, Weights};
use crate::intern::Name;
use crate::ir::*;
use crate::mlog::Cmp;
use crate::mlog::text::{coded, draw_operands, operands, quoted};

/// Set once the keyed declarations have run (MINDUSTRY.md §6).
const DECLARED: &str = "_decl";
/// The names a `draw triangle` holds.
const PER_LINE: usize = 6;

/// `draw triangle` lines that name `names`: they draw nothing before a
/// `drawflush`.
pub fn triangles(names: &[Name]) -> Vec<Item> {
    let line = |group: &[Name]| {
        let mut tokens = vec!["draw".into(), "triangle".into()];
        tokens.extend(group);
        tokens.resize(2 + PER_LINE, "0".into());
        Line::plain(tokens).with_role(Role::Declaration).into()
    };
    names.chunks(PER_LINE).map(line).collect()
}

/// The keyed names the program declares, in the order of the content tables.
pub fn declared_names(storage: &StorageInfo) -> Vec<Name> {
    let mut seen = FxHashSet::default();
    let mut names: Vec<Name> = (storage.content.values().flatten().copied())
        .filter(|n| storage.declared.contains(n) && seen.insert(*n))
        .collect();
    #[expect(clippy::iter_over_hash_type, reason = "sorted right after")]
    let mut others: Vec<Name> = {
        let mut others = Vec::new();
        for name in &storage.declared {
            if !seen.contains(name) {
                others.push(*name);
            }
        }
        others
    };
    others.sort_unstable();
    names.extend(others);
    names
}

/// The initialization of keyed arrays nothing else writes: stores of constants
/// to constant keys in the entry block of the program, each by its place there,
/// with the value and the name. Processor variables keep their values from run
/// to run, so these run once, in the first-run block with the declarations.
/// Memory blocks are left out: they outlive the program and other processors can
/// write them.
pub fn constant_inits(facts: &Facts<'_>) -> Vec<(usize, Operand, Name)> {
    let arrays = &facts.program.arrays;
    let main = &facts.functions[0];
    let entry = main.f.entry();
    if !main.predecessors[entry.index()].is_empty() {
        return Vec::new();
    }
    let keyed = |a: ArrayId| match arrays[a].layout {
        Some(Layout::Keyed { category, base }) => Some((category, base)),
        _ => None,
    };
    let mut found = Vec::new();
    // The layouts something else writes.
    let mut others = Vec::new();
    for (k, function) in facts.functions.values().enumerate() {
        for (b, block) in function.f.each_block() {
            for (n, i) in block.instrs.iter().enumerate() {
                match i {
                    Instr::CopyArray { dest, .. } => others.extend(keyed(*dest)),
                    Instr::Save { saved, .. } | Instr::Restore(saved) => {
                        others.extend(saved.arrays.iter().filter_map(|a| keyed(*a)));
                    }
                    Instr::Store { elem, value } => {
                        let Some(Instr::Key {
                            name,
                            array: Some(array),
                            ..
                        }) = function.elements.get(elem)
                        else {
                            continue;
                        };
                        let Some(layout) = keyed(*array) else {
                            continue;
                        };
                        match (name, value) {
                            (Operand::Const(Const::Str(name)), Operand::Const(_))
                                if k == 0 && b == entry =>
                            {
                                found.push((n, *value, *name, layout));
                            }
                            _ => others.push(layout),
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    let is_once = |name: Name| {
        found
            .iter()
            .filter(|(_, _, other, _)| *other == name)
            .count()
            == 1
    };
    (found.iter())
        .filter(|(_, _, name, layout)| !others.contains(layout) && is_once(*name))
        .map(|(n, value, name, _)| (*n, *value, *name))
        .collect()
}

impl Emitter<'_> {
    /// Emits the block that only the first run executes: later runs would draw
    /// the previous run's values (MINDUSTRY.md §6).
    pub fn first_run(
        &mut self,
        facts: &Facts<'_>,
        is_guarded: bool,
        declarations: Vec<Item>,
        inits: &[(usize, Operand, Name)],
    ) {
        let past = self.weights.label();
        let guard = Line::jump_if(past, Cmp::NotEqual, DECLARED.into(), "0".into());
        self.emit(guard.with_role(Role::Guard));
        if is_guarded {
            // Memory that keeps objects, or null: on another build, wait here
            // instead of running wrong (G9).
            let wait = self.weights.label();
            self.place_label(wait);
            let blocks = facts.storage.content.get(&Name::new("block"));
            let blocks = blocks.map_or(0, Vec::len).to_string();
            let count = "@blockCount".into();
            self.emit(Line::jump_if(wait, Cmp::NotEqual, count, Name::new(blocks)));
            for (codes, held) in &facts.texts {
                let text = Name::new(coded(codes.iter().copied()));
                self.emit(Line::set(*held, text));
            }
            for layout in &facts.storage.spans {
                for (k, block) in (layout.table_base..).zip(&layout.blocks) {
                    let (block, table) = (self.block(*block), self.block(layout.table));
                    self.write(block, table, Name::new(k.to_string()));
                }
            }
        }
        self.out.extend(declarations);
        for (n, value, name) in inits {
            let value = self.operand(*value);
            self.write(value, "@this".into(), Name::new(quoted(name)));
            self.once.insert(*n);
        }
        self.emit(Line::set(DECLARED.into(), "1".into()).with_role(Role::Done));
        self.place_label(past);
    }
}

/// How many operands the game reads for `line` that it writes none of, at the
/// end of the line: the two values of `jump … always`, the second operand of a
/// unary `op`, and what a `draw` leaves of its six. The game names every operand
/// of every line when it loads the program, used or not.
fn unused_operands(line: &Line) -> usize {
    match (&line.code, line.kind) {
        (Code::Jump { test: None, .. }, _) => 2,
        (Code::Plain(tokens), Kind::Op) if !line.is_rewritten => 5 - tokens.len(),
        (Code::Plain(tokens), Kind::Draw) if !line.is_rewritten => {
            PER_LINE - draw_operands(&tokens[1]).expect("a kind of draw")
        }
        _ => 0,
    }
}

/// The names a line declares: its variables. Return addresses and tables name
/// lines.
fn names_in(line: &Line) -> Vec<Name> {
    match &line.code {
        Code::Plain(tokens) => operands(tokens).collect(),
        Code::Jump { test, .. } => test.iter().flat_map(|t| [t.x, t.y]).collect(),
        _ => Vec::new(),
    }
}

/// Leaves out the `draw triangle` declarations of names other lines already
/// name, and puts the rest in operands lines leave unused.
///
/// With the declarations after the program (`unreached`), any line declares, as
/// the triangles there do without running (STORAGE.md §8.3). Otherwise only the
/// lines every run starts with, after the first-run block, before any line a jump
/// reaches or that reads or writes by name: they run before any access, as the
/// first-run triangles do (G7). When no triangle is left and the first-run block
/// holds nothing else, it goes, with its guard (MINDUSTRY.md §6).
pub fn declare_in_place(items: &mut Vec<Item>, names: &[Name], unreached: bool) {
    let has_role = |item: &Item, role| item.line().is_some_and(|line| line.role == role);
    let first_run = if unreached {
        None
    } else {
        first_run_block(items)
    };
    // The items whose lines may declare.
    let mut hosts: Vec<usize> = Vec::new();
    if unreached {
        hosts = (0..items.len())
            .filter(|k| items[*k].line().is_some() && !has_role(&items[*k], Role::Declaration))
            .collect();
    } else if let Some(block) = &first_run {
        // When the first run writes keyed names by key before these lines run,
        // those names stay declared in the block.
        let writes_by_key = |item: &Item| {
            item.line().is_some_and(|line| {
                line.kind == Kind::Write && !line.is_rewritten && line.tokens()[2] == "@this"
            })
        };
        if !items[block.clone()].iter().any(writes_by_key) {
            hosts = opening_lines(items, block.end + 1);
        }
    }
    let line = |k: &usize| items[*k].line().expect("a line");
    let named: FxHashSet<Name> = hosts.iter().flat_map(|k| names_in(line(k))).collect();
    let mut left: Vec<Name> = names
        .iter()
        .copied()
        .filter(|n| !named.contains(n))
        .collect();
    if left.len() == names.len() && hosts.iter().all(|k| unused_operands(line(k)) == 0) {
        return;
    }
    for k in hosts {
        let count = unused_operands(items[k].line().expect("a line")).min(left.len());
        if count > 0
            && let Item::Line(line) = &mut items[k]
        {
            Arc::make_mut(line).declares = left.drain(..count).collect();
        }
    }
    let is_plain = |item: &Item| item.line().is_some_and(|line| line.role == Role::None);
    let is_empty =
        left.is_empty() && first_run.is_some_and(|block| !items[block].iter().any(is_plain));
    let at = (items.iter()).position(|item| has_role(item, Role::Declaration));
    let at = at.expect("the declarations");
    items.retain(|item| !has_role(item, Role::Declaration));
    items.splice(at..at, triangles(&left));
    if is_empty {
        items.retain(|item| !has_role(item, Role::Guard) && !has_role(item, Role::Done));
    }
}

/// The items of the first-run block, from its guard up to the label past it.
fn first_run_block(items: &[Item]) -> Option<std::ops::Range<usize>> {
    let is_guard = |item: &Item| item.line().is_some_and(|line| line.role == Role::Guard);
    let start = items.iter().position(is_guard)?;
    let past = items[start].line()?.label()?;
    let end = (items.iter()).position(|item| matches!(item, Item::Label(l) if *l == past))?;
    Some(start..end)
}

/// The lines from item `start` on that open every run and still count as
/// declaring the names they name, before any access.
fn opening_lines(items: &[Item], start: usize) -> Vec<usize> {
    let referenced: FxHashSet<Label> = (items.iter())
        .filter_map(Item::line)
        .flat_map(Line::labels)
        .collect();
    let mut found = Vec::new();
    for (k, item) in items.iter().enumerate().skip(start) {
        match item {
            Item::Label(label) if referenced.contains(label) => break,
            Item::Label(_) => {}
            Item::Line(line) => {
                if !matches!(line.kind, Kind::Set | Kind::Op | Kind::Draw | Kind::Jump) {
                    break;
                }
                found.push(k);
                if line.is_jump() || names_in(line).iter().any(|t| *t == "@counter") {
                    break;
                }
            }
        }
    }
    found
}

/// Leaves out `set _vN x` when no line reads `_vN`, repeating until none is
/// left. A value's name is read only by the lines that name it (STORAGE.md §7),
/// so this looks at the whole program: an argument a callee never reads, such as
/// a unit it only controls (MINDUSTRY.md W5), or `set v @unit` when every use read
/// `@unit`.
pub fn drop_dead_copies(items: &mut [Item]) {
    loop {
        let mut read: FxHashSet<Name> = FxHashSet::default();
        for line in items.iter().filter_map(Item::line) {
            match &line.code {
                Code::Plain(tokens) if line.kind == Kind::Set => read.extend(&tokens[2..]),
                Code::Plain(tokens) => read.extend(&tokens[1..]),
                _ => read.extend(&line.uses),
            }
        }
        let is_dead = |item: &Item| {
            let set = item.line().and_then(Line::assignment);
            set.is_some_and(|(dest, _)| dest.starts_with("_v") && !read.contains(&dest))
        };
        let mut changed = false;
        for item in items.iter_mut().filter(|item| is_dead(item)) {
            *item = Item::Label(Label::GONE);
            changed = true;
        }
        if !changed {
            return;
        }
    }
}

/// A label after the program, for declarations that never run: they weigh
/// nothing, so tail duplication and the flow checks don't count them (G7).
pub fn unreached(weights: &mut Weights) -> Item {
    Item::Label(weights.weighed(0.0))
}
