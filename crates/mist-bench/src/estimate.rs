//! How well the estimate of how often lines run (CODEGEN.md G11) matches what the
//! emulator counts, line by line, and the chances of branches what the reference
//! interpreter counts.

use mist::analysis::frequency::Frequencies;
use mist::ir::{Function, Instr, Operand, Terminator};
use mist::mlog::Value;
use mist::{Compiled, Options, compile_program};
use mist_vm::interpreter::{self, profile};
use mist_vm::{Emulator, Ending, check};
use rayon::prelude::*;

use crate::{Done, Estimate, programs};

/// The most instructions to run.
const STEPS: u64 = 3_000_000;
/// `@links`, as in the comparison with Mindcode.
const LINKS: f64 = 36.0;

/// The errors of a program's estimate, each 0 when it is exact.
struct Errors {
    name: String,
    /// The instructions run.
    executed: u64,
    /// The instructions estimated, over those run.
    ratio: f64,
    /// How much of the time is put on the wrong lines, from 0 to 1. Choices
    /// compare lines of one program, so its scale doesn't matter.
    misplaced: f64,
    /// Spearman's correlation of estimate and count over the lines: how well it
    /// orders them.
    rank: f64,
    /// How far off the chance of a branch is, on average over those run.
    chance: f64,
    branches: Vec<String>,
}

pub fn estimate(arguments: &Estimate) -> Done {
    let mut sources = programs::sources()?;
    if let Some(part) = &arguments.filter {
        sources.retain(|(name, _)| name.contains(part));
    }
    let measured: Vec<Option<Errors>> = (sources.par_iter())
        .map(|(name, source)| measure(name, source))
        .collect::<Result<_, String>>()?;
    let measured: Vec<Errors> = measured.into_iter().flatten().collect();
    if arguments.branches {
        for line in measured.iter().flat_map(|e| &e.branches) {
            println!("{line}");
        }
        return Ok(());
    }
    println!("{:32} executed     ratio  misplaced  rank  chance", "");
    for e in &measured {
        println!(
            "{:32} {:8} {:9.3} {:9.3} {:+6.2} {:7.3}",
            e.name, e.executed, e.ratio, e.misplaced, e.rank, e.chance
        );
    }
    let mean = |of: fn(&Errors) -> f64| {
        measured.iter().map(of).sum::<f64>() / measured.len().max(1) as f64
    };
    // As a factor either way: 10 times too many is as bad as 10 times too few.
    let factor = mean(|e| e.ratio.ln().abs()).exp();
    println!(
        "{:32} {:8.0} {factor:9.3} {:9.3} {:+6.2} {:7.3}",
        format!("mean of {} (ratio: factor off)", measured.len()),
        // Of the factors, so that each program counts as much.
        mean(|e| (e.executed as f64).ln()).exp(),
        mean(|e| e.misplaced),
        mean(|e| e.rank),
        mean(|e| e.chance)
    );
    Ok(())
}

/// `None` for a program that doesn't end, or that runs on several processors.
fn measure(name: &str, source: &str) -> Result<Option<Errors>, String> {
    let compiled = compile_program(source, &Options::default());
    let Compiled {
        program, output, ..
    } = compiled.map_err(|e| format!("{name}: {e}"))?;
    if output.processor.is_some() {
        return Ok(None);
    }
    let mut options = check::options(&program, &output);
    (options.builtins).insert("links".into(), Value::Number(LINKS));
    let failed = |e| format!("{name}: {e}");
    let mut emulator = Emulator::new(&output.text, options).map_err(failed)?;
    if emulator.run(STEPS, 1).map_err(failed)?.ending == Ending::Timeout {
        return Ok(None);
    }
    let counts: Vec<f64> = emulator.counts.iter().map(|n| *n as f64).collect();
    let (ran, estimated) = (total(&counts), total(&output.weights));
    let pairs = output.weights.iter().zip(&counts);
    let misplaced = pairs
        .map(|(e, c)| (e / estimated - c / ran).abs())
        .sum::<f64>()
        / 2.0;

    let (_, branches) = profile(
        &program,
        &interpreter::Options {
            steps: STEPS,
            builtins: [("links".into(), LINKS)].into_iter().collect(),
            ..interpreter::Options::default()
        },
    );
    let frequencies = Frequencies::new(&program);
    let (mut off, mut count, mut shown) = (0.0, 0, Vec::new());
    for (key, blocks) in &frequencies.blocks {
        let f = program.functions.get(key).unwrap_or(&program.main);
        for (b, block) in f.each_block() {
            let (
                Some([then, other]),
                Terminator::Branch {
                    cmp,
                    left,
                    right,
                    then: to,
                    otherwise,
                },
            ) = (branches.get(&(f.name, b)), &block.terminator)
            else {
                continue;
            };
            // The choice of a value: it goes on in one block whichever holds.
            if to.target == otherwise.target {
                continue;
            }
            let chances = &blocks.chances[b.index()];
            let found = chances.iter().find(|(s, _)| *s == to.target);
            let chance = found.map_or(0.0, |(_, p)| *p);
            let runs = then + other;
            let real = *then as f64 / runs as f64;
            off += (chance - real).abs();
            count += 1;
            shown.push(format!(
                "{name}\t{b:?}\t{runs}\t{chance:.3}\t{real:.3}\t{} {cmp:?} {}",
                text(f, *left, 3),
                text(f, *right, 3)
            ));
        }
    }
    Ok(Some(Errors {
        name: name.to_owned(),
        executed: emulator.executed,
        ratio: estimated / ran,
        misplaced,
        rank: spearman(&output.weights, &counts),
        chance: off / f64::from(count.max(1)),
        branches: shown,
    }))
}

fn total(xs: &[f64]) -> f64 {
    xs.iter().sum()
}

/// `x` as the operations that make it, `depth` deep.
fn text(f: &Function, x: Operand, depth: u32) -> String {
    let Operand::Value(v) = x else {
        return format!("{x:?}");
    };
    let made = f.instrs().find(|i| i.defs().any(|d| d == v));
    match made {
        Some(Instr::Op { kind, args, .. }) if depth > 0 => {
            let args: Vec<String> = args.iter().map(|a| text(f, *a, depth - 1)).collect();
            format!("{kind:?}({})", args.join(", "))
        }
        Some(Instr::Mindustry { name, args, .. }) => format!("{name}{args:?}"),
        Some(Instr::Load { .. }) => "load".to_owned(),
        Some(Instr::Call { function, .. }) => format!("{function}()"),
        Some(_) => "other".to_owned(),
        None => "param".to_owned(),
    }
}

/// The correlation of the orders of `a` and `b`. One that is the same everywhere
/// orders nothing: 0.
fn spearman(a: &[f64], b: &[f64]) -> f64 {
    let (a, b) = (ranks(a), ranks(b));
    let middle = (a.len() as f64 - 1.0) / 2.0;
    let product = |x: &[f64], y: &[f64]| -> f64 {
        let pairs = x.iter().zip(y);
        pairs.map(|(x, y)| (x - middle) * (y - middle)).sum()
    };
    let spread = (product(&a, &a) * product(&b, &b)).sqrt();
    if spread == 0.0 {
        0.0
    } else {
        product(&a, &b) / spread
    }
}

/// Each value's place in their order; equal ones share the middle of theirs.
fn ranks(xs: &[f64]) -> Vec<f64> {
    let mut order: Vec<usize> = (0..xs.len()).collect();
    order.sort_by(|a, b| xs[*a].total_cmp(&xs[*b]));
    let mut out = vec![0.0; xs.len()];
    let mut start = 0;
    for same in order.chunk_by(|a, b| xs[*a] == xs[*b]) {
        let place = start as f64 + (same.len() as f64 - 1.0) / 2.0;
        same.iter().for_each(|k| out[*k] = place);
        start += same.len();
    }
    out
}
