//! What the compiler gives for every program of the repository, whole: a change to
//! it shows in the difference of these files. With `MIST_GOLDEN=update` in the
//! environment, the test writes them again.

use std::fmt::Write;
use std::path::Path;
use std::{env, fs};

use mist::codegen::Output;
use mist::{Options, compile};
use rayon::prelude::*;

use crate::testing::{PROGRAMS, at_run_time, programs};

/// The program, its report and its warnings, then the same of each helper.
fn shown(output: &Output) -> String {
    let mut text = format!("{}\n", output.report());
    for warning in &output.warnings {
        writeln!(text, "warning: {warning}").unwrap();
    }
    text += &output.text;
    for (helper, own) in &output.helpers {
        write!(
            text,
            "\n# {}: a {} processor\n{}",
            helper.name,
            helper.kind,
            shown(own)
        )
        .unwrap();
    }
    text
}

fn compiled(name: &str, source: &str) -> String {
    let options = Options {
        // As the benchmarks compile them.
        memory: (name == "08_primes")
            .then(|| "bank1".into())
            .into_iter()
            .collect(),
        stack: (name == "fib").then(|| "bank2".into()),
        ..Options::default()
    };
    let output = compile(source, &options).unwrap_or_else(|e| panic!("{name}: {e}"));
    shown(&output)
}

#[test]
fn the_output_is_as_recorded() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden");
    // The example in two files, which `programs` leaves out. The worker never ends.
    let pair = [
        (
            "11_boss",
            include_str!("../../../../examples/11_inter_processor/boss.mist"),
        ),
        (
            "11_worker",
            include_str!("../../../../examples/11_inter_processor/worker.mist"),
        ),
    ];
    let pair = pair.map(|(name, source)| (name.to_owned(), source.to_owned()));
    let mut all: Vec<(String, String)> = (programs().into_par_iter())
        .chain(pair.into_par_iter())
        .map(|(name, source)| (format!("{name}.mlog"), compiled(&name, &source)))
        .collect();
    let small = PROGRAMS.par_iter().flat_map_iter(|source| {
        let source = (*source).to_owned();
        [at_run_time(&source), Some(source)].into_iter().flatten()
    });
    let small = small.map(|source| format!("// {source}\n{}\n", compiled("", &source)));
    all.push((
        "small-programs.txt".into(),
        small.collect::<Vec<_>>().concat(),
    ));
    if env::var("MIST_GOLDEN").is_ok_and(|v| v == "update") {
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        for (name, text) in &all {
            fs::write(folder.join(name), text).unwrap();
        }
    }
    let is_recorded =
        |name: &str, text: &str| fs::read_to_string(folder.join(name)).is_ok_and(|x| x == text);
    let changed = all.iter().filter(|(name, text)| !is_recorded(name, text));
    let changed: Vec<&str> = changed.map(|(name, _)| name.as_str()).collect();
    assert!(
        changed.is_empty(),
        "{} changed: {changed:?}. If that is intended, run the test with MIST_GOLDEN=update \
         and review the difference",
        changed.len()
    );
    assert_eq!(fs::read_dir(&folder).unwrap().count(), all.len());
}
