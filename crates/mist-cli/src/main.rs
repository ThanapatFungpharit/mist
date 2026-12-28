//! The `mist` command: compiles a file, or runs the language server.

use std::io::{self, IsTerminal, Read, Write};
use std::panic::resume_unwind;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::{env, fs, thread};

use clap::{Parser, Subcommand, ValueEnum};
use mist::codegen::Output;
use mist::intern::Name;
use mist::source::{Diagnostic, Level, Renderer, Rule, Sources, Span};
use mist::storage::Tables;
use mist::{CompileError, Compiled, Options, docs};

/// Compile Mist to MLOG.
#[derive(Parser)]
#[command(name = "mist", version, propagate_version = true)]
#[command(args_conflicts_with_subcommands = true)]
#[command(subcommand_negates_reqs = true)]
struct Arguments {
    #[command(subcommand)]
    command: Option<Command>,

    /// A .mist file, or - for standard input
    #[arg(required = true)]
    source: Option<PathBuf>,

    /// Write MLOG here instead of standard output
    #[arg(short, long, value_name = "FILE")]
    output: Option<PathBuf>,

    /// Memory blocks for arrays
    #[arg(long, value_name = "BLOCK", num_args = 1..)]
    memory: Vec<String>,

    /// A memory block for the stack
    #[arg(long, value_name = "BLOCK")]
    stack: Option<String>,

    /// Pack bool arrays into bits wherever possible (otherwise where the cost
    /// model finds it cheaper)
    #[arg(long)]
    pack: bool,

    /// Choose array storage for the smallest program, not the fewest instructions
    /// executed
    #[arg(long)]
    prefer_size: bool,

    /// Weigh @counter tables of variables (all elements, or past a keyed prefix)
    /// against the other layouts; without it, a hybrid table is only the fallback
    /// for arrays nothing else holds (STORAGE.md §5.7)
    #[arg(long, value_enum)]
    tables: Option<TableKind>,

    /// Run keyed-name declarations at the start, on the first run only, instead of
    /// after the program where they never run (CODEGEN.md G7)
    #[arg(long, overrides_with = "declare_unreached")]
    declare_first: bool,

    /// Put keyed-name declarations after the program: the default
    #[arg(long, overrides_with = "declare_first")]
    declare_unreached: bool,

    /// Don't trade size for speed: inline only where that doesn't grow the
    /// program, and unroll no loops (DOCS §8.1)
    #[arg(long)]
    no_speed_trades: bool,

    /// Compile the whole program as if inside an unsafe block: no array index is
    /// checked at run time (SEMANTICS.md S20)
    #[arg(long = "unsafe")]
    is_unsafe: bool,

    /// Print the size report to standard error
    #[arg(long)]
    report: bool,

    /// Under each error, say where the docs give the rule it is about, for `mist
    /// explain`
    #[arg(long)]
    docs: bool,

    /// Color diagnostics (auto: when standard error is a terminal and NO_COLOR is
    /// unset)
    #[arg(long, value_enum, default_value_t = Color::Auto)]
    color: Color,
}

#[derive(Subcommand)]
enum Command {
    /// Run the language server on standard input and output
    Lsp,
    /// Print what the docs say about a rule: `mist explain S17`, or a section,
    /// `mist explain SEMANTICS.md 3.5`
    Explain {
        /// The name that --docs shows under an error
        #[arg(required = true)]
        rule: Vec<String>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum TableKind {
    Full,
    Hybrid,
    Both,
}

#[derive(Clone, Copy, ValueEnum)]
enum Color {
    Auto,
    Always,
    Never,
}

impl Color {
    fn is_on(self) -> bool {
        match self {
            Color::Always => true,
            Color::Never => false,
            Color::Auto => {
                env::var_os("NO_COLOR").is_none_or(|v| v.is_empty()) && io::stderr().is_terminal()
            }
        }
    }
}

impl Arguments {
    fn options(&self) -> Options {
        let name = |block: &String| Name::new(block.clone());
        Options {
            memory: self.memory.iter().map(name).collect(),
            stack: self.stack.as_ref().map(name),
            pack: self.pack,
            prefer_size: self.prefer_size,
            tables: self.tables.map(|tables| match tables {
                TableKind::Full => Tables::Full,
                TableKind::Hybrid => Tables::Hybrid,
                TableKind::Both => Tables::Both,
            }),
            declare_unreached: !self.declare_first,
            speed: !self.no_speed_trades,
            is_unsafe: self.is_unsafe,
        }
    }
}

fn main() -> ExitCode {
    // The main thread's stack is as large as the system makes it.
    let work = thread::Builder::new()
        .name("main".to_owned())
        .stack_size(mist::STACK_SIZE)
        .spawn(run);
    match work.map(thread::JoinHandle::join) {
        Ok(Ok(code)) => code,
        Ok(Err(panic)) => resume_unwind(panic),
        // Where so much can't be reserved, most programs need far less.
        Err(_) => run(),
    }
}

fn run() -> ExitCode {
    let arguments = Arguments::parse();
    let done = match (&arguments.command, &arguments.source) {
        (Some(Command::Lsp), _) => mist_lsp::serve().map_err(|e| e.to_string()),
        (Some(Command::Explain { rule }), _) => explain(&rule.join(" ")),
        (None, Some(source)) => compile(&arguments, source),
        (None, None) => unreachable!("clap asks for a source"),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprint!("{message}");
            ExitCode::FAILURE
        }
    }
}

/// Compiles the file at `path`. An error is the text to show.
fn compile(arguments: &Arguments, path: &Path) -> Result<(), String> {
    let failed = |did: &str, path: &Path, e: io::Error| {
        format!("mist: can't {did} '{}': {e}\n", path.display())
    };
    let mut sources = if path == Path::new("-") {
        let mut source = String::new();
        let read = io::stdin().read_to_string(&mut source);
        read.map_err(|e| format!("mist: can't read standard input: {e}\n"))?;
        Sources::beside(Path::new("<stdin>"), &source)
    } else {
        let source = fs::read_to_string(path).map_err(|e| failed("read", path, e))?;
        Sources::beside(path, &source)
    };
    let output = mist::compile_files(&mut sources, &arguments.options());
    let color = arguments.color.is_on();
    let renderers: Vec<Renderer<'_>> = (sources.files().iter())
        .map(|file| Renderer::new(&file.text, &file.path, color))
        .collect();
    let renderer = &renderers[0];
    let Compiled {
        output, warnings, ..
    } = output.map_err(|e| match e {
        CompileError::Syntax(errors) | CompileError::Source(errors) => {
            listed(&renderers, &errors, arguments.docs)
        }
        e => {
            let header = renderer.header(Level::Error, &e.to_string());
            match e.rule().filter(|_| arguments.docs) {
                Some(rule) => header + &note(renderer, Span::NONE, rule) + &pointer(rule),
                None => header,
            }
        }
    })?;
    match &arguments.output {
        Some(path) => {
            let write = |path: &Path, output: &Output| {
                fs::write(path, &output.text).map_err(|e| failed("write", path, e))
            };
            write(path, &output)?;
            for (helper, own) in &output.helpers {
                write(&beside(path, &helper.name), own)?;
            }
        }
        None => {
            let mut text = output.text.clone();
            for (helper, own) in &output.helpers {
                text += &format!("# {}: a {} processor\n", helper.name, helper.kind);
                text += &own.text;
            }
            print(&text)?;
        }
    }
    for Diagnostic {
        message,
        span,
        rule,
    } in &warnings
    {
        let renderer = &renderers[span.file as usize];
        eprint!("{}", renderer.render(Level::Warning, message, *span));
        if arguments.docs {
            eprint!("{}", note(renderer, *span, rule));
        }
    }
    for warning in &output.warnings {
        eprint!("{}", renderer.header(Level::Warning, warning));
    }
    if arguments.report {
        eprintln!("{}", output.report());
    }
    if let Some(connections) = &output.connections {
        let file = |helper: Option<&str>| {
            let path = arguments.output.as_ref()?;
            let path = helper.map_or_else(|| path.clone(), |helper| beside(path, helper));
            Some(path.display().to_string())
        };
        eprint!("{}", connections.shown(file));
    }
    Ok(())
}

/// Prints what the docs say about `rule`.
fn explain(rule: &str) -> Result<(), String> {
    let Some(entry) = docs::find(rule) else {
        return Err(format!(
            "mist: the docs have no rule '{rule}'; it is a name such as 'S17', or a section such \
             as 'SEMANTICS.md 3.5'\n"
        ));
    };
    print(&format!("{}\n\n{}", entry.link(), entry.text))
}

/// Writes to standard output.
fn print(text: &str) -> Result<(), String> {
    match io::stdout().write_all(text.as_bytes()) {
        // Whoever reads it has seen enough, such as `head`.
        Err(e) if e.kind() != io::ErrorKind::BrokenPipe => {
            Err(format!("mist: can't write the program: {e}\n"))
        }
        _ => Ok(()),
    }
}

/// The line under an error that says where its rule is.
fn note(renderer: &Renderer<'_>, span: Span, rule: Rule) -> String {
    renderer.note(span, "docs", &docs::entry(rule).summary())
}

fn pointer(rule: Rule) -> String {
    let words = rule.replace('§', "");
    format!("For more about an error, run 'mist explain {words}'.\n")
}

/// Errors in the files as rustc shows them, then their count. With `docs`,
/// each says where its rule is.
fn listed(renderers: &[Renderer<'_>], errors: &[Diagnostic], docs: bool) -> String {
    let mut text = String::new();
    for e in errors {
        let renderer = &renderers[e.span.file as usize];
        text += &renderer.render(Level::Error, &e.message, e.span);
        if docs {
            text += &note(renderer, e.span, e.rule);
        }
        text.push('\n');
    }
    text += &renderers[0].summary(errors.len());
    if docs {
        text += &pointer(errors[0].rule);
    }
    text
}

/// Where the program of the processor `helper` goes, for a program at `path`:
/// `main.mlog` and `main.processor1.mlog`.
fn beside(path: &Path, helper: &str) -> PathBuf {
    match path.extension() {
        Some(extension) => {
            let mut last = std::ffi::OsString::from(helper);
            last.push(".");
            last.push(extension);
            path.with_extension(last)
        }
        None => path.with_extension(helper),
    }
}
