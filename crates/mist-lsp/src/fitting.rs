//! Errors that only compiling finds, such as a program that doesn't fit a
//! processor (LSP.md L13). Compiling can take seconds, so a thread of its own
//! does it.

use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::thread;
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, unbounded};
use indexmap::IndexMap;
use mist::intern::Name;
use mist::syntax::tokenize;
use mist::{CompileError, Options, compile_files};
use serde::Deserialize;

use crate::document::{Files, Problem};

/// How long the texts must stay as they are before they are compiled.
const PAUSE: Duration = Duration::from_millis(400);

/// The options of `mist` that decide whether a program compiles, as the client
/// gives them when it starts the server.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Settings {
    memory: Vec<String>,
    stack: Option<String>,
}

impl Settings {
    fn options(&self) -> Options {
        let name = |block: &String| Name::new(block.clone());
        Options {
            memory: self.memory.iter().map(name).collect(),
            stack: self.stack.as_ref().map(name),
            ..Options::default()
        }
    }
}

/// A text without errors, to compile.
pub(crate) struct Job {
    pub uri: String,
    /// Which of the server's texts it is.
    pub revision: u64,
    pub text: String,
    pub files: Files,
}

/// What came of a [`Job`].
pub(crate) struct Outcome {
    pub uri: String,
    pub revision: u64,
    pub problem: Option<Problem>,
}

/// Starts the thread, which ends with the server.
pub(crate) fn start(settings: Settings) -> io::Result<(Sender<Job>, Receiver<Outcome>)> {
    let (jobs, taken) = unbounded();
    let (done, outcomes) = unbounded();
    thread::Builder::new()
        .name("fitting".to_owned())
        // As much as the thread that `mist` compiles on has.
        .stack_size(8 << 20)
        .spawn(move || work(&settings.options(), &taken, &done))?;
    Ok((jobs, outcomes))
}

fn work(options: &Options, jobs: &Receiver<Job>, done: &Sender<Outcome>) {
    // The last text of each file.
    let mut waiting: IndexMap<String, Job> = IndexMap::new();
    loop {
        let job = if waiting.is_empty() {
            jobs.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            jobs.recv_timeout(PAUSE)
        };
        match job {
            Ok(job) => {
                waiting.insert(job.uri.clone(), job);
            }
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {
                let Some((uri, job)) = waiting.shift_remove_index(0) else {
                    continue;
                };
                let problem = compile(&job.text, &job.files, options);
                let outcome = Outcome {
                    uri,
                    revision: job.revision,
                    problem,
                };
                if done.send(outcome).is_err() {
                    return;
                }
            }
        }
    }
}

/// Why a text without errors doesn't compile, if it doesn't.
pub(crate) fn compile(text: &str, files: &Files, options: &Options) -> Option<Problem> {
    let compiled = |speed: bool| {
        let mut sources = files.sources(text);
        let options = Options {
            speed,
            ..options.clone()
        };
        // An error of the compiler itself is none of the program.
        let compile = || compile_files(&mut sources, &options).err();
        catch_unwind(AssertUnwindSafe(compile)).unwrap_or(None)
    };
    // The smallest program is found soon, and is one of those tried for speed: if it
    // fits, one of those does (DECISIONS.md V8).
    compiled(false)?;
    let error = compiled(true)?;
    if matches!(error, CompileError::Syntax(_) | CompileError::Source(_)) {
        return None; // a module changed on the disk since
    }
    // It is about the whole program: its first line that says anything shows it.
    let first = tokenize(text).ok()?.first()?.span.start;
    let line = text
        .chars()
        .skip(first)
        .take_while(|c| !matches!(c, '\r' | '\n'));
    let message = error.to_string();
    Some(Problem {
        start: first,
        end: first + line.count().max(1),
        // The report that follows is a table.
        message: message.lines().next().unwrap_or_default().to_owned(),
        rule: error.rule(),
        is_warning: false,
    })
}
