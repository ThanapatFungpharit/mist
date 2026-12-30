//! The processor's text, and how the drawing is moved, once a program is lowered
//! (MINDUSTRY.md W12, W13): a `draw` block undoes what moved its drawing, and a text that
//! would show what was printed before it is reported.
//!
//! Lowering leaves two instructions of its own for this, and none is left after it.

use indexmap::IndexMap;

use super::super::nodes::*;
use crate::intern::Name;
use crate::semantics::catalog::operation;

/// Where the text of an operation starts, before what prints it.
pub const TEXT_START: &str = "text.start";
/// Where a `draw` block ends, before its `drawflush`: what moved the drawing is undone.
pub const UNMOVE: &str = "Canvas.unmove";
const RESET: &str = "Canvas.reset";

/// What may be so at some place of the program.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct State {
    /// Something was printed, and nothing has shown it yet.
    printed: bool,
    /// The drawing is moved, turned or scaled.
    moved: bool,
}

impl State {
    const ALL: State = State {
        printed: true,
        moved: true,
    };

    fn or(self, other: State) -> State {
        State {
            printed: self.printed || other.printed,
            moved: self.moved || other.moved,
        }
    }
}

/// What holds after a function if nothing holds before it, and if everything does. It is
/// `None` for one that isn't known to return.
type Summary = [Option<State>; 2];

/// What holds after a call, for what holds before it.
fn after_call([clear, set]: Summary, before: State) -> Option<State> {
    let (clear, set) = (clear?, set?);
    Some(State {
        printed: if before.printed { set } else { clear }.printed,
        moved: if before.moved { set } else { clear }.moved,
    })
}

type Summaries = IndexMap<Name, Summary>;

/// What holds after `i`, or `None` if nothing runs after it.
fn after(i: &Instr, mut state: State, summaries: &Summaries) -> Option<State> {
    match i {
        Instr::Call { function, .. } => return after_call(summaries[function], state),
        Instr::Mindustry { name, .. } => match name.as_str() {
            "print" => state.printed = true,
            "Canvas.translate" | "Canvas.scale" | "Canvas.rotate" => state.moved = true,
            RESET | UNMOVE => state.moved = false,
            name => {
                if let Some(op) = operation(name) {
                    state.printed = op.prints() || state.printed && !op.takes_printed();
                }
            }
        },
        _ => {}
    }
    Some(state)
}

/// What holds at the start of each block that runs, and where the function ends.
fn flow(f: &Function, entry: State, summaries: &Summaries) -> (Vec<Option<State>>, Option<State>) {
    let mut starts = vec![None; f.block_count()];
    let mut end: Option<State> = None;
    let mut open = Vec::from_iter(f.each_block().map(|(b, _)| b).next());
    for b in &open {
        starts[b.index()] = Some(entry);
    }
    while let Some(b) = open.pop() {
        let state = (f[b].instrs.iter())
            .try_fold(starts[b.index()].expect("a block that runs"), |state, i| {
                after(i, state, summaries)
            });
        let Some(state) = state else { continue };
        let last = &f[b].terminator;
        if matches!(last, Terminator::Return(_) | Terminator::End) {
            end = Some(end.unwrap_or_default().or(state));
        }
        for edge in last.edges() {
            let start = &mut starts[edge.target.index()];
            let joined = start.unwrap_or_default().or(state);
            if *start != Some(joined) {
                *start = Some(joined);
                open.push(edge.target);
            }
        }
    }
    (starts, end)
}

/// Undoes what moved the drawing at the end of each `draw` block, where something may
/// have, and notes the texts that may show what was printed before them.
pub fn settle(program: &mut Program) {
    let is_own = |i: &Instr| matches!(i, Instr::Mindustry { name, .. } if [TEXT_START, UNMOVE].contains(&name.as_str()));
    if !program.each_function().any(|f| f.instrs().any(is_own)) {
        return;
    }
    let summaries = summaries(program);
    // What may hold where each function starts, from every call that runs.
    let mut entries: IndexMap<Name, Option<State>> =
        program.functions.keys().map(|name| (*name, None)).collect();
    let mut main = State::default();
    loop {
        let before = (main, entries.clone());
        // The program starts again where it ends, and the text is still there.
        let (starts, end) = flow(&program.main, main, &summaries);
        main = main.or(end.unwrap_or_default());
        enter_calls(&program.main, &starts, &summaries, &mut entries);
        for (name, f) in &program.functions {
            if let Some(entry) = entries[name] {
                let (starts, _) = flow(f, entry, &summaries);
                enter_calls(f, &starts, &summaries, &mut entries);
            }
        }
        if before == (main, entries.clone()) {
            break;
        }
    }
    let mut notes = Vec::new();
    let place = String::from("the entry point");
    settle_function(&mut program.main, main, &summaries, &place, &mut notes);
    for (name, f) in &mut program.functions {
        let entry = entries[name].unwrap_or_default();
        let place = format!("function '{name}'");
        settle_function(f, entry, &summaries, &place, &mut notes);
    }
    program.notes.extend(notes);
}

fn summaries(program: &Program) -> Summaries {
    let mut summaries: Summaries = (program.functions.keys())
        .map(|name| (*name, [None; 2]))
        .collect();
    loop {
        let mut changed = false;
        for (name, f) in &program.functions {
            let of = |entry| flow(f, entry, &summaries).1;
            let found = [of(State::default()), of(State::ALL)];
            changed |= summaries[name] != found;
            summaries[name] = found;
        }
        if !changed {
            return summaries;
        }
    }
}

/// Adds what holds at each call in `f` to what may hold where its function starts.
fn enter_calls(
    f: &Function,
    starts: &[Option<State>],
    summaries: &Summaries,
    entries: &mut IndexMap<Name, Option<State>>,
) {
    for (b, block) in f.each_block() {
        let mut state = starts[b.index()];
        for i in &block.instrs {
            let Some(before) = state else { break };
            if let Instr::Call { function, .. } = i {
                let entry = &mut entries[function];
                *entry = Some(entry.unwrap_or_default().or(before));
            }
            state = after(i, before, summaries);
        }
    }
}

fn settle_function(
    f: &mut Function,
    entry: State,
    summaries: &Summaries,
    place: &str,
    notes: &mut Vec<String>,
) {
    let (starts, _) = flow(f, entry, summaries);
    let blocks: Vec<BlockId> = f.each_block().map(|(b, _)| b).collect();
    for b in blocks {
        let mut state = starts[b.index()];
        let mut shows_more = false;
        let instrs = std::mem::take(&mut f[b].instrs);
        for mut i in instrs {
            let before = state.unwrap_or_default();
            state = state.and_then(|state| after(&i, state, summaries));
            if let Instr::Mindustry { name, .. } = &mut i {
                match name.as_str() {
                    TEXT_START => {
                        shows_more = before.printed;
                        continue;
                    }
                    UNMOVE if !before.moved => continue,
                    UNMOVE => *name = Name::new(RESET),
                    own => {
                        let op = operation(own).filter(|op| op.text().is_some());
                        if let Some(op) = op.filter(|_| std::mem::take(&mut shows_more)) {
                            let note = format!(
                                "{place}: '{}' may show what was printed before it as well: put \
                                 that in its text, or show it first (MINDUSTRY.md W13)",
                                op.shown()
                            );
                            if !notes.contains(&note) {
                                notes.push(note);
                            }
                        }
                    }
                }
            }
            f[b].instrs.push(i);
        }
    }
}
