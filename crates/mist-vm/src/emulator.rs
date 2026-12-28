//! An MLOG emulator, for testing code generation (CODEGEN.md §9).
//!
//! It runs MLOG text, one line per instruction, for the instructions code
//! generation emits. Values follow the reference interpreter's model, so the
//! two can be compared; `true` and `false` are 1 and 0, as in MLOG.
//!
//! The text may be anyone's. What it can't run is a [`Fault`], which says where.

mod extra;

use std::cell::RefCell;
use std::error::Error;
use std::fmt;
use std::rc::Rc;

use mist::content::Content;
use mist::intern::Name;
use mist::mlog::text::{operands, tokens};
use mist::mlog::{Cmp, OpKind, Value, evaluate};
use mist::numbers::{assembler_value, pack_color, unpack_color};
use rustc_hash::{FxHashMap, FxHashSet};

use self::extra::Extra;
use crate::world::{Processor, block_name, content_id, lookup, object};
use crate::{Ending, Outcome, World, rand_stand_in};

/// What the game's buffers hold (`LExecutor`), kept to with
/// [`Options::buffers`].
const TEXT_BUFFER: usize = 400;
const DRAW_BUFFER: usize = 256;

/// The ticks' worth of instructions a processor can save up while it waits
/// (`LogicBlock.maxInstructionScale`).
const ACCUMULATED_MAX: f64 = 5.0;

/// The seconds `wait` counts each tick.
const TICK: f32 = 1.0 / 60.0;

pub const STEPS: u64 = 2_000_000;

#[derive(Clone, Debug)]
pub struct Options {
    pub content: Content,
    /// The values of built-in variables, by their names without `@`.
    pub builtins: FxHashMap<Name, Value>,
    /// Whether a jump to line 0 starts a new run.
    pub restarts_at_zero: bool,
    /// [`World::block`].
    pub block: Option<Name>,
    /// Instructions per tick, for [`run_linked`].
    pub ipt: u32,
    /// Whether text and drawing past what the game's buffers hold is lost, as
    /// in game. Off, a test sees everything a program prints.
    pub buffers: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            content: Content::new(),
            builtins: FxHashMap::default(),
            restarts_at_zero: false,
            block: None,
            ipt: 1,
            buffers: false,
        }
    }
}

/// An instruction that the emulator can't run: one that isn't MLOG, or that it
/// doesn't model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
    /// Its line, counted from 0 as jumps count.
    pub line: usize,
    pub text: String,
    pub message: String,
}

impl Fault {
    fn new(line: usize, text: impl Into<String>, message: String) -> Fault {
        let text = text.into();
        Fault {
            line,
            text,
            message,
        }
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}, '{}': {}", self.line, self.text, self.message)
    }
}

impl Error for Fault {}

/// What a token stands for.
#[derive(Clone, Copy)]
enum Meaning {
    Constant(Value),
    Counter,
    Unit,
    /// A variable. While nothing sets it, one named as a linked block is that
    /// block (MINDUSTRY.md W1), and any other `null`.
    Variable(Value),
}

/// The test of a `jump` or a `select` (`ConditionOp`).
#[derive(Clone, Copy)]
enum Test {
    Always,
    StrictEqual,
    Cmp(Cmp),
}

impl Test {
    fn parse(text: &str) -> Result<Test, String> {
        Ok(match text {
            "always" => Test::Always,
            "strictEqual" => Test::StrictEqual,
            _ => Test::Cmp(Cmp::parse(text).ok_or_else(|| format!("no test '{text}'"))?),
        })
    }

    fn holds(self, a: Value, b: Value) -> bool {
        match self {
            Test::Always => true,
            Test::StrictEqual => strictly_equal(a, b),
            Test::Cmp(cmp) => cmp.holds(a, b),
        }
    }
}

/// Exactly the same number, or the same object. `null` isn't 0, as it is for
/// `equal`.
fn strictly_equal(a: Value, b: Value) -> bool {
    a.is_object() == b.is_object()
        && if a.is_object() {
            a == b
        } else {
            a.number() == b.number()
        }
}

/// What a line does. Its operands stay in its tokens.
#[derive(Clone, Copy)]
enum Action {
    Set,
    Op(OpKind),
    /// An `op` that Mist has no operator or function for.
    Extra(Extra),
    Rand,
    Jump(usize, Test),
    Select(Test),
    Read,
    Write,
    Lookup,
    Wait,
    /// Any other, by its keyword.
    Other,
}

struct Line {
    action: Action,
    tokens: Vec<Name>,
    meanings: Vec<Meaning>,
}

impl Line {
    fn parse(text: &str, meaning: &mut impl FnMut(Name) -> Meaning) -> Result<Line, String> {
        let tokens: Vec<Name> = tokens(text).into_iter().map(Name::new).collect();
        if let Some(open) = tokens.iter().find(|t| t.starts_with('"') && !is_closed(t)) {
            return Err(format!("the string {open} isn't closed"));
        }
        let least = least_tokens(&tokens);
        if tokens.len() < least {
            let given = tokens.len() - 1;
            return Err(format!("it needs {} operands, not {given}", least - 1));
        }
        let word = |n: usize| tokens[n].as_str();
        let action = match word(0) {
            "set" => Action::Set,
            "op" => match OpKind::parse(word(1)) {
                Some(kind) if kind.is_unary() || tokens.len() > 4 => Action::Op(kind),
                None if word(1) == "rand" => Action::Rand,
                None => Action::Extra(Extra::parse(word(1), tokens.len() - 3)?),
                Some(kind) => return Err(format!("'op {kind}' takes two operands")),
            },
            "jump" => {
                let line = word(1).parse();
                let line = line.map_err(|_| format!("'{}' isn't a line", word(1)))?;
                Action::Jump(line, Test::parse(word(2))?)
            }
            "select" => Action::Select(Test::parse(word(2))?),
            "read" => Action::Read,
            "write" => Action::Write,
            "lookup" => Action::Lookup,
            "wait" => Action::Wait,
            _ => Action::Other,
        };
        let meanings = tokens.iter().map(|t| meaning(*t)).collect();
        Ok(Line {
            action,
            tokens,
            meanings,
        })
    }

    fn text(&self) -> String {
        let words: Vec<&str> = self.tokens.iter().map(|t| t.as_str()).collect();
        words.join(" ")
    }
}

/// Whether a string literal ends with a quote of its own.
fn is_closed(literal: &str) -> bool {
    let Some(text) = literal[1..].strip_suffix('"') else {
        return false;
    };
    let escapes = text.bytes().rev().take_while(|b| *b == b'\\').count();
    escapes % 2 == 0
}

/// The fewest tokens with which an instruction says all that running it reads.
fn least_tokens(tokens: &[Name]) -> usize {
    let word = |n: usize| tokens.get(n).map_or("", |t| t.as_str());
    match word(0) {
        "set" | "getlink" => 3,
        "op" | "read" | "write" | "lookup" | "sensor" => 4,
        "jump" if word(2) == "always" => 3,
        "jump" => 5,
        "packcolor" | "unpackcolor" => 6,
        "select" => 7,
        "radar" | "uradar" => 8,
        "ulocate" => 9,
        "getblock" => 5,
        "fetch" => 4,
        "cutscene" if word(1) == "stop" => 2,
        "weathersense" | "getflag" | "cutscene" => 3,
        "message" => 4,
        "spawn" | "query" => 7,
        "ucontrol" => match word(1) {
            "getBlock" | "build" => 7,
            "within" => 6,
            _ => 2,
        },
        "end" | "stop" => 1,
        _ => 2,
    }
}

pub struct Emulator {
    lines: Rc<[Line]>,
    /// What each token of the program stands for.
    meanings: FxHashMap<Name, Meaning>,
    options: Options,
    /// The variables that exist: those the program names (DOCS §5.5).
    exists: FxHashSet<Name>,
    pub variables: FxHashMap<Name, Value>,
    pub world: World,
    pub printed: Vec<String>,
    /// The instructions run so far: the dynamic instruction count (DOCS
    /// §8.1).
    pub executed: u64,
    /// How often each line ran.
    pub counts: Vec<u64>,
    /// Ticks run by [`run_linked`].
    pub ticks: u64,
    /// The next line. A `set` may leave a fraction, as in game.
    counter: f64,
    /// The first entry of `printed` still in the text buffer.
    flushed: usize,
    /// The commands in the draw buffer.
    drawn: usize,
    /// The lines [`run_linked`] may still run, as the game counts them.
    accumulator: f64,
    /// Whether the last line run ended the processor's tick.
    yielded: bool,
    /// Whether `wait` takes ticks (`run_linked`), not one line.
    timed: bool,
    /// The seconds each `wait` has waited, by line.
    waiting: FxHashMap<usize, f64>,
    /// The character codes of each string read so far.
    codes: FxHashMap<Name, Rc<[u32]>>,
}

/// Runs `text` from line 0 until it ends, stops or times out.
pub fn emulate(text: &str, options: Options) -> Result<Outcome, Fault> {
    Emulator::new(text, options)?.run(STEPS, 1)
}

/// What a string literal holds. A code that is no character, half of a
/// surrogate pair, is kept in a plane of its own (`code_of` takes it back):
/// arrays kept in strings have such codes (STORAGE.md §5.8).
fn unescape(literal: &str) -> String {
    let text = &literal[1..literal.len() - 1];
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        let code = rest
            .strip_prefix('u')
            .and_then(|r| r.get(..4))
            .filter(|digits| digits.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|digits| u32::from_str_radix(digits, 16).ok());
        if let Some(code) = code {
            let kept = char::from_u32(code).or_else(|| char::from_u32(code + SURROGATES));
            out.push(kept.expect("a character"));
            rest = &rest[5..];
            continue;
        }
        let mut chars = rest.chars();
        match chars.next() {
            Some('n') => out.push('\n'),
            Some(c @ ('"' | '\\')) => out.push(c),
            // An unknown escape is no escape: its backslash stays.
            Some(c) => out.extend(['\\', c]),
            None => out.push('\\'),
        }
        rest = chars.as_str();
    }
    out + rest
}

const SURROGATES: u32 = 0x10_0000;

/// A stand-in for the text that `localeprint` adds.
pub(crate) fn locale_text(name: Value) -> String {
    format!("<locale {}>", name.printed())
}

/// What `printchar` appends: a character, or a stand-in for content's icon.
pub(crate) fn printed_char(x: Value) -> Option<String> {
    match x {
        Value::Object(name) => name.starts_with('@').then(|| format!("<{}>", &name[1..])),
        Value::Null => None,
        _ => {
            let code = x.number().floor() as i64 as u32 & 0xFFFF;
            let c = char::from_u32(code).or_else(|| char::from_u32(code + SURROGATES));
            Some(c.expect("a character").to_string())
        }
    }
}

fn code_of(c: char) -> u32 {
    let code = u32::from(c);
    if (SURROGATES + 0xD800..SURROGATES + 0xE000).contains(&code) {
        code - SURROGATES
    } else {
        code
    }
}

/// Whether a token is a linked block's name. Generated variables start with
/// `_`.
fn names_block(token: &str) -> bool {
    let word = token.trim_end_matches(|c: char| c.is_ascii_digit());
    word.len() < token.len()
        && word.starts_with(|c: char| c.is_ascii_lowercase())
        && word.bytes().all(|b| b.is_ascii_alphabetic())
}

impl Emulator {
    /// Reads the whole program: a line that lacks an operand is a fault even if
    /// nothing reaches it. An instruction that isn't modelled is one only when
    /// it runs.
    pub fn new(text: &str, options: Options) -> Result<Emulator, Fault> {
        let mut world = World::default();
        world.block = options.block;
        let mut emulator = Emulator {
            lines: Rc::from([]),
            meanings: FxHashMap::default(),
            exists: FxHashSet::default(),
            variables: FxHashMap::default(),
            printed: Vec::new(),
            executed: 0,
            counts: Vec::new(),
            ticks: 0,
            counter: 0.0,
            flushed: 0,
            drawn: 0,
            accumulator: f64::from(options.ipt),
            yielded: false,
            timed: false,
            waiting: FxHashMap::default(),
            codes: FxHashMap::default(),
            world,
            options,
        };
        // Only a newline ends a line (`LParser`).
        let lines: Rc<[Line]> = text
            .split('\n')
            .filter(|line| !line.trim().is_empty())
            .enumerate()
            .map(|(n, line)| {
                Line::parse(line, &mut |t| emulator.meaning(t))
                    .map_err(|message| Fault::new(n, line, message))
            })
            .collect::<Result<_, _>>()?;
        // Every processor has one, named or not.
        let counter = Name::new("@counter");
        emulator.meaning(counter);
        emulator.exists.insert(counter);
        for line in lines.iter() {
            emulator.exists.extend(operands(&line.tokens));
        }
        emulator.counts = vec![0; lines.len()];
        emulator.lines = lines;
        Ok(emulator)
    }

    /// The instructions of the program.
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    // Variables.

    fn meaning(&mut self, token: Name) -> Meaning {
        if let Some(known) = self.meanings.get(&token) {
            return *known;
        }
        let meaning = if token.starts_with('"') {
            Meaning::Constant(object(unescape(&token)))
        } else if let Some(x) = assembler_value(&token) {
            Meaning::Constant(Value::Number(x))
        } else {
            match token.as_str() {
                "null" => Meaning::Constant(Value::Null),
                "true" => Meaning::Constant(Value::Number(1.0)),
                "false" => Meaning::Constant(Value::Number(0.0)),
                "@counter" => Meaning::Counter,
                "@unit" => Meaning::Unit,
                _ => match token.strip_prefix('@') {
                    Some(name) => Meaning::Constant(self.builtin(token, name)),
                    None if names_block(&token) => Meaning::Variable(object(format!("<{token}>"))),
                    None => Meaning::Variable(Value::Null),
                },
            }
        };
        self.meanings.insert(token, meaning);
        meaning
    }

    /// The value of a built-in: one given, the size of a `lookup` table
    /// (`@itemCount`), or itself, as content is.
    fn builtin(&self, token: Name, name: &str) -> Value {
        if let Some(given) = self.options.builtins.get(&Name::new(name)) {
            return *given;
        }
        let counted = name.strip_suffix("Count").map(Name::new);
        match counted.and_then(|category| self.options.content.get(&category)) {
            Some(names) => Value::Number(names.len() as f64),
            None if name == "links" => Value::Number(self.world.links as f64),
            None => Value::Object(token),
        }
    }

    fn value(&self, line: &Line, n: usize) -> Value {
        self.meant(line.tokens[n], line.meanings[n])
    }

    fn meant(&self, token: Name, meaning: Meaning) -> Value {
        match meaning {
            Meaning::Constant(x) => x,
            Meaning::Counter => Value::Number(self.counter),
            Meaning::Unit => self.world.bound,
            Meaning::Variable(unset) => self.variables.get(&token).copied().unwrap_or(unset),
        }
    }

    /// What a token of the program holds.
    pub fn get(&self, token: Name) -> Value {
        match self.meanings.get(&token) {
            Some(meaning) => self.meant(token, *meaning),
            None => Value::Null,
        }
    }

    pub fn set(&mut self, name: Name, value: Value) {
        if name == "@counter" {
            // An object leaves the number, and so the next line, as it was
            // (LVar.set, LVar.setnum).
            if !value.is_object() {
                self.counter = value.number();
            }
        } else if !name.starts_with('@') && !matches!(name.as_str(), "null" | "true" | "false") {
            // Anything else is a constant, which can't be written.
            self.variables.insert(name, value);
        }
    }

    /// What a processor's `read` by `name` gives (`LogicBuild.read`).
    fn variable(&self, name: Name) -> Value {
        if self.exists.contains(&name) {
            self.get(name)
        } else {
            Value::Null
        }
    }

    // Running.

    /// Runs from line 0. MLOG starts the program over at `end` or past the
    /// last line, keeping every variable: `runs` runs happen before the
    /// outcome is [`Ending::End`].
    pub fn run(&mut self, steps: u64, mut runs: u32) -> Result<Outcome, Fault> {
        self.counter = 0.0;
        let mut steps = steps;
        loop {
            if self.counter >= self.lines.len() as f64 {
                // Also past a `set @counter` this far.
                runs -= 1;
                if runs == 0 {
                    return Ok(self.outcome(Ending::End));
                }
                self.counter = 0.0;
            }
            let Some(left) = steps.checked_sub(1) else {
                return Ok(self.outcome(Ending::Timeout));
            };
            steps = left;
            match self.step()? {
                Some(Ending::End) if runs > 1 => {
                    runs -= 1;
                    self.counter = 0.0;
                }
                Some(ending) => return Ok(self.outcome(ending)),
                None => {}
            }
        }
    }

    fn outcome(&self, ending: Ending) -> Outcome {
        Outcome {
            printed: self.printed.clone(),
            ending,
            log: self.world.log.clone(),
            overflow: false,
        }
    }

    /// Runs the next line (`LExecutor.runOnce`). Returns how the run ended,
    /// if it did.
    fn step(&mut self) -> Result<Option<Ending>, Fault> {
        self.yielded = false;
        if self.lines.is_empty() {
            return Ok(Some(Ending::End));
        }
        if !(0.0..self.lines.len() as f64).contains(&self.counter) {
            self.counter = 0.0;
        }
        let lines = Rc::clone(&self.lines);
        let at = self.counter as usize;
        self.counter += 1.0;
        self.executed += 1;
        self.counts[at] += 1;
        let line = &lines[at];
        self.execute(line, at)
            .map_err(|message| Fault::new(at, line.text(), message))
    }

    /// `WaitI`: ends the tick, and comes back to this line until the time is
    /// up. A `wait` of 0 or less ends the tick only.
    fn wait(&mut self, at: usize, seconds: f64) {
        let waited = self.waiting.get(&at).copied().unwrap_or(0.0);
        if seconds > 0.0 && waited < seconds {
            self.counter -= 1.0;
            let more = (waited + f64::from(TICK)) as f32;
            self.waiting.insert(at, f64::from(more));
            self.yielded = true;
            return;
        }
        self.waiting.insert(at, 0.0);
        self.yielded = seconds <= 0.0;
        self.world.wait(seconds);
    }

    /// Runs one tick's lines (`LogicBlock.updateTile`), calling `after` with
    /// how the run ended after each, if it did, until that gives something.
    /// The lines a `wait` leaves unused are saved up, to a limit.
    fn tick<T>(
        &mut self,
        mut after: impl FnMut(&mut Emulator, Option<Ending>) -> Option<T>,
    ) -> Result<Option<T>, Fault> {
        let ipt = f64::from(self.options.ipt);
        self.accumulator = self.accumulator.min(ACCUMULATED_MAX * ipt);
        while self.accumulator >= 1.0 {
            let ending = self.step()?;
            if let Some(result) = after(self, ending) {
                return Ok(Some(result));
            }
            if self.yielded {
                break;
            }
            self.accumulator -= 1.0;
        }
        self.accumulator += ipt;
        Ok(None)
    }

    fn execute(&mut self, line: &Line, at: usize) -> Result<Option<Ending>, String> {
        let t = &line.tokens;
        let v = |n: usize| self.value(line, n);
        let restarts = self.options.restarts_at_zero;
        match line.action {
            Action::Set => {
                self.set(t[1], v(2));
                if t[1] == "@counter" && self.counter == 0.0 && restarts {
                    return Ok(Some(Ending::End));
                }
            }
            Action::Op(kind) => {
                // A unary op's second operand is unused: it may only declare a
                // name (CODEGEN.md G16).
                let result = if kind.is_unary() {
                    evaluate(kind, &[v(3)])
                } else {
                    evaluate(kind, &[v(3), v(4)])
                };
                self.set(t[2], Self::plain(result));
            }
            Action::Extra(op) => {
                let second = if t.len() > 4 { v(4) } else { Value::Null };
                self.set(t[2], op.evaluate(v(3), second));
            }
            Action::Rand => self.set(t[2], rand_stand_in(v(3))),
            Action::Jump(target, test) => {
                let taken = matches!(test, Test::Always) || test.holds(v(3), v(4));
                if taken {
                    self.counter = target as f64;
                    if target == 0 && restarts {
                        return Ok(Some(Ending::End));
                    }
                }
            }
            Action::Select(test) => {
                // SelectI: result = op.test(comp0, comp1) ? a : b.
                let taken = matches!(test, Test::Always) || test.holds(v(3), v(4));
                self.set(t[1], if taken { v(5) } else { v(6) });
            }
            Action::Read => {
                let value = self.read(line)?;
                self.set(t[1], value);
            }
            Action::Write if t[2] == "@this" => {
                if let (value, Value::Object(name)) = (v(1), v(3))
                    && self.exists.contains(&name)
                {
                    self.set(name, value);
                }
            }
            Action::Lookup => {
                let found = lookup(&t[1], v(3), &self.options.content);
                self.set(t[2], found);
            }
            Action::Wait if self.timed => {
                let seconds = v(1).number();
                self.wait(at, seconds);
            }
            Action::Write | Action::Wait => self.act(line)?,
            Action::Other => return self.other(line),
        }
        Ok(None)
    }

    /// MLOG has no bools: a comparison gives 1 or 0.
    fn plain(x: Value) -> Value {
        match x {
            Value::Bool(_) => Value::Number(x.number()),
            _ => x,
        }
    }

    fn read(&mut self, line: &Line) -> Result<Value, String> {
        let (source, address) = (self.value(line, 2), self.value(line, 3));
        let token = line.tokens[2];
        if token == "@this" {
            return Ok(match address {
                Value::Object(name) => self.variable(name),
                _ => {
                    let k = address.integer();
                    let linked = usize::try_from(k).is_ok_and(|k| k < self.world.links);
                    if linked {
                        object(format!("<link{k}>"))
                    } else {
                        Value::Null
                    }
                }
            });
        }
        // ReadI on a string, or on a variable that holds one: the character
        // code; NaN out of range, which leaves @counter as it is (falls
        // through). A generated `_s0` holds text even where it looks like
        // content, as "@AB" does.
        if let Value::Object(text) = source
            && (token.starts_with('"') || token.starts_with("_s") || holds_text(source))
        {
            let codes = self
                .codes
                .entry(text)
                .or_insert_with(|| text.chars().map(code_of).collect());
            let code = usize::try_from(address.integer())
                .ok()
                .and_then(|k| codes.get(k));
            return Ok(code.map_or(Value::Null, |c| Value::Number(f64::from(*c))));
        }
        let index = line.tokens[3];
        let written = self
            .world
            .execute(&line.tokens, |t| if t == index { address } else { source })?;
        Ok(written[0].1)
    }

    /// Runs a line in the world.
    fn act(&mut self, line: &Line) -> Result<(), String> {
        let values: Vec<Value> = (0..line.tokens.len())
            .map(|n| self.value(line, n))
            .collect();
        let get = |t: Name| {
            let n = line.tokens.iter().position(|x| *x == t);
            values[n.expect("a token of the line")]
        };
        for (name, value) in self.world.execute(&line.tokens, get)? {
            self.set(name, value);
        }
        Ok(())
    }

    fn other(&mut self, line: &Line) -> Result<Option<Ending>, String> {
        let t = &line.tokens;
        let v = |n: usize| self.value(line, n);
        match t[0].as_str() {
            "print" => self.print(v(1)),
            "printchar" => {
                if let Some(c) = printed_char(v(1)) {
                    self.append(c);
                }
            }
            "format" => self.format(&v(1).printed()),
            "printflush" => {
                self.flushed = self.printed.len();
                self.act(line)?;
            }
            "end" => return Ok(Some(Ending::End)),
            "stop" => {
                self.counter -= 1.0; // it stays on this line (StopI)
                return Ok(Some(Ending::Stop));
            }
            "sensor" => match self.content_id(line) {
                Some(id) => self.set(t[1], id),
                None => self.act(line)?,
            },
            "packcolor" => {
                let color = pack_color([v(2), v(3), v(4), v(5)].map(|x| x.number()));
                self.set(t[1], Value::Number(color));
            }
            "unpackcolor" => {
                for (n, x) in (1..5).zip(unpack_color(v(5).number())) {
                    self.set(t[n], Value::Number(x));
                }
            }
            "localeprint" => {
                let text = locale_text(v(1));
                self.append(text);
            }
            "message" => {
                self.flushed = self.printed.len();
                self.act(line)?;
            }
            "setmarker" if t[1] == "flushText" => {
                self.flushed = self.printed.len();
                self.act(line)?;
            }
            "draw" => {
                if !self.options.buffers || self.drawn < DRAW_BUFFER {
                    self.act(line)?;
                    self.drawn += 1;
                }
            }
            "drawflush" => {
                self.act(line)?;
                self.drawn = 0;
            }
            _ => self.act(line)?,
        }
        Ok(None)
    }

    /// The `lookup` index `sensor … @id` gives for content (`getLogicId`).
    fn content_id(&self, line: &Line) -> Option<Value> {
        if line.tokens[3] != "@id" {
            return None;
        }
        content_id(self.value(line, 2).object()?, &self.options.content)
    }

    // Text.

    /// FormatI: replaces the first placeholder with the lowest number, `{0}`
    /// to `{9}`, in the text buffer. It may have been printed in parts: `text`
    /// then goes where it starts.
    fn format(&mut self, text: &str) {
        let buffer = self.printed[self.flushed..].concat();
        let bytes = buffer.as_bytes();
        let found = (0..bytes.len().saturating_sub(2))
            .filter(|&k| bytes[k] == b'{' && bytes[k + 1].is_ascii_digit() && bytes[k + 2] == b'}')
            .min_by_key(|&k| bytes[k + 1]);
        let Some(start) = found else {
            return;
        };
        // Where each entry starts in the buffer.
        let mut at = 0;
        for entry in &mut self.printed[self.flushed..] {
            let from = start.max(at);
            let to = (start + 3).min(at + entry.len());
            let next = at + entry.len();
            if from < to {
                let put = if start >= at { text } else { "" };
                entry.replace_range(from - at..to - at, put);
            }
            at = next;
        }
        if self.options.buffers {
            let length = buffer.chars().count() - 3 + text.chars().count();
            let mut over = length.saturating_sub(TEXT_BUFFER);
            while over > 0 {
                let mut last = self.printed.pop().expect("printed text");
                let kept = last.chars().count().saturating_sub(over);
                over -= last.chars().count() - kept;
                if kept > 0 {
                    last = last.chars().take(kept).collect();
                    self.printed.push(last);
                }
            }
        }
    }

    /// PrintI: an object's text is cut where the buffer is full.
    fn print(&mut self, x: Value) {
        let mut text = x.printed();
        if self.options.buffers && x.is_object() {
            let room = TEXT_BUFFER.saturating_sub(self.buffered());
            text = text.chars().take(room).collect();
        }
        self.append(text);
    }

    fn append(&mut self, text: String) {
        if !self.options.buffers || self.buffered() < TEXT_BUFFER {
            self.printed.push(text);
        }
    }

    fn buffered(&self) -> usize {
        self.printed[self.flushed..]
            .iter()
            .map(|s| s.chars().count())
            .sum()
    }
}

/// Whether a value is a string, not content or a building.
fn holds_text(x: Value) -> bool {
    x.object()
        .is_some_and(|text| !text.starts_with('@') && block_name(x).is_none())
}

/// An emulated processor's variables, as another processor's `read` and
/// `write` reach them by name: only names its program uses exist, so a write
/// to any other name is lost (DOCS §5.5).
impl Processor for Emulator {
    fn read(&self, name: Name) -> Value {
        self.variable(name)
    }

    fn write(&mut self, name: Name, value: Value) {
        if self.exists.contains(&name) {
            self.set(name, value);
        }
    }
}

/// Runs `main` once, from line 0, with processors linked to it under the names
/// of `helpers` (CALLS.md C7, C8), as the game runs them: each tick, every
/// processor in turn, `main` first, runs as many lines as its `ipt`, each from
/// its own instruction pointer. A `wait` ends a processor's tick until its
/// time is up. A helper starts over whenever it ends and is idle once it
/// stops. What a helper does to the world is added to `main`'s log at the end of the
/// helper's tick. `steps` bounds the lines `main` runs; `main.ticks` counts the ticks,
/// the last one included.
pub fn run_linked(
    main: &mut Emulator,
    helpers: &[(Name, Rc<RefCell<Emulator>>)],
    steps: u64,
) -> Result<Outcome, Fault> {
    let start = |processor: &mut Emulator| {
        processor.counter = 0.0;
        processor.accumulator = f64::from(processor.options.ipt);
        processor.timed = true;
    };
    start(main);
    for (name, helper) in helpers {
        let linked: Rc<RefCell<dyn Processor>> = helper.clone();
        main.world.processors.insert(*name, linked);
        start(&mut helper.borrow_mut());
    }
    let mut stopped = vec![false; helpers.len()];
    let mut steps = steps;
    main.ticks = 0;
    loop {
        main.ticks += 1;
        let ending = main.tick(|main, ending| {
            if ending.is_some() {
                return ending;
            }
            if main.counter >= main.lines.len() as f64 {
                return Some(Ending::End);
            }
            match steps.checked_sub(1) {
                Some(left) => {
                    steps = left;
                    None
                }
                None => Some(Ending::Timeout),
            }
        })?;
        if let Some(ending) = ending {
            return Ok(main.outcome(ending));
        }
        for ((name, helper), stopped) in helpers.iter().zip(&mut stopped) {
            if *stopped {
                continue;
            }
            let stop = helper.borrow_mut().tick(|helper, ending| match ending {
                Some(Ending::Stop) => Some(()),
                Some(Ending::End) => {
                    helper.counter = 0.0;
                    None
                }
                _ => None,
            });
            let stop = stop.map_err(|mut fault| {
                fault.message += &format!(" (on {name})");
                fault
            })?;
            *stopped = stop.is_some();
            let done = helper.borrow_mut().world.take_log();
            main.world.log.extend(done);
        }
    }
}
