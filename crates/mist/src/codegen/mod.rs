//! IR to MLOG (CODEGEN.md).
//!
//! The program must have been through storage selection and call planning. Its
//! lines are emitted with labels (`emit`), optimized (`post`), and numbered (G1).

mod connections;
#[cfg(test)]
mod conserve;
mod declare;
mod emit;
mod facts;
pub mod line;
pub mod operations;
mod post;
mod report;

use std::fmt::{self, Write};

use indexmap::IndexMap;
use rayon::prelude::*;
use rustc_hash::FxHashMap;

pub use self::connections::Connections;
use self::emit::{Emitter, Layout};
use self::facts::{Facts, FunctionFacts};
use self::line::{Code, Item, Kind, Label, Line};
use self::post::{Cleanup, ContentNames, each_weight, is_selectable};
pub use self::report::Output;
use crate::intern::Name;
use crate::ir::{Const, Instr, Operand, Program, Scalar};
use crate::mlog::text::coded;

/// Instructions in one processor (DOCS §6.1).
pub const LIMIT: usize = 1000;

/// The most characters of code a processor takes (`LogicBlock.maxByteLen`, build
/// 160).
pub const CODE_MAX: usize = 100 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CodegenError {
    /// The program doesn't fit a processor, or has a constant MLOG can't hold.
    Unfit(String),
    /// The program's options or literals can't be written in MLOG.
    Invalid(String),
}

impl fmt::Display for CodegenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CodegenError::Unfit(message) | CodegenError::Invalid(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for CodegenError {}

/// How to generate a program.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Whether keyed names are declared after the program, where they never run,
    /// and not on the first run (STORAGE.md §8.3).
    pub declare_unreached: bool,
    /// Whether to duplicate tails: a quick draft leaves it out.
    pub duplicate: bool,
}

/// One way to lay out a program.
#[derive(Clone, Copy)]
struct Attempt {
    layout: Layout,
    duplicate: bool,
    /// Whether to use `select` (G17).
    select: bool,
}

/// MLOG for `program`, whether or not it fits a processor.
///
/// Loop tests at the bottom usually run fewer instructions, but not always (a
/// test split over several branches, an exit placed in the middle), and neither
/// does keeping the blocks of a loop together (G4): every layout is generated, and
/// the one estimated to run the fewest instructions is kept among those that fit
/// (DOCS §8.1). Only when none fits do runs of equal stores,
/// such as an array's initialization, become loops: they run slower, and the
/// report says so (DECISIONS.md V8, "Later").
pub fn generate_any(program: &Program, options: Options) -> Result<Output, CodegenError> {
    let storage = (program.storage.as_ref())
        .expect("code generation runs after storage selection and planning");
    let facts = Facts::new(program, storage);
    let fits = |c: &Output| c.lines <= LIMIT && c.text.chars().count() <= CODE_MAX;
    let mut kept = None;
    for loop_fills in [false, true] {
        let attempt = |nested, rotate, select| Attempt {
            layout: Layout {
                rotate,
                nested,
                loop_fills,
            },
            duplicate: options.duplicate,
            select,
        };
        // On a tie, the test at the top: tail duplication has then already saved
        // what the copy at the bottom would.
        let both = |select| -> Result<Vec<Output>, CodegenError> {
            let layouts = [(false, false), (false, true), (true, false), (true, true)];
            let attempts = layouts.map(|(nested, rotate)| attempt(nested, rotate, select));
            let outputs: Vec<_> = (attempts.into_par_iter())
                .map(|attempt| lay_out(&facts, options, attempt))
                .collect();
            outputs.into_iter().collect()
        };
        let mut outputs = both(false)?;
        if outputs.iter().any(|c| c.is_selectable) {
            // A `select` may keep tail duplication from saving more (G17): both
            // programs are made, and the estimate chooses.
            outputs.extend(both(true)?);
        }
        if !outputs.iter().any(fits) && outputs.iter().any(|c| c.lines <= LIMIT) {
            // Too many characters: copied lines may repeat long strings.
            let plain = Attempt {
                duplicate: false,
                ..attempt(false, true, false)
            };
            outputs = vec![lay_out(&facts, options, plain)?];
        }
        let is_fitting = outputs.iter().any(fits);
        outputs.retain(|c| !is_fitting || fits(c));
        let rank = |c: &Output| (c.estimate, c.lines);
        kept =
            (outputs.into_iter()).reduce(|best, c| if rank(&c) < rank(&best) { c } else { best });
        if is_fitting {
            break;
        }
    }
    Ok(kept.expect("a layout"))
}

/// How many lines `program` takes, whether or not it fits a processor.
pub fn count_lines(program: &Program, options: Options) -> Result<usize, CodegenError> {
    generate_any(program, options).map(|output| output.lines)
}

/// MLOG for `program`, after storage selection and call planning, if it fits a
/// processor.
pub fn generate(program: &Program, options: Options) -> Result<Output, CodegenError> {
    let output = generate_any(program, options)?;
    let length = output.text.chars().count();
    let unfit = |needs: String| {
        let message = format!("the program needs {needs}\n{}", output.report());
        Err(CodegenError::Unfit(message))
    };
    if output.lines > LIMIT {
        return unfit(format!(
            "{} instructions, more than the {LIMIT} a processor holds",
            output.lines
        ));
    }
    if length > CODE_MAX {
        return unfit(format!(
            "{length} characters of code, more than the {CODE_MAX} a processor takes"
        ));
    }
    Ok(output)
}

/// Whether prints may be merged through `format` (G10): when no
/// printed text can hold a placeholder, `{` followed by a digit and `}`: no
/// constant printed contains `{`, and no string value is printed but those that
/// only hold such constants (other values print as numbers or names).
fn is_format_safe(facts: &Facts<'_>) -> bool {
    let is_safe = |function: &FunctionFacts<'_>, i: &Instr| match i {
        Instr::Mindustry { name, args, .. } if *name == "print" => match args[0] {
            Operand::Const(Const::Str(text)) => !text.contains('{'),
            Operand::Const(_) => true,
            Operand::Value(v) if function.longest.contains_key(&v) => true,
            x => function.f.type_of(x) != Scalar::Str,
        },
        // It may print the `{` of one.
        Instr::Mindustry { name, args, .. } if *name == "print_char" => {
            matches!(args[0], Operand::Const(Const::Number(x)) if x.to_f64().floor() != 123.0)
        }
        _ => true,
    };
    let mut functions = facts.functions.values();
    functions.all(|of| of.f.instrs().all(|i| is_safe(of, i)))
}

/// The part of a program that declares keyed names, with what else only the first
/// run does.
const DECLARATIONS: &str = "(declarations)";

/// The lines of one part of the program, between two labels: labels, as the
/// optimizer inserts and removes lines.
struct Span {
    name: Name,
    first: Label,
    last: Label,
}

/// A program's lines as emitted.
struct Emitted<'a> {
    emitter: Emitter<'a>,
    spans: Vec<Span>,
    /// The keyed names it declares.
    names: Vec<Name>,
    /// The lines of the shared `stop`, if some check needs it.
    stop_size: Option<usize>,
}

fn emit<'a>(
    facts: &'a Facts<'a>,
    options: Options,
    attempt: Attempt,
) -> Result<Emitted<'a>, CodegenError> {
    /// Emits a part, with a label before and after it.
    fn part<'a>(
        em: &mut Emitter<'a>,
        spans: &mut Vec<Span>,
        name: Name,
        emit: impl FnOnce(&mut Emitter<'a>),
    ) {
        let (first, last) = (em.weights.label(), em.weights.label());
        em.place_label(first);
        emit(em);
        em.place_label(last);
        spans.push(Span { name, first, last });
    }

    let mut em = Emitter::new(facts, attempt.layout);
    let mut spans: Vec<Span> = Vec::new();
    let names = declare::declared_names(facts.storage);
    let declarations = declare::triangles(&names);
    // Past the limit, the stores stay where they are, to become loops.
    let inits = if attempt.layout.loop_fills {
        Vec::new()
    } else {
        declare::constant_inits(facts)
    };
    let (first, unreached) = if options.declare_unreached {
        (Vec::new(), declarations)
    } else {
        (declarations, Vec::new())
    };
    // A first-run block costs its guard on every run: it is there for what must
    // run once (G9), and pays for constant stores of two or more (G7).
    let has_setup = !facts.texts.is_empty() || !facts.storage.spans.is_empty();
    if !first.is_empty() || has_setup || inits.len() > 1 {
        part(&mut em, &mut spans, DECLARATIONS.into(), |em| {
            em.first_run(facts, first, &inits);
        });
    }
    for name in [Name::default()].iter().chain(&facts.called) {
        part(&mut em, &mut spans, *name, |em| em.function(*name));
    }
    if !em.tables.is_empty() {
        // After every function: only a table call reaches them.
        part(&mut em, &mut spans, "(tables)".into(), Emitter::tables_code);
    }
    let stop_size = em.is_stop_used.then(|| em.stop_code());
    if !unreached.is_empty() {
        part(&mut em, &mut spans, DECLARATIONS.into(), |em| {
            em.out.push(declare::unreached(&mut em.weights));
            em.out.extend(unreached);
        });
    }
    if let Some(error) = em.error.take() {
        return Err(error);
    }
    Ok(Emitted {
        emitter: em,
        spans,
        names,
        stop_size,
    })
}

fn lay_out(facts: &Facts<'_>, options: Options, attempt: Attempt) -> Result<Output, CodegenError> {
    let (program, storage) = (facts.program, facts.storage);
    let Emitted {
        emitter,
        spans,
        names,
        stop_size,
    } = emit(facts, options, attempt)?;
    let Emitter {
        mut out,
        mut weights,
        fills,
        ..
    } = emitter;
    declare::drop_dead_copies(&mut out);
    let may_select = !attempt.select;
    let mut could_select = may_select && is_selectable(&out);
    let cleanup = Cleanup {
        content: ContentNames::new(&storage.content, &storage.declared),
        words: &storage.words,
        elements: &storage.declared,
        use_format: is_format_safe(facts),
    };
    let how = post::Options {
        limit: LIMIT,
        duplicate: attempt.duplicate,
        select: attempt.select,
    };
    let (mut out, estimate) = post::optimize(out, &mut weights, &cleanup, how);
    could_select = could_select || may_select && is_selectable(&out);
    if !names.is_empty() {
        declare::declare_in_place(&mut out, &names, options.declare_unreached);
    }
    let mut sizes: IndexMap<Name, usize> = IndexMap::new();
    sizes.extend(stop_size.map(|n| ("(stop)".into(), n)));
    let mut executed: IndexMap<Name, f64> = IndexMap::new();
    for Span { name, first, last } in spans {
        let at = |label| {
            let is_it = |item: &Item| matches!(item, Item::Label(l) if *l == label);
            out.iter().position(is_it).expect("a label of the program")
        };
        let part = &out[at(first)..at(last)];
        sizes.insert(name, part.iter().filter_map(Item::line).count());
        if !name.starts_with('(') {
            let mut total = 0.0;
            each_weight(part, &weights, |w| total += w);
            executed.insert(name, total);
        }
    }
    // None left when all are in other lines (G16).
    sizes.retain(|name, n| *n > 0 || *name != DECLARATIONS);
    let (text, lines, restarts_at_zero) = number_lines(&out);
    if restarts_at_zero {
        let entry = Name::default();
        sizes[&entry] -= 1;
        executed[&entry] -= 1.0;
    }
    let mut line_weights = Vec::with_capacity(lines);
    each_weight(&out, &weights, |w| line_weights.push(w));
    line_weights.truncate(lines);
    let mut resources = report::resources(program, storage);
    if fills > 0 {
        resources.push(format!(
            "{fills} array initialization(s) as loops, to fit the limit"
        ));
    }
    Ok(Output {
        text,
        lines,
        sizes,
        inlined: program.inlined.clone(),
        executed,
        resources,
        warnings: report::warnings(program),
        restarts_at_zero,
        estimate,
        weights: line_weights,
        helpers: Vec::new(),
        is_selectable: could_select,
        processor: None,
        connections: None,
        ticks: 0.0,
    })
}

/// The program's text with its labels resolved to line numbers (G1), its number
/// of lines, and whether a final `end` was left out: past the last line, MLOG
/// starts over just the same. A jump to it goes to line 0 instead, unless
/// something already jumps to line 0, which would then be ambiguous (G8).
fn number_lines(items: &[Item]) -> (String, usize, bool) {
    let mut lines: Vec<&Line> = Vec::with_capacity(items.len());
    let mut numbers: FxHashMap<Label, usize> = FxHashMap::default();
    for item in items {
        match item {
            Item::Label(label) => {
                numbers.insert(*label, lines.len());
            }
            Item::Line(line) => lines.push(line),
        }
    }
    let last = lines.len().wrapping_sub(1);
    let restarts = lines.len() >= 2
        && lines[last].kind == Kind::End
        && !lines.iter().any(|line| {
            let jumps_to = |n: usize| {
                line.kind != Kind::TableJump && line.labels().any(|label| numbers[&label] == n)
            };
            jumps_to(0) || line.kind == Kind::TableRead && jumps_to(last)
        });
    if restarts {
        lines.pop();
    }
    let number = |label: &Label| match numbers[label] {
        n if restarts && n == last => 0,
        n => n,
    };
    let mut text = String::with_capacity(lines.len() * 24);
    for line in &lines {
        write_line(&mut text, line, number).expect("written to a string");
        for name in &line.declares {
            text.push(' ');
            text.push_str(name);
        }
        text.push('\n');
    }
    (text, lines.len(), restarts)
}

fn write_line(out: &mut String, line: &Line, number: impl Fn(&Label) -> usize) -> fmt::Result {
    match &line.code {
        Code::Plain(tokens) => {
            for (n, token) in tokens.iter().enumerate() {
                if n > 0 {
                    out.push(' ');
                }
                out.push_str(token);
            }
            Ok(())
        }
        Code::Jump { label, test: None } => write!(out, "jump {} always", number(label)),
        Code::Jump {
            label,
            test: Some(test),
        } => {
            let (n, cmp) = (number(label), test.cmp.text());
            write!(out, "jump {n} {cmp} {} {}", test.x, test.y)
        }
        Code::SetLabel { dest, label } => write!(out, "set {dest} {}", number(label)),
        Code::PushLabel {
            label,
            target,
            address,
        } => write!(out, "write {} {target} {address}", number(label)),
        Code::PopReturn { target, address } => write!(out, "read @counter {target} {address}"),
        Code::TableJump {
            index,
            label,
            offset,
        } => write!(
            out,
            "op add @counter {index} {}",
            number(label) as i64 + offset
        ),
        Code::TableRead { index, labels, .. } => {
            let lines = labels.iter().map(|label| number(label) as u16);
            write!(out, "read @counter {} {index}", coded(lines))
        }
    }
}
