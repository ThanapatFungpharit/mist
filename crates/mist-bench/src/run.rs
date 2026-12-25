//! Running one program, for scripts that compare compilers.

use std::fs;
use std::path::Path;

use mist::intern::Name;
use mist::mlog::Value;
use mist::source::Sources;
use mist::{Options, compile_files, content, storage};
use mist_vm::{Emulator, Ending, check, emulator};
use serde_json::json;

use crate::{Done, Emulate, Limits, Run};

/// A Mist file's MLOG, run.
pub fn compiled(arguments: &Run) -> Done {
    let name = |block: &String| Name::new(block.clone());
    let options = Options {
        memory: arguments.memory.iter().map(name).collect(),
        stack: arguments.stack.as_ref().map(name),
        is_unsafe: arguments.is_unsafe,
        ..Options::default()
    };
    let mut sources = Sources::beside(&arguments.file, &read(&arguments.file)?);
    let compiled = compile_files(&mut sources, &options).map_err(|e| e.to_string())?;
    let text = &compiled.output.text;
    if let Some(path) = &arguments.output {
        fs::write(path, text)?;
    }
    let options = check::options(&compiled.program, &compiled.output);
    show(text, options, &arguments.limits)
}

/// An MLOG file, run.
pub fn emulated(arguments: &Emulate) -> Done {
    let options = emulator::Options {
        content: content::load(&storage::Options::default().version)?.categories,
        keeps_object: true,
        ..emulator::Options::default()
    };
    show(&read(&arguments.file)?, options, &arguments.limits)
}

fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Runs `text` once and prints what it did.
fn show(text: &str, mut options: emulator::Options, limits: &Limits) -> Done {
    let given = limits.builtins.iter();
    options
        .builtins
        .extend(given.map(|(name, x)| (Name::new(name.clone()), Value::Number(*x))));
    let mut emulator = Emulator::new(text, options)?;
    let outcome = emulator.run(limits.steps, 1)?;
    let ending = ending(outcome.ending);
    let result = json!({
        "lines": emulator.line_count(),
        "executed": emulator.executed,
        "ending": ending,
        "printed": outcome.printed.concat(),
    });
    println!("{result}");
    if let Some(path) = &limits.counts {
        let lines = text.lines().zip(&emulator.counts).enumerate();
        let counted = lines.map(|(n, (line, count))| format!("{count:>8} {n:>4}  {line}\n"));
        fs::write(path, counted.collect::<String>())?;
    }
    Ok(())
}

pub fn ending(ending: Ending) -> &'static str {
    match ending {
        Ending::End => "end",
        Ending::Stop => "stop",
        Ending::Timeout => "timeout",
    }
}
