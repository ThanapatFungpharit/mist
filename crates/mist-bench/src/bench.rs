//! Static lines and dynamic (executed) instruction counts (DOCS §8.1). A program
//! with `#[parallel(…)]` also reports the ticks it takes with its helper
//! processors, and alone on one processor of its kind (CALLS.md C8).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::rc::Rc;

use mist::codegen::Output;
use mist::intern::Name;
use mist::processors::Kind;
use mist::{CompileError, Compiled, Options, compile_program, content, storage};
use mist_vm::emulator::run_linked;
use mist_vm::{Emulator, Outcome, check, emulator};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::run::ending;
use crate::{Bench, Done, programs};

/// The most instructions to run.
const STEPS: u64 = 300_000;

#[derive(Serialize, Deserialize)]
struct Measured {
    lines: usize,
    /// `None` when it ran out of steps.
    executed: Option<u64>,
    ending: String,
    /// Whether it did what the program does.
    ok: bool,
    #[serde(default, flatten, skip_serializing_if = "Option::is_none")]
    parallel: Option<Parallel>,
}

/// What a program does on several processors.
#[derive(Serialize, Deserialize)]
struct Parallel {
    ticks: u64,
    /// The ticks alone on one processor of the same kind, if it fits.
    alone: Option<u64>,
    /// The lines of each helper's program.
    helpers: Vec<usize>,
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Entry {
    Failed { error: String },
    Measured(Measured),
}

pub fn bench(arguments: &Bench) -> Done {
    let old: BTreeMap<String, Entry> = match &arguments.compare {
        Some(path) => serde_json::from_str(&fs::read_to_string(path)?)?,
        None => BTreeMap::new(),
    };
    let mut programs = programs::benchmarks()?;
    if let Some(part) = &arguments.filter {
        programs.retain(|(name, _)| name.contains(part));
    }
    let results: Vec<Entry> = (programs.par_iter())
        .map(
            |(name, source)| match measure(name, source, !arguments.size) {
                Ok(measured) => Entry::Measured(measured),
                Err(e) => Entry::Failed {
                    error: e.to_string(),
                },
            },
        )
        .collect();
    for ((name, _), result) in programs.iter().zip(&results) {
        println!("{}", row(name, result, old.get(name)));
    }
    if let Some(path) = &arguments.json {
        let names = programs.into_iter().map(|(name, _)| name);
        let results: BTreeMap<String, Entry> = names.zip(results).collect();
        fs::write(path, serde_json::to_string_pretty(&results)?)?;
    }
    Ok(())
}

fn row(name: &str, result: &Entry, old: Option<&Entry>) -> String {
    let new = match result {
        Entry::Failed { error } => return format!("{name:22} ERROR {error}"),
        Entry::Measured(new) => new,
    };
    let executed = (new.executed).map_or_else(|| "-".to_owned(), |n| n.to_string());
    let mut text = format!(
        "{name:22} lines {:5}  executed {executed:>8}  {}",
        new.lines, new.ending
    );
    if let (Some(Entry::Measured(old)), Some(now)) = (old, new.executed)
        && let Some(before) = old.executed
    {
        text += &format!(
            "  ({:+} exec, {:+} lines)",
            now.cast_signed() - before.cast_signed(),
            new.lines.cast_signed() - old.lines.cast_signed()
        );
    }
    if !new.ok {
        text += "  MISMATCH";
    }
    if let Some(p) = &new.parallel {
        let alone = p.alone.map_or("doesn't fit".to_owned(), |n| n.to_string());
        text += &format!(
            "  ticks {} (alone {alone}), helpers {:?}",
            p.ticks, p.helpers
        );
    }
    text
}

fn measure(name: &str, source: &str, speed: bool) -> Result<Measured, CompileError> {
    // Those that need a memory block for an array, or for the stack.
    let options = Options {
        memory: match name {
            "08_primes" => vec!["bank1".into()],
            _ => Vec::new(),
        },
        stack: (name == "fib").then(|| "bank2".into()),
        speed,
        ..Options::default()
    };
    let Compiled { program, output } = compile_program(source, &options)?;
    let (executed, outcome, parallel) = match output.processor {
        None => {
            let emulator = Emulator::new(&output.text, check::options(&program, &output));
            let mut emulator = emulator.expect(RUNS);
            let outcome = emulator.run(STEPS, 1).expect(RUNS);
            (emulator.executed, outcome, None)
        }
        Some(kind) => {
            let (main, outcome) = linked(&output, kind);
            let single = compile_program(&alone(source), &options);
            let alone = match single {
                Ok(one) => Some(linked(&one.output, kind).0.ticks),
                Err(CompileError::Codegen(_)) => None,
                Err(e) => return Err(e),
            };
            let parallel = Parallel {
                ticks: main.ticks,
                alone,
                helpers: output.helpers.iter().map(|(_, own)| own.lines).collect(),
            };
            (main.executed, outcome, Some(parallel))
        }
    };
    // With helpers, the planned program calls them: the reference is the program
    // on one processor.
    let reference = match output.processor {
        None => check::reference(&program, None),
        Some(_) => {
            let whole = compile_program(
                &alone(source),
                &Options {
                    speed: false,
                    ..options
                },
            );
            check::reference(&whole?.program, None)
        }
    };
    let is_done = outcome.ending != mist_vm::Ending::Timeout;
    Ok(Measured {
        lines: output.lines,
        executed: is_done.then_some(executed),
        ending: ending(outcome.ending).to_owned(),
        ok: check::is_same(&outcome, &reference),
        parallel,
    })
}

/// The program without its `#[parallel(…)]`.
fn alone(source: &str) -> String {
    let kept = source.split_inclusive('\n').map(|line| {
        if line.starts_with("#[parallel(") {
            line.split_once(")]").map_or("", |(_, rest)| rest)
        } else {
            line
        }
    });
    kept.collect()
}

/// A program that the compiler made is one the emulator can run.
const RUNS: &str = "a compiled program runs";

/// Runs `output` once with its helpers, each at its kind's speed.
fn linked(output: &Output, kind: Kind) -> (Emulator, Outcome) {
    let version = storage::Options::default().version;
    let content = content::load(&version)
        .expect("the default version")
        .categories;
    let processor = |own: &Output, kind: Kind| {
        let options = emulator::Options {
            content: content.clone(),
            keeps_object: true,
            restarts_at_zero: own.restarts_at_zero,
            ipt: kind.ipt(),
            ..emulator::Options::default()
        };
        Emulator::new(&own.text, options).expect(RUNS)
    };
    let helpers = output.helpers.iter();
    let helpers: Vec<(Name, Rc<RefCell<Emulator>>)> = helpers
        .map(|(h, own)| {
            let helper = Rc::new(RefCell::new(processor(own, h.kind)));
            (Name::new(h.name.clone()), helper)
        })
        .collect();
    let mut main = processor(output, kind);
    let outcome = run_linked(&mut main, &helpers, STEPS).expect(RUNS);
    (main, outcome)
}
