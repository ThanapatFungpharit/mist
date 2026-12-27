//! The programs in examples/ compile, and run as planned.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use mist::codegen::Output;
use mist::processors::Kind;
use mist::{Options, compile, content};
use mist_vm::emulator::run_linked;
use mist_vm::{Emulator, Ending, Outcome, check, emulator};
use rayon::prelude::*;

use crate::codegen::{emulated, plain, ran_right, setups, try_planned};
use crate::testing::programs;

/// Runs `main` once with other processors, by the names it knows them by.
pub fn linked(main: &Output, others: &[(String, &Output, Kind)]) -> (Emulator, Outcome) {
    let content = content::load();
    let processor = |own: &Output, kind: Kind| {
        let options = emulator::Options {
            content: content.clone(),
            restarts_at_zero: own.restarts_at_zero,
            ipt: kind.ipt(),
            ..emulator::Options::default()
        };
        Emulator::new(&own.text, options).unwrap()
    };
    let others = others.iter().map(|(name, own, kind)| {
        let other = Rc::new(RefCell::new(processor(own, *kind)));
        (name.clone().into(), other)
    });
    let others: Vec<_> = others.collect();
    let mut main = processor(main, main.processor.unwrap_or(Kind::Micro));
    let outcome = run_linked(&mut main, &others, 300_000).unwrap();
    (main, outcome)
}

/// Runs a program with the helpers it was compiled for.
pub fn with_helpers(output: &Output) -> (Emulator, Outcome) {
    let helpers = output.helpers.iter();
    let helpers: Vec<_> = helpers
        .map(|(h, own)| (h.name.clone(), own, h.kind))
        .collect();
    linked(output, &helpers)
}

#[test]
fn examples_behave_as_planned() {
    let failed: Vec<String> = programs()
        .par_iter()
        .filter(|(_, source)| !source.contains("processors {"))
        .flat_map_iter(|(name, source)| {
            let mut failed = Vec::new();
            for (k, (options, stack)) in setups().iter().enumerate() {
                // Some storage doesn't hold every example.
                let Ok(program) = try_planned(source, options, *stack) else {
                    assert!(k > 0 || name == "08_primes", "{name}");
                    continue;
                };
                let output = mist::codegen::generate(&program, crate::codegen::DEFAULT);
                let outcome = emulated(&program, output.unwrap(), 1).outcome;
                if !check::is_same(&outcome, &check::reference(&program, None)) {
                    failed.push(format!("{name} {k}"));
                }
            }
            failed
        })
        .collect();
    assert!(failed.is_empty(), "{failed:?}");
}

#[test]
fn an_example_on_helper_processors_prints_what_it_computes() {
    let source = include_str!("../../../../examples/10_helper_processors.mist");
    let output = compile(source, &Options::default()).unwrap();
    assert!(!output.helpers.is_empty());
    let (_, got) = with_helpers(&output);
    assert_eq!(got.ending, Ending::End);
    // The workloads, for limit 120 (checked independently).
    let printed = "Primes below 120: 30\nCollatz steps 1..40: 701\ngcd sum: 780\nDigit sums: 1988";
    assert_eq!(got.printed.concat(), printed);
}

/// examples/11_inter_processor: the boss asks the worker, through exposed and
/// remote variables (MINDUSTRY.md W6, W7), and prints the answers.
#[test]
fn a_boss_and_a_worker_share_variables() {
    let [boss, worker] = [
        include_str!("../../../../examples/11_inter_processor/boss.mist"),
        include_str!("../../../../examples/11_inter_processor/worker.mist"),
    ]
    .map(|source| compile(source, &Options::default()).unwrap());
    let (_, got) = linked(&boss, &[("processor2".into(), &worker, Kind::Micro)]);
    assert_eq!(got.ending, Ending::End);
    let printed = "Primes below 100: 25\nBelow 300: 62\nBelow 1000: 168";
    assert_eq!(got.printed.concat(), printed);
}

#[test]
fn the_prime_sum_is_right() {
    let source = include_str!("../../../../examples/08_primes.mist");
    // The example's own limit, so that it may be changed (keeping it odd).
    let (_, rest) = source.split_once("\nlet limit = ").unwrap();
    let limit: u64 = rest.split(';').next().unwrap().parse().unwrap();
    let is_prime = |n: &u64| {
        (2..)
            .take_while(|d| d * d <= *n)
            .all(|d| !n.is_multiple_of(d))
    };
    let primes: Vec<u64> = (2..=limit).filter(is_prime).collect();
    let options = Options {
        memory: vec!["bank1".into()],
        ..Options::default()
    };
    let compiled = mist::compile_program(source, &options).unwrap();
    let printed = check::reference(&compiled.program, None).printed.concat();
    let (count, sum) = (primes.len(), primes.iter().sum::<u64>());
    let expected = format!("Primes up to {limit}: {count}\nSum: {sum}");
    assert_eq!(printed, expected);
    assert_eq!(
        emulated(&compiled.program, compiled.output, 1).printed(),
        expected
    );
}

/// Angles in degrees; within 1e-5 of an integer prints the integer.
#[test]
fn math_functions_run_as_mlog_computes_them() {
    let ran = ran_right(&plain(
        "let x = @tick; \
         print(sin(x * 30)); print(cos(x * 90)); print(tan(x * 45)); print(sqrt(x * 16)); \
         print(floor(x + 0.5)); print(ceil(x + 0.5)); print(abs(0 - x)); print(min(x, 3)); \
         print(max(x, 3)); print(angle(0 - x, 0 - x)); print(hypot(x * 3, x * 4)); \
         print(asin(x / 2)); print(acos(x / 2)); print(atan(x)); print(log(x)); \
         print(log10(x * 100)); print(sqrt(0 - x)); \
         print(floor(2.5) + ceil(2.5) + abs(-3) + min(1, 2) + max(1, 2));",
    ));
    let expected = [
        "0.49999999999999994",
        "0",
        "1",
        "4",
        "1",
        "2",
        "1",
        "1",
        "3",
        "225",
        "5",
        "30",
        "60",
        "45",
        "0",
        "2",
        "null",
        "11",
    ];
    assert_eq!(ran.outcome.printed, expected);
}

/// What tools for merging and patches leave behind isn't a part of the repository.
#[test]
fn no_file_is_left_over_from_a_merge() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut folders = ["crates", "examples", "docs"]
        .map(|f| root.join(f))
        .to_vec();
    let mut found = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|e| e == "orig" || e == "rej") {
                found.push(path);
            }
        }
    }
    assert_eq!(found, [""; 0].map(PathBuf::from));
}
