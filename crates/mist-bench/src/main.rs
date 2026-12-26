//! A tool for work on the compiler: it measures the MLOG of the examples and
//! benchmarks, writes it out to compare two compilers, and runs one program.

mod bench;
mod estimate;
mod programs;
mod run;

use std::error::Error;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};

#[derive(Parser)]
#[command(version, propagate_version = true)]
#[command(about = "Measures the MLOG that Mist generates.")]
struct Arguments {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Lines and executed instructions of every example and benchmark (DOCS §8.1)
    Bench(Bench),
    /// How well the estimate of how often lines run matches the emulator
    /// (CODEGEN.md G11)
    Estimate(Estimate),
    /// Write every program's MLOG to a directory, to compare two compilers with
    /// `diff -r`
    Mlog(Mlog),
    /// Compile a Mist file and run its MLOG; prints JSON
    Run(Run),
    /// Run an MLOG file; prints JSON
    Emulate(Emulate),
}

#[derive(Args)]
struct Bench {
    /// Only programs with this in their name
    filter: Option<String>,
    /// Write the results here
    #[arg(long, value_name = "FILE")]
    json: Option<PathBuf>,
    /// Show the change since these results
    #[arg(long, value_name = "FILE")]
    compare: Option<PathBuf>,
    /// Compile without trading size for speed
    #[arg(long)]
    size: bool,
}

#[derive(Args)]
struct Estimate {
    /// Only programs with this in their name
    filter: Option<String>,
    /// Show each branch: its program, how often it ran, the chance of its first
    /// side as estimated and as it was, and its test
    #[arg(long)]
    branches: bool,
}

#[derive(Args)]
struct Mlog {
    directory: PathBuf,
}

#[derive(Args)]
struct Run {
    file: PathBuf,
    /// Memory blocks for arrays
    #[arg(long, value_name = "BLOCK", num_args = 1..)]
    memory: Vec<String>,
    /// A memory block for the stack
    #[arg(long, value_name = "BLOCK")]
    stack: Option<String>,
    /// Check no array index at run time
    #[arg(long = "unsafe")]
    is_unsafe: bool,
    /// Write the MLOG here
    #[arg(short, long, value_name = "FILE")]
    output: Option<PathBuf>,
    #[command(flatten)]
    limits: Limits,
}

#[derive(Args)]
struct Emulate {
    file: PathBuf,
    #[command(flatten)]
    limits: Limits,
}

#[derive(Args)]
struct Limits {
    /// The most instructions to run
    #[arg(long, default_value_t = 300_000)]
    steps: u64,
    /// The value of a built-in variable, such as `links=36`
    #[arg(long = "builtin", value_name = "NAME=NUMBER", value_parser = builtin)]
    builtins: Vec<(String, f64)>,
    /// Write the MLOG here, each line after how often it ran
    #[arg(long, value_name = "FILE")]
    counts: Option<PathBuf>,
}

fn builtin(text: &str) -> Result<(String, f64), String> {
    let (name, value) = text.split_once('=').ok_or("expected NAME=NUMBER")?;
    let value = value
        .parse()
        .map_err(|_| format!("not a number: {value}"))?;
    Ok((name.to_owned(), value))
}

fn main() -> ExitCode {
    let done = match Arguments::parse().command {
        Command::Bench(arguments) => bench::bench(&arguments),
        Command::Estimate(arguments) => estimate::estimate(&arguments),
        Command::Mlog(arguments) => programs::write_mlog(&arguments.directory),
        Command::Run(arguments) => run::compiled(&arguments),
        Command::Emulate(arguments) => run::emulated(&arguments),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("mist-bench: {e}");
            ExitCode::FAILURE
        }
    }
}

type Done = Result<(), Box<dyn Error>>;
