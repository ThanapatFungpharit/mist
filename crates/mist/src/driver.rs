//! The whole pipeline, source to MLOG (DOCS §7.1): the program is checked,
//! lowered and optimized once, then taken through the rest at several speed
//! levels, and with functions on helper processors.

use std::fmt;

use indexmap::IndexMap;
use rayon::prelude::*;
use rustc_hash::FxHashSet;

use crate::analysis::calls::CallGraph;
use crate::analysis::trial::try_out;
use crate::calls::placement::{Assignment, Estimator, numbered};
use crate::calls::remote::{
    Remote, acting, asks_controller, call_remotely, helper, offloadable, started,
};
use crate::calls::{
    FEW_CALLS, expand, extract_loops, movable, plan_calls, repeat_loops, room_for_calls, schedule,
};
use crate::codegen::{self, CodegenError, Connections, LIMIT, Output, count_lines, generate};
use crate::content::categories;
use crate::intern::Name;
use crate::ir::{self, Program};
use crate::opt::{carry, optimize};
use crate::processors::{Allocation, Helper};
use crate::semantics::{Analysis, check_files, check_source};
use crate::source::{Diagnostic, Rule, Sources};
use crate::storage::{self, StorageError, Tables, select_storage};
use crate::syntax::{ast, recovery::syntax_errors};

/// How to compile a program.
#[derive(Clone, Debug)]
pub struct Options {
    /// Memory blocks for arrays (STORAGE.md M4).
    pub memory: Vec<Name>,
    /// A memory block for the stack (CALLS.md C6).
    pub stack: Option<Name>,
    /// Pack `bool` arrays into bits wherever they can be (research/ARRAY-GAP.md
    /// D1).
    pub pack: bool,
    /// Choose storage by program size first, then steps (STORAGE.md M6).
    pub prefer_size: bool,
    /// Experimental `@counter` tables (STORAGE.md §5.7).
    pub tables: Option<Tables>,
    /// Put keyed-name declarations after the program (CODEGEN.md G7).
    pub declare_unreached: bool,
    /// Trade size for fewer executed instructions while the program fits (DOCS
    /// §8.1): inline every non-recursive function and unroll loops with a
    /// constant trip count. Without it, only size-neutral inlining (C2).
    pub speed: bool,
    /// Compile the whole program as if inside an `unsafe` block: no index is
    /// checked at run time (SEMANTICS.md S20).
    pub is_unsafe: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            memory: Vec::new(),
            stack: None,
            pack: false,
            prefer_size: false,
            tables: None,
            declare_unreached: true,
            speed: true,
            is_unsafe: false,
        }
    }
}

/// Why a program doesn't compile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompileError {
    /// The source doesn't parse: every place where it doesn't (SEMANTICS.md S15).
    Syntax(Vec<Diagnostic>),
    /// What the checker found (SEMANTICS.md S15).
    Source(Vec<Diagnostic>),
    /// The options don't go with the program.
    Invalid(String),
    /// No storage was found for an array or the stack.
    Storage(StorageError),
    /// The program can't be written as MLOG for a processor.
    Codegen(CodegenError),
}

impl CompileError {
    /// Where the docs give the rule that a program breaks as a whole.
    pub fn rule(&self) -> Option<Rule> {
        match self {
            CompileError::Syntax(errors) | CompileError::Source(errors) => {
                errors.first().map(|e| e.rule)
            }
            CompileError::Invalid(_) | CompileError::Codegen(CodegenError::Invalid(_)) => None,
            CompileError::Storage(_) => Some("STORAGE.md §5"),
            CompileError::Codegen(CodegenError::Unfit(_)) => Some("DOCS.md §8.1"),
        }
    }

    /// Whether a smaller program could compile.
    fn is_unfit(&self) -> bool {
        matches!(self, CompileError::Codegen(CodegenError::Unfit(_)))
    }
}

impl fmt::Display for CompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CompileError::Syntax(errors) | CompileError::Source(errors) => {
                for (n, e) in errors.iter().enumerate() {
                    if n > 0 {
                        f.write_str("\n")?;
                    }
                    e.fmt(f)?;
                }
                Ok(())
            }
            CompileError::Invalid(message) => f.write_str(message),
            CompileError::Storage(e) => e.fmt(f),
            CompileError::Codegen(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for CompileError {}

impl From<StorageError> for CompileError {
    fn from(e: StorageError) -> CompileError {
        CompileError::Storage(e)
    }
}

impl From<CodegenError> for CompileError {
    fn from(e: CodegenError) -> CompileError {
        CompileError::Codegen(e)
    }
}

/// A compiled program.
#[derive(Clone, Debug)]
pub struct Compiled {
    /// The program as planned, right before code generation.
    pub program: Program,
    pub output: Output,
    /// What in the source is allowed, but hardly what was meant (GRAMMAR.md D9).
    pub warnings: Vec<Diagnostic>,
}

/// How far a program trades size for speed.
#[derive(Clone, Copy, Debug)]
struct Level {
    /// Whether to inline every function that isn't recursive.
    inline_all: bool,
    /// How many IR instructions unrolling may add.
    budget: usize,
}

/// Fastest first: the first that fits a processor is kept (DECISIONS.md V8).
const SPEED_LEVELS: [Level; 8] = {
    const fn inlined(budget: usize) -> Level {
        let inline_all = true;
        Level { inline_all, budget }
    }
    [
        inlined(4000),
        inlined(2000),
        inlined(1500),
        inlined(1000),
        inlined(500),
        inlined(150),
        inlined(0),
        SMALLEST,
    ]
};

/// The only level without speed trades.
const SMALLEST: Level = Level {
    inline_all: false,
    budget: 0,
};

/// How many instructions a program may have with jump tables at its array
/// accesses, the most first: the first that fits is compared, by the estimate
/// (CODEGEN.md G11), with the program without tables. Tail duplication uses the
/// lines left.
const TABLE_ROOMS: [usize; 3] = [950, 700, 450];

/// A program of this many lines is short of them: tail duplication and jump
/// tables had more to spend lines on.
const FULL: usize = 900;

/// How many other speed levels are finished then.
const OTHER_LEVELS: usize = 2;

/// A level whose program is estimated to run this many times the finished one's
/// instructions isn't finished: tail duplication seldom saves half.
const HOPELESS: f64 = 2.0;

/// Another speed level is taken where the estimate is below this share of the
/// first one's: levels differ in the loops the estimate guesses about. So are
/// jump tables whose arms end with a branch, against the program without.
const CLEARLY: f64 = 0.95;

/// Compiles Mist source to MLOG.
pub fn compile(source: &str, options: &Options) -> Result<Output, CompileError> {
    compile_program(source, options).map(|compiled| compiled.output)
}

/// [`compile_program`], for a program that may import modules (GRAMMAR.md D28). They are
/// in `sources` afterwards, for the errors in them.
pub fn compile_files(sources: &mut Sources, options: &Options) -> Result<Compiled, CompileError> {
    let checked = check_files(sources);
    compile_checked(sources.main(), checked, options)
}

/// [`compile`], also returning the program as planned. The fastest speed level
/// whose program fits a processor is kept. With helpers
/// (`processors { … }`, GRAMMAR.md D30), functions are placed on helpers where that runs the program in
/// fewer ticks, or where it makes it fit (CALLS.md C8).
pub fn compile_program(source: &str, options: &Options) -> Result<Compiled, CompileError> {
    compile_checked(source, check_source(source), options)
}

fn compile_checked(
    source: &str,
    checked: Result<(ast::Program, Analysis), Diagnostic>,
    options: &Options,
) -> Result<Compiled, CompileError> {
    let (program, analysis) =
        checked.map_err(|e| CompileError::Syntax(syntax_errors(source, e)))?;
    if !analysis.is_ok() {
        return Err(CompileError::Source(analysis.errors));
    }
    let mut base = ir::lower(&program, &analysis, options.is_unsafe);
    optimize(&mut base);
    let mut compiled = match &analysis.allocation {
        Some(allocation) if !allocation.helpers.is_empty() => {
            with_helpers(&base, options, allocation)
        }
        _ => fastest(&base, options),
    }?;
    compiled.warnings = program.warnings;
    compiled.warnings.extend(analysis.warnings);
    let place = |w: &Diagnostic| (w.span.file, w.span.start);
    compiled.warnings.sort_by_key(place);
    Ok(compiled)
}

/// A program that fits, before tail duplication.
struct Draft {
    program: Program,
    estimate: f64,
}

/// The program of the fastest speed level that fits (DECISIONS.md V8).
fn fastest(base: &Program, options: &Options) -> Result<Compiled, CompileError> {
    let levels = if options.speed {
        &SPEED_LEVELS[..]
    } else {
        &[SMALLEST]
    };
    let quick = |levels: &[Level]| -> Vec<Result<Vec<Draft>, CompileError>> {
        let drafts = levels.par_iter().map(|level| drafts(base, options, *level));
        drafts.collect()
    };
    // The first level that fits. Most programs fit at the fastest; past it, the
    // others are compiled at once.
    let is_unfit =
        |x: &Result<Vec<Draft>, CompileError>| x.as_ref().is_err_and(CompileError::is_unfit);
    let mut outcomes = quick(&levels[..1]);
    if is_unfit(&outcomes[0]) {
        outcomes.extend(quick(&levels[1..]));
    }
    let last = outcomes.len() - 1;
    let n = outcomes.iter().position(|x| !is_unfit(x)).unwrap_or(last);
    let mut later = outcomes.split_off(n + 1);
    let first = outcomes.pop().expect("a level")?;
    let mut seen: FxHashSet<String> = first.iter().map(printed).collect();
    let (chosen, is_full) = best(first, options)?;
    if !is_full {
        return Ok(chosen);
    }
    // Lines are short, for the program chosen or for one it was better than: a level
    // that unrolls less may leave room for something that saves more. The next ones
    // that give another program are finished too,
    // and the estimate chooses among those that also fill the processor: against
    // a short program it compares guesses about loops.
    if later.is_empty() {
        later = quick(&levels[n + 1..]);
    }
    let mut others: Vec<Draft> = Vec::new();
    let mut taken = 0;
    for mut drafts in later.into_iter().flatten() {
        if taken == OTHER_LEVELS {
            break;
        }
        let texts: Vec<String> = drafts.iter().map(printed).collect();
        let mut is_new = texts.iter().map(|text| !seen.contains(text));
        drafts.retain(|_| is_new.next().expect("a text for each draft"));
        seen.extend(texts);
        // All of them: what looks slowest before tail duplication may save the
        // most by it.
        drafts.retain(|d| d.estimate <= HOPELESS * chosen.output.estimate);
        taken += usize::from(!drafts.is_empty());
        others.extend(drafts);
    }
    let finished: Vec<Result<Compiled, CompileError>> = (others.into_par_iter())
        .map(|draft| finish(draft, options))
        .collect();
    let mut kept = chosen;
    let mut estimate = kept.output.estimate;
    for other in finished {
        let other = other?;
        let own = other.output.estimate * (1.0 / CLEARLY);
        if other.output.lines >= FULL && own < estimate {
            (kept, estimate) = (other, own);
        }
    }
    Ok(kept)
}

fn printed(draft: &Draft) -> String {
    ir::printer::program(&draft.program)
}

/// The programs of `level` that fit before tail duplication, with and without
/// the bodies of counted loops repeated (OPTIMIZE.md O21), or why none does: the
/// copies take lines that jump tables and tail duplication may spend better.
fn drafts(base: &Program, options: &Options, level: Level) -> Result<Vec<Draft>, CompileError> {
    let mut plain = base.clone();
    let budget = expand(&mut plain, level.inline_all, level.budget);
    let mut repeated = plain.clone();
    repeat_loops(&mut repeated, budget, true);
    repeat_loops(&mut plain, budget, false);
    let text = ir::printer::program;
    let mut made = vec![repeated];
    if text(&plain) != text(&made[0]) {
        made.push(plain);
    }
    let each: Vec<Result<Vec<Draft>, CompileError>> = (made.into_par_iter())
        .map(|mut prepared| {
            schedule(&mut prepared, &FxHashSet::default());
            with_tables(&prepared, options)
        })
        .collect();
    let mut drafts = Vec::new();
    let mut error = None;
    for each in each {
        match each {
            Ok(own) => drafts.extend(own),
            Err(e) if e.is_unfit() => error = Some(e),
            Err(e) => return Err(e),
        }
    }
    match error {
        Some(e) if drafts.is_empty() => Err(e),
        _ => Ok(drafts),
    }
}

/// `prepared` where it fits before tail duplication, with and without jump
/// tables, or why it doesn't.
fn with_tables(prepared: &Program, options: &Options) -> Result<Vec<Draft>, CompileError> {
    let mut drafts: Vec<Draft> = Vec::new();
    let mut error = None;
    let rooms = if options.speed { &TABLE_ROOMS[..] } else { &[] };
    for room in rooms.iter().copied().chain([0]) {
        let mut made: Vec<Program> = Vec::new();
        // Whether a table's arms may end with the block's branch.
        let choices: &[bool] = if room > 0 { &[true, false] } else { &[false] };
        for branches in choices {
            // The arms fit already.
            let is_drafted = (drafts.iter()).any(|d| (d.program.branched > 0) == *branches);
            // Without a branch in an arm, both are the same program.
            let is_same = made.first().is_some_and(|p| p.branched == 0);
            if !(room > 0 && is_drafted || is_same) {
                let plan = |carries| planned(prepared.clone(), options, room, *branches, carries);
                let carried = plan(options.speed)?;
                let other = carried.carried.then(|| plan(false)).transpose()?;
                made.extend([carried].into_iter().chain(other));
            }
        }
        let is_last = made.iter().any(|p| p.split == 0);
        let quick = codegen::Options {
            declare_unreached: options.declare_unreached,
            duplicate: false,
        };
        if options.speed {
            made.par_iter_mut().for_each(try_out);
        }
        let outputs: Vec<Result<Output, CodegenError>> = (made.par_iter())
            .map(|program| generate(program, quick))
            .collect();
        for (program, output) in made.into_iter().zip(outputs) {
            match output {
                Ok(output) => drafts.push(Draft {
                    program,
                    estimate: output.estimate,
                }),
                Err(e @ CodegenError::Unfit(_)) => error = Some(e),
                Err(e) => return Err(e.into()),
            }
        }
        if is_last {
            break;
        }
    }
    match error {
        Some(e) if drafts.is_empty() => Err(e.into()),
        _ => Ok(drafts),
    }
}

/// `program` with its arrays stored and its calls planned. It may have `split`
/// instructions with jump tables at array accesses (STORAGE.md §5.9), 0 for no
/// table; `branches` says whether a table's arms may end with a branch, and `carries`
/// whether elements are reused on other laps and ways (OPTIMIZE.md O26).
fn planned(
    program: Program,
    options: &Options,
    split: usize,
    branches: bool,
    carries: bool,
) -> Result<Program, CompileError> {
    // Whether the stack, if there is one, shares the content categories with arrays.
    let is_keyed = options.stack.is_none() && !CallGraph::new(&program).recursive.is_empty();
    let mut how = storage::Options {
        memory: options.memory.clone(),
        pack: options.pack,
        prefer_size: options.prefer_size,
        tables: options.tables,
        split,
        branches,
        stacked: is_keyed,
        ..storage::Options::default()
    };
    let placed = |how: &storage::Options| {
        let mut program = program.clone();
        select_storage(&mut program, how)?;
        if carries && carry(&mut program) {
            optimize(&mut program);
            program.carried = true;
        }
        plan_calls(&mut program, options.stack).map(|()| program)
    };
    let mut best = placed(&how);
    // How many calls the stack holds, where that is only a few: 0 without a place for it.
    let few = |placed: &Result<Program, StorageError>| match placed {
        Ok(program) => room_for_calls(program).filter(|calls| *calls < FEW_CALLS),
        Err(_) => Some(0),
    };
    // Arrays may be keyed in every category, or leave only a small one for the stack.
    for category in categories() {
        let Some(calls) = few(&best).filter(|_| is_keyed) else {
            break;
        };
        how.reserved = Some(category);
        let other = placed(&how);
        if other.is_ok() && (best.is_err() || few(&other).is_none_or(|more| more > calls)) {
            best = other;
        }
    }
    Ok(best?)
}

/// `draft`, with tail duplication.
fn finish(draft: Draft, options: &Options) -> Result<Compiled, CompileError> {
    let how = codegen::Options {
        declare_unreached: options.declare_unreached,
        duplicate: true,
    };
    let output = generate(&draft.program, how)?;
    Ok(Compiled {
        program: draft.program,
        output,
        warnings: Vec::new(),
    })
}

/// The best of `drafts`, finished, and whether any of them fills the processor. Arms that end with a branch take lines from
/// tail duplication, and a program without them may keep a `select` they lose.
fn best(drafts: Vec<Draft>, options: &Options) -> Result<(Compiled, bool), CompileError> {
    let finished: Vec<Result<Compiled, CompileError>> = (drafts.into_par_iter())
        .map(|draft| finish(draft, options))
        .collect();
    let finished = finished.into_iter().collect::<Result<Vec<_>, _>>()?;
    let is_full = finished.iter().any(|x| x.output.lines >= FULL);
    let rank = |x: &Compiled| {
        let share = if x.program.branched > 0 { CLEARLY } else { 1.0 };
        x.output.estimate / share
    };
    let best = finished
        .into_iter()
        .min_by(|a, b| rank(a).total_cmp(&rank(b)));
    Ok((best.expect("a draft"), is_full))
}

/// Whether the program for `base` has more than `limit` lines at `level`, without jump
/// tables and tail duplication. One that can't compile isn't too large.
fn is_larger(base: &Program, options: &Options, level: Level, limit: usize) -> bool {
    let mut program = base.clone();
    let budget = expand(&mut program, level.inline_all, level.budget);
    repeat_loops(&mut program, budget, false);
    schedule(&mut program, &FxHashSet::default());
    let how = codegen::Options {
        declare_unreached: options.declare_unreached,
        duplicate: false,
    };
    planned(program, options, 0, false, false)
        .is_ok_and(|program| count_lines(&program, how).is_ok_and(|lines| lines > limit))
}

/// Whether the program has far too many lines at every speed level. Inlining may save
/// most of a program, where calls give constants that decide its branches; what
/// [`fastest`] tries besides may save a little.
fn is_hopeless(base: &Program, options: &Options) -> bool {
    let levels = if options.speed {
        &SPEED_LEVELS[..]
    } else {
        &[SMALLEST]
    };
    (levels.par_iter()).all(|level| is_larger(base, options, *level, LIMIT * 5 / 4))
}

/// A program and the functions of it that may go to its helpers.
struct Parts<'a> {
    /// The program as it is without helpers.
    whole: &'a Program,
    /// The program with its `loops` as functions.
    base: &'a Program,
    /// The functions made of loops (CALLS.md C14).
    loops: Vec<Name>,
    helpers: &'a [Helper],
    /// Those that only calculate, then `actors`, each the largest first.
    candidates: Vec<Name>,
    /// Those that act on a unit (CALLS.md C7).
    actors: Vec<Name>,
}

impl Parts<'_> {
    fn is_acting(&self, assignment: &Assignment) -> bool {
        (self.actors.iter()).any(|name| assignment.contains_key(name))
    }

    /// The main processor's program with functions placed so, and where it calls each.
    fn main(&self, assignment: &Assignment) -> (Program, IndexMap<Name, Remote>) {
        let mut order = self.candidates.clone();
        if self.is_acting(assignment) {
            // Every line counts, and what acts has taken calculations along.
            let started = started(self.base, |name| assignment.contains_key(&name));
            order.retain(|name| started.contains(name));
        }
        let remotes = numbered(assignment, self.helpers, &order);
        if remotes.is_empty() {
            return (self.whole.clone(), remotes);
        }
        let mut program = self.base.clone();
        call_remotely(&mut program, &remotes);
        // Before inlining, a pure call is one instruction and moves past the
        // waits; inlined, it would be blocks of its own.
        let free = movable(&program);
        schedule(&mut program, &free);
        self.put_back(&mut program);
        (program, remotes)
    }

    /// The program of a helper that runs `functions`.
    fn helper(&self, functions: &[Name]) -> Program {
        let mut program = helper(self.base.clone(), functions);
        self.put_back(&mut program);
        program
    }

    /// Has the loops that `program` runs itself inlined where they were.
    fn put_back(&self, program: &mut Program) {
        for name in &self.loops {
            if let Some(f) = program.functions.get_mut(name) {
                f.inline = true;
            }
        }
    }

    /// The functions that helper `h` runs, by their numbers there.
    fn jobs(&self, remotes: &IndexMap<Name, Remote>, h: usize) -> Vec<Name> {
        let mut own: Vec<(usize, Name)> = (remotes.iter())
            .filter(|(_, r)| r.processor == *self.helpers[h].name)
            .map(|(name, r)| (r.number, *name))
            .collect();
        own.sort_by_key(|(number, _)| *number);
        own.into_iter().map(|(_, name)| name).collect()
    }

    /// Small functions of helper `h`, whose program is too large, that the main
    /// processor has room for, such that both programs then fit.
    fn spared(
        &self,
        assignment: &Assignment,
        h: usize,
        options: &Options,
        alone: &Options,
    ) -> Option<Vec<Name>> {
        let mut left = assignment.clone();
        let mut spared = Vec::new();
        let own = self.jobs(&self.main(assignment).1, h);
        // The smallest first: calling one from afar may take more than it does.
        let small = self.candidates.iter().rev().filter(|c| own.contains(c));
        let (acts, calculates): (Vec<Name>, Vec<Name>) =
            small.partition(|name| self.actors.contains(name));
        for name in calculates.into_iter().chain(acts) {
            left.shift_remove(&name);
            let (main, remotes) = self.main(&left);
            let own = self.jobs(&remotes, h);
            if own.is_empty() || is_larger(&main, options, SMALLEST, LIMIT) {
                left.insert(name, h);
                continue;
            }
            spared.push(name);
            if !is_larger(&self.helper(&own), alone, SMALLEST, LIMIT) {
                return Some(spared);
            }
        }
        None
    }
}

/// Places functions on the helpers (CALLS.md C8): first every move the tick
/// estimate takes, then, while the program doesn't fit, the largest function
/// left, each to the helper where it costs the fewest ticks: those that only
/// calculate, then those that act on a unit. A helper that doesn't fit hands its
/// largest function to another. With no other left to try, and unit code in the program, it
/// gives back small functions that the program has room for, or else its largest.
fn with_helpers(
    base: &Program,
    options: &Options,
    allocation: &Allocation,
) -> Result<Compiled, CompileError> {
    let Allocation { main, helpers } = allocation;
    let taken = |name: &str| {
        options
            .memory
            .iter()
            .chain(&options.stack)
            .any(|b| *b == name)
    };
    if let Some(h) = helpers.iter().find(|h| taken(&h.name)) {
        return Err(CompileError::Invalid(format!(
            "'{}' is a helper processor (CALLS.md C8), so it can't also be a memory block",
            h.name
        )));
    }
    let whole = base;
    let mut base = whole.clone();
    let loops = extract_loops(&mut base);
    let base = &base;
    let estimator = Estimator::new(base, helpers, *main);
    let candidates = offloadable(base);
    let mut assignment = estimator.fastest(&candidates, &loops);
    let actors = acting(base);
    let parts = Parts {
        whole,
        base,
        loops,
        helpers,
        candidates: [candidates, actors.clone()].concat(),
        actors,
    };
    let (candidates, actors) = (&parts.candidates, &parts.actors);
    let alone = Options {
        memory: Vec::new(),
        stack: None,
        ..options.clone()
    };
    // The helpers that had no room for a function.
    let mut refused: FxHashSet<(Name, usize)> = FxHashSet::default();
    // The functions that no helper has room for.
    let mut back: FxHashSet<Name> = FxHashSet::default();
    'placing: loop {
        let is_acting = parts.is_acting(&assignment);
        let (program, remotes) = parts.main(&assignment);
        let mut left =
            (candidates.iter()).filter(|c| !assignment.contains_key(*c) && !back.contains(*c));
        let next = left.next();
        // Compiling at every speed level takes long, and unit code may take many
        // rounds. Before it moves, only what surely doesn't fit is skipped.
        let is_skipped = || {
            if is_acting {
                is_larger(&program, options, SMALLEST, LIMIT)
            } else {
                !actors.is_empty() && is_hopeless(&program, options)
            }
        };
        let to_any = |name: Name| {
            let to = estimator.cheapest_helper(&assignment, name, actors.contains(&name), |_| true);
            to.expect("a helper")
        };
        if let Some(name) = next
            && is_skipped()
        {
            let to = to_any(*name);
            assignment.insert(*name, to);
            continue;
        }
        let mut compiled = match fastest(&program, options) {
            Err(CompileError::Codegen(CodegenError::Unfit(e))) => {
                let Some(name) = next else {
                    let why = if candidates.is_empty() {
                        "no function could move to a helper processor: each must touch \
                         nothing but its scalar arguments and the unit it is given"
                            .to_owned()
                    } else {
                        format!("not even with {} function(s) on helpers", assignment.len())
                    };
                    let asks = if asks_controller(base) {
                        "; functions that command a unit stay, as the program reads \
                         '@controller', which would be the helper"
                    } else {
                        ""
                    };
                    let message = format!("{e}\n{why}{asks} (CALLS.md C8)");
                    return Err(CodegenError::Unfit(message).into());
                };
                let to = to_any(*name);
                assignment.insert(*name, to);
                continue;
            }
            compiled => compiled?,
        };
        // Each helper that runs functions, with those, by their numbers there.
        let jobs: Vec<(usize, Vec<Name>)> = (0..helpers.len())
            .map(|h| (h, parts.jobs(&remotes, h)))
            .filter(|(_, own)| !own.is_empty())
            .collect();
        let results: Vec<Result<Compiled, CompileError>> = (jobs.par_iter())
            .map(|(_, functions)| fastest(&parts.helper(functions), &alone))
            .collect();
        for ((h, functions), result) in jobs.iter().zip(results) {
            match result {
                Ok(own) => (compiled.output.helpers).push((helpers[*h].clone(), own.output)),
                Err(e) if e.is_unfit() => {
                    let mut largest = actors.iter().chain(candidates);
                    let largest = largest.find(|c| functions.contains(c));
                    let name = *largest.expect("a function of the helper");
                    refused.insert((name, *h));
                    let is_actor = actors.contains(&name);
                    let is_open = |to: usize| !refused.contains(&(name, to));
                    let other = estimator.cheapest_helper(&assignment, name, is_actor, is_open);
                    match other {
                        Some(other) => {
                            assignment.insert(name, other);
                        }
                        None if !actors.is_empty() => {
                            let spared = parts.spared(&assignment, *h, options, &alone);
                            for name in spared.unwrap_or_else(|| vec![name]) {
                                assignment.shift_remove(&name);
                                back.insert(name);
                            }
                        }
                        None => return Err(e),
                    }
                    continue 'placing;
                }
                Err(e) => return Err(e),
            }
        }
        let connections = Connections::new(&compiled.program, allocation, &jobs);
        compiled.output.connections = Some(connections);
        compiled.output.processor = Some(*main);
        compiled.output.ticks = estimator.ticks(&assignment);
        return Ok(compiled);
    }
}
