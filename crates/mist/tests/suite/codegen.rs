//! Code generation (CODEGEN.md): the MLOG runs as the program does, and has the
//! shape each decision asks for.

use mist::analysis::dominators::{Dominators, loops};
use mist::calls::{plan_calls, prepare_calls};
use mist::codegen::{self, CodegenError, LIMIT, Output, generate_any};
use mist::intern::Name;
use mist::ir::*;
use mist::storage::{Options, StorageError, Strategy, Tables, select_storage};
use mist_vm::{Emulator, Ending, Outcome, check, emulator};
use rayon::prelude::*;

use crate::storage::{configs, memory, numbers_only, prefer};
use crate::{assert_has, assert_lacks, behavior, count, layout_of, optimized};

pub const FIB: &str = "func fib(n: number) -> number { if n < 2 then { n } else \
     { fib(n - 1) + fib(n - 2) } } print(fib(10));";

/// Through every stage before code generation.
pub fn try_planned(
    source: &str,
    options: &Options,
    stack: Option<&'static str>,
) -> Result<Program, StorageError> {
    let mut program = optimized(source);
    prepare_calls(&mut program, false, 0);
    select_storage(&mut program, options)?;
    plan_calls(&mut program, stack.map(Name::new))?;
    Ok(program)
}

#[track_caller]
pub fn planned(source: &str, options: &Options) -> Program {
    try_planned(source, options, None).unwrap_or_else(|e| panic!("{source}: {e}"))
}

#[track_caller]
pub fn plain(source: &str) -> Program {
    planned(source, &Options::default())
}

/// A stack in memory.
fn with_stack(source: &str) -> Program {
    let planned = try_planned(source, &memory(&["cell1"]), Some("bank1"));
    planned.unwrap_or_else(|e| panic!("{source}: {e}"))
}

pub const DEFAULT: codegen::Options = codegen::Options {
    declare_unreached: true,
    duplicate: true,
};

/// Declarations on the first run, before the program.
const FIRST: codegen::Options = codegen::Options {
    declare_unreached: false,
    ..DEFAULT
};

pub const DRAFT: codegen::Options = codegen::Options {
    declare_unreached: false,
    duplicate: false,
};

#[track_caller]
pub fn generate(program: &Program, options: codegen::Options) -> Output {
    codegen::generate(program, options).unwrap_or_else(|e| panic!("{e}"))
}

/// The MLOG of the program, and what running it took.
pub struct Ran {
    pub output: Output,
    pub outcome: Outcome,
    pub counts: Vec<u64>,
}

impl Ran {
    pub fn lines(&self) -> Vec<&str> {
        self.output.text.lines().collect()
    }

    pub fn printed(&self) -> String {
        self.outcome.printed.concat()
    }

    /// How many times lines that match `pattern` ran.
    pub fn executed(&self, pattern: &str) -> u64 {
        let counted = self.output.text.lines().zip(&self.counts);
        let matching = counted.filter(|(line, _)| starts_like(line, pattern));
        matching.map(|(_, n)| n).sum()
    }
}

pub fn emulated(program: &Program, output: Output, runs: u32) -> Ran {
    let mut emulator = Emulator::new(&output.text, check::options(program, &output)).unwrap();
    let outcome = emulator.run(100_000, runs).unwrap();
    Ran {
        output,
        outcome,
        counts: emulator.counts,
    }
}

pub fn ran(program: &Program) -> Ran {
    emulated(program, generate(program, DEFAULT), 1)
}

/// The same, for a program that must print what the interpreter does.
#[track_caller]
pub fn ran_right(program: &Program) -> Ran {
    let ran = ran(program);
    let reference = check::reference(program, None);
    assert!(
        check::is_same(&ran.outcome, &reference),
        "{:?} is not {reference:?}\n{}",
        ran.outcome,
        ran.output.text
    );
    ran
}

/// What the unoptimized program prints, as MLOG does.
pub fn expected(source: &str) -> Vec<String> {
    let options = mist_vm::interpreter::Options {
        mlog_print: true,
        ..Default::default()
    };
    mist_vm::interpret(&crate::lowered(source), &options).printed
}

/// Whether the first words of `line` match the words of `pattern`, where `*` is
/// any word and `#` ends in any number.
pub fn starts_like(line: &str, pattern: &str) -> bool {
    let words = line.split(' ').map(Some).chain(std::iter::repeat(None));
    pattern
        .split(' ')
        .zip(words)
        .all(|(p, word)| match (p, word) {
            (_, None) => false,
            ("*", _) => true,
            (p, Some(word)) => match p.strip_suffix('#') {
                Some(head) => word
                    .strip_prefix(head)
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())),
                None => p == word,
            },
        })
}

/// Whether the whole of `line` matches the pattern.
pub fn like(line: &str, pattern: &str) -> bool {
    line.split(' ').count() == pattern.split(' ').count() && starts_like(line, pattern)
}

pub fn some_like(text: &str, pattern: &str) -> bool {
    text.lines().any(|line| like(line, pattern))
}

fn spans(program: &Program) -> &[Spanned] {
    &program.storage.as_ref().unwrap().spans
}

fn packed(program: &Program) -> &[(Name, u64, u64)] {
    &program.storage.as_ref().unwrap().packed
}

fn pack(options: Options) -> Options {
    Options {
        pack: true,
        ..options
    }
}

// Every program on every configuration.

/// The configurations of storage, and a stack in memory.
pub fn setups() -> Vec<(Options, Option<&'static str>)> {
    let configs = configs().into_iter().map(|options| (options, None));
    configs
        .chain([(memory(&["cell1"]), Some("bank1"))])
        .collect()
}

#[test]
fn generated_mlog_behaves_as_the_planned_program() {
    let setups = setups();
    let failed: Vec<String> = behavior::programs()
        .par_iter()
        .flat_map(|source| {
            setups
                .par_iter()
                .enumerate()
                .filter_map(move |(k, (options, stack))| {
                    let program = try_planned(source, options, *stack).unwrap();
                    let ran = ran(&program);
                    let reference = check::reference(&program, None);
                    let mut is_right = check::is_same(&ran.outcome, &reference);
                    // MLOG starts over at `end` with every variable kept, `_sp`
                    // included (§5).
                    if ran.outcome.ending == Ending::End {
                        let twice = emulated(&program, ran.output.clone(), 2);
                        is_right &= twice.outcome.ending == Ending::End
                            && twice.printed() == ran.printed().repeat(2);
                    }
                    (!is_right || ran.output.lines > LIMIT).then(|| format!("{k}: {source}"))
                })
        })
        .collect();
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn every_jump_is_a_line_number() {
    for source in behavior::programs() {
        let output = generate(&plain(&source), DEFAULT);
        for line in output.text.lines().filter(|line| line.starts_with("jump ")) {
            let target: usize = line.split(' ').nth(1).unwrap().parse().unwrap();
            assert!(target < output.lines, "{line}");
        }
        assert_eq!(output.text.lines().count(), output.lines);
    }
}

// Literal output: the interpreter shares the lowering, so it can't catch a
// mistake there.

/// floor(x / d) runs as one idiv where the quotient is finite, and keeps floor's
/// 0 for a division by zero (OPTIMIZE.md O16).
#[test]
fn floor_of_a_quotient_prints_what_idiv_does() {
    let ran = ran(&plain(
        "let mut total = 0; for x in -300..301 do { \
         total += floor(x / 2) * 1000 + floor(x / -0.5); \
         if x == 300 then { print(floor(x / 0)); } } print(\",\"); print(total);",
    ));
    assert_has(&ran.output.text, &["op idiv", "op floor"]);
    let total: i64 = (-300..=300i64)
        .map(|x| x.div_euclid(2) * 1000 - 2 * x)
        .sum();
    assert_eq!(ran.printed(), format!("0,{total}"));
}

/// Returns live on the memory stack (CALLS.md C5): a call pushes its return line,
/// and fib returns by reading it into `@counter`.
#[test]
fn fib_with_a_memory_stack() {
    let ran = ran(&with_stack(FIB));
    let text = &ran.output.text;
    assert!(some_like(text, "write # bank1 _sp"));
    assert_has(text, &["read @counter bank1 _sp"]);
    assert_lacks(text, &["_ret1"]);
    assert_eq!(ran.printed(), "55");
}

/// Parameters every call passes on unchanged are not saved (CALLS.md C9).
#[test]
fn unchanged_recursive_parameters_print_the_same() {
    let cases = [
        (
            "func walk(n: number, m: number, limit: number) -> number { if n >= limit \
             then { 0 } else { (walk(n + 1, m, limit) * 3 + n) % m } } \
             print(walk(0, 1000, 8));",
            "324",
        ),
        (
            "func f(k: number, m: number) -> number { if k <= 0 then { 1 } else \
             { (g(m, k) * 2 + k) % m } } \
             func g(m: number, k: number) -> number { (f(k - 1, m) + m) % 97 } \
             print(f(6, 1000));",
            "84",
        ),
        (
            "func f(n: number, acc: &mut number, m: &number) { if n > 0 then \
             { *acc = (*acc * 3 + n) % *m; f(n - 1, acc, m); *acc += *m % 7; } } \
             let mut t = 1; let m = 1000; f(5, &mut t, &m); print(t);",
            "820",
        ),
    ];
    for (source, printed) in cases {
        for (options, stack) in setups() {
            let program = try_planned(source, &options, stack).unwrap();
            assert_eq!(ran(&program).printed(), printed, "{source}");
        }
    }
}

/// Copy-in happens after every argument is evaluated (DOCS.md §7.3).
#[test]
fn a_borrow_sees_later_argument_writes() {
    let cases = [
        (
            "func g(a: &mut number) -> number { *a = 9; 0 } \
             func f(a: &mut number, b: number) { *a += b; } \
             let mut x = 1; f(&mut x, g(&mut x)); print(x);",
            "9",
        ),
        (
            "func f(a: &number, b: number) -> number { *a + b } \
             let mut x = 1; print(f(&x, { x = 5; 0 }));",
            "5",
        ),
        (
            "func f(a: &mut number, b: number) { *a += 1; } \
             let mut a = [0, 0]; f(&mut a[1], { a[1] = 5; 0 }); print(a[1]);",
            "6",
        ),
    ];
    for (source, printed) in cases {
        assert_eq!(ran(&plain(source)).printed(), printed);
    }
}

/// `land` and `or` on the encoded booleans (IR.md I2, OPTIMIZE.md O18), for every
/// pair of operands.
#[test]
fn and_or_of_bools_print_as_logical_operations() {
    let ran = ran(&plain(
        "let ps = [false, false, true, true]; let qs = [false, true, false, true]; \
         for i in 0..4 do { let p = ps[i]; let q = qs[i]; \
         print(p and q); print(q or p); print(\";\"); }",
    ));
    assert_has(&ran.output.text, &["op land ", "op or "]);
    assert_eq!(ran.printed(), "00;01;01;11;");
}

/// A final `wait` of 0 or less still yields a tick, so it counts as 0 (G10), and a
/// variable wait is never merged.
#[test]
fn constant_waits_merge() {
    let source = "wait(1); wait(0.5); wait(-2); print(1); let n = rand(3); wait(2); wait(n);";
    let ran = ran_right(&plain(source));
    let lines = ran.lines();
    let waits: Vec<&&str> = lines.iter().filter(|x| x.starts_with("wait")).collect();
    assert_eq!(waits[..2], [&"wait 1.5", &"wait 2"]);
    assert_eq!(waits.len(), 3);
}

/// The sieve's first inner passes, copied at constant indices into a packed
/// array, read and write the keyed word by name, with no lookup, and set each word
/// once (G10, STORAGE.md §5.3).
#[test]
fn a_sieve_uses_its_first_words_by_name() {
    let compiled = mist::compile_program(
        "link m = message1; let mut is_composite = [false; 600]; \
         for i in 2..sqrt(600) do { if is_composite[i] then { continue; } \
         let mut j = i * i; while j < 600 do { is_composite[j] = true; j += i; } } \
         for i in 2..600 do { if not is_composite[i] then { print(i); print(\" \"); } } \
         m.print_flush();",
        &mist::Options::default(),
    )
    .unwrap();
    let words = &compiled.program.storage.as_ref().unwrap().words;
    let ran = emulated(&compiled.program, compiled.output.clone(), 1);
    let lines: Vec<Vec<&str>> = ran.lines().iter().map(|x| x.split(' ').collect()).collect();
    // Constant bitwise steps chain (OPTIMIZE.md O14), so 4 (bit 16) may be set
    // together with others.
    let first = ["op", "or", "graphite-press", "graphite-press"];
    let sets_4 = |x: &Vec<&str>| {
        x.starts_with(&first) && x[4].parse::<u64>().is_ok_and(|bits| bits & 16 != 0)
    };
    assert!(lines.iter().any(sets_4), "{}", ran.output.text);
    let is_constant = |x: &Vec<&str>| x[0] == "lookup" && x[3].parse::<u32>().is_ok();
    assert!(!lines.iter().any(is_constant));
    for pair in lines.windows(2) {
        let ors = |x: &[&str]| x[..2] == ["op", "or"] && words.iter().any(|w| *w == x[2]);
        let is_split = pair.iter().all(|x| x.len() > 3 && ors(x)) && pair[1][2] == pair[0][2];
        assert!(!is_split || pair[1][3] != pair[0][2], "{pair:?}");
    }
    let is_prime = |n: &u32| (2..*n).all(|d| !n.is_multiple_of(d));
    let primes: String = (2..600).filter(is_prime).map(|n| format!("{n} ")).collect();
    assert_eq!(ran.printed(), primes);
}

// Calls (§5).

#[test]
fn a_full_keyed_stack_stops() {
    let ran = ran(&plain(
        "func depth(n: number) -> number { if n <= 0 then { 0 } else \
         { 1 + depth(n - 1) } } print(depth(3)); print(depth(300));",
    ));
    assert_has(&ran.output.text, &["lookup block _t0 _sp"]);
    assert_eq!(
        (ran.printed().as_str(), ran.outcome.ending),
        ("3", Ending::Stop)
    );
}

/// Called often enough not to be inlined (CALLS.md C2).
const CALLED: &str = "func f(k: number, x: number) { for j in 0..k do { print(x * j); } } ";

/// The call in each arm returns to the join itself, not to a jump to it (G10).
/// Tail duplication, which could copy the join into the arm in place of the jump,
/// is left out.
#[test]
fn a_call_returns_past_a_jump() {
    let program = plain(&format!(
        "{CALLED}let n = 3 + @tick; f(2, n); \
         if n > 3 then {{ f(3, 1); }} else {{ f(4, 2); }} print(n);"
    ));
    let ran = emulated(&program, generate(&program, DRAFT), 1);
    let lines = ran.lines();
    let sets = lines.iter().filter(|x| like(x, "set _ret# #"));
    let addresses: Vec<usize> = sets
        .map(|x| x.split(' ').next_back().unwrap().parse().unwrap())
        .collect();
    assert_eq!(addresses.len(), 3);
    assert!(addresses.iter().all(|n| !like(lines[*n], "jump # always")));
    assert_eq!(ran.printed(), "040124");
}

/// `k = 2` for every call: `f` writes `k` nowhere, so it reads 2 itself, and `k`
/// is set nowhere (copy propagation past jumps, G10).
#[test]
fn a_parameter_that_always_holds_one_constant_is_never_set() {
    let program = plain(&format!(
        "{CALLED}let n = 3 + @tick; f(2, n); f(2, n + 1); f(2, 7); print(n);"
    ));
    let ran = emulated(&program, generate(&program, DRAFT), 1);
    let text = &ran.output.text;
    assert!(!some_like(text, "set _v# 2"));
    assert!(some_like(text, "jump # lessThan _v# 2"));
    assert_eq!(ran.printed(), "0405074");
}

/// Across calls, a `set` goes only after tail duplication: `k = 9` before the
/// last call is what folds the copy of `f` made there, whose bounds check then
/// always stops (G10).
#[test]
fn a_value_kept_across_a_call_still_reaches_copies_of_the_function() {
    let ran = ran(&plain(
        "func f(a: &Array<number, 4>, n: number, k: number) -> number \
         { let mut s = 0; for i in 0..n do { s += a[k] + n * n; } s } \
         let a = [1, 2, 3, 4]; print(f(&a, 3, 2)); print(f(&a, 0, 9)); \
         print(f(&a, 2, 9));",
    ));
    assert_eq!(
        (ran.printed().as_str(), ran.outcome.ending),
        ("360", Ending::Stop)
    );
    assert_eq!(ran.counts.iter().sum::<u64>(), 18);
}

#[test]
fn uncalled_functions_emit_nothing() {
    let body: String = (0..10).map(|k| format!("print(x + {k}); ")).collect();
    let program = plain(&format!(
        "func big(x: number) {{ {body} }} \
         func unused() {{ big(1); big(2); big(3); }} print(1);"
    ));
    assert!(program.functions.contains_key(&Name::new("big")));
    let output = generate(&program, DEFAULT);
    assert_eq!(output.sizes.keys().collect::<Vec<_>>(), [&Name::default()]);
    assert_eq!(output.text, "print 1\n"); // past the last line, MLOG starts over
}

#[test]
fn a_tail_call_forwards_the_return_address() {
    let ran = ran(&plain(
        "func even(n: number) -> bool { if n == 0 then { true } else { odd(n - 1) } } \
         func odd(n: number) -> bool { if n == 0 then { false } else { even(n - 1) } } \
         print(even(10)); print(even(7));",
    ));
    assert!(some_like(&ran.output.text, "set _ret# _ret#"));
    assert_lacks(&ran.output.text, &["write"]);
    assert_eq!(ran.printed(), "10");
}

/// `f` is called often enough not to be inlined (CALLS.md C2): in a loop of 4
/// passes (`@tick` reads 1), then twice after it. Before tail duplication, which
/// copies the loops' passes and comes after the frames move (G14).
fn called_in_a_loop(body: &str) -> Ran {
    let program = plain(&format!(
        "func f(k: number, x: number) -> number \
         {{ let mut a = 0; for j in 0..k do {{ a += x * j; print(j); }} a }} \
         let n = 3 + @tick; let m = 2 + @tick; let mut s = 0; \
         for i in 0..n do {{ {body} }} \
         print(s); print(f(1, 1)); print(f(2, 2));"
    ));
    let options = codegen::Options {
        duplicate: false,
        ..DEFAULT
    };
    emulated(&program, generate(&program, options), 1)
}

/// The lines from the target of the first jump back up to that jump, and where
/// they start.
fn first_loop(ran: &Ran) -> (usize, Vec<&str>) {
    let lines = ran.lines();
    let found = lines.iter().enumerate().find_map(|(n, line)| {
        let target = line.strip_prefix("jump ")?.split(' ').next()?;
        let target = target.parse().ok().filter(|target| *target <= n)?;
        Some((target, lines[target..=n].to_vec()))
    });
    found.expect("a loop")
}

/// The return address is set once, before the loop, and `m` is computed in `k`
/// itself (G10); only `x = i` changes from one pass to the next (G14).
#[test]
fn invariant_call_frame_setup_moves_out_of_the_loop() {
    let ran = called_in_a_loop("s += f(m, i);");
    let (start, body) = first_loop(&ran);
    assert!(!body.iter().any(|x| x.starts_with("set _ret")));
    assert!(ran.lines()[..start].iter().any(|x| like(x, "set _ret# #")));
    assert_eq!(body.iter().filter(|x| x.starts_with("set")).count(), 1);
    assert_eq!(ran.printed(), "0120120120121800012");
    // Once for the loop, once for each call after it.
    assert_eq!(ran.executed("set _ret1"), 3);
}

/// A call on every other pass: set before the loop, its frame would be set once
/// more than now when the loop never calls (G14).
#[test]
fn call_frame_setup_on_some_passes_only_stays_in_the_loop() {
    let ran = called_in_a_loop("if i % 2 == 0 then { s += f(m, i); }");
    assert!(first_loop(&ran).1.iter().any(|x| x.starts_with("set _ret")));
    assert_eq!(ran.printed(), "012012600012");
    assert_eq!(ran.executed("set _ret1"), 4);
}

/// Two calls to one function in a loop write its return address twice on each
/// pass: it isn't invariant (G14).
#[test]
fn two_calls_in_a_loop_each_set_their_frame() {
    let ran = called_in_a_loop("s += f(m, i); s += f(m, i + 1);");
    let body = first_loop(&ran).1;
    let returns = body.iter().filter(|x| starts_like(x, "set _ret#"));
    assert_eq!(returns.count(), 2);
    assert_eq!(ran.printed(), format!("{}4800012", "012".repeat(8)));
    assert_eq!(ran.executed("set _ret1"), 10);
}

// The end of the program (G8).

/// A `jump … always` to the end becomes a copy of `end` (G10); a conditional jump
/// to it goes to line 0.
#[test]
fn a_final_end_is_left_out_and_jumps_to_it_restart() {
    let program = plain("let x = @tick; if x > 5 then { print(1); }");
    let output = generate(&program, DEFAULT);
    assert!(output.restarts_at_zero && !output.text.ends_with("end\n"));
    assert!(output.text.lines().any(|x| x.starts_with("jump 0 ")));
    // @tick stands in as 1: no print, then a jump to line 0.
    assert_eq!(emulated(&program, output, 3).printed(), "");
    let program = plain("let x = @tick; if x > 5 then { print(1); } else { print(2); }");
    let output = generate(&program, DEFAULT);
    assert_eq!(emulated(&program, output, 3).printed(), "222");
}

/// The loop jumps back to line 0, so a jump there can't also mean "start over":
/// the end stays.
#[test]
fn a_loop_at_line_0_keeps_the_final_end() {
    let output = generate(&plain("repeat { print(@tick); } until @time > 5;"), DEFAULT);
    let lines: Vec<&str> = output.text.lines().collect();
    assert!(lines[lines.len() - 2].starts_with("jump 0 "));
    assert_eq!(lines.last(), Some(&"end"));
    assert!(!output.restarts_at_zero);
}

/// 0 <= i, i < 3 and i + 1 < 3: that i + 1 >= 0 follows (OPTIMIZE.md O20).
#[test]
fn bounds_checks_jump_to_one_stop() {
    let ran = ran_right(&planned(
        "let i = @tick; let mut a = [1, 2, 3]; a[i] = 5; print(a[i + 1]);",
        &memory(&["cell1"]),
    ));
    let lines = ran.lines();
    assert_eq!(lines.last(), Some(&"stop"));
    let jump = format!("jump {} ", lines.len() - 1);
    assert_eq!(lines.iter().filter(|x| x.starts_with(&jump)).count(), 3);
}

// Declarations (G7, G16).

fn keyed() -> Options {
    prefer(Strategy::Keyed, Options::default())
}

/// A branch before the array: its zero stores don't run before every access, so
/// they can't declare its names.
#[test]
fn declarations_come_first_or_after_the_program() {
    let program = planned(
        "let i = @tick; if i > 3 then { print(1); } let mut a = [0; 22]; \
         a[i] = 4; a[i + 20] = 5; print(a[i] + a[21]);",
        &keyed(),
    );
    let twice = emulated(&program, generate(&program, FIRST), 2);
    let lines = twice.lines();
    // The first run only (MINDUSTRY.md §6).
    assert_eq!(lines[0], "jump 6 notEqual _decl 0");
    assert!(lines[1].starts_with("draw triangle graphite-press multi-press"));
    assert_eq!(lines[5], "set _decl 1");
    assert_has(&twice.output.text, &["copper-wall-large"]); // the 19th of 22
    assert_eq!(twice.output.sizes[&Name::new("(declarations)")], 6);
    assert_eq!(twice.printed(), "99");
    assert!(twice.outcome.log.is_empty());
    // After the program, any line that names them declares them: here the zero
    // stores do, so no triangle is left (STORAGE.md §8.3).
    let twice = emulated(&program, generate(&program, DEFAULT), 2);
    assert_lacks(&twice.output.text, &["draw triangle"]);
    assert!(
        !twice
            .output
            .sizes
            .contains_key(&Name::new("(declarations)"))
    );
    assert_eq!(twice.printed(), "99");
}

/// Nothing declares apart from the program itself.
#[track_caller]
fn assert_undeclared(ran: &Ran) {
    assert_lacks(&ran.output.text, &["draw triangle", "_decl"]);
    assert!(!ran.output.sizes.contains_key(&Name::new("(declarations)")));
    assert!(ran.outcome.log.is_empty());
}

/// The zero stores open every run, before any keyed access: they declare the
/// names, and the first-run block goes with its guard.
#[test]
fn names_set_before_any_access_need_no_declaration() {
    let program = planned(
        "let i = @tick; let mut a = [0; 22]; a[i] = 4; a[i + 20] = 5; print(a[i] + a[21]);",
        &keyed(),
    );
    for options in [DEFAULT, FIRST] {
        let twice = emulated(&program, generate(&program, options), 2);
        assert_eq!(
            twice.lines()[..2],
            ["set _v0 @tick", "set graphite-press 0"]
        );
        assert_undeclared(&twice);
        assert_eq!(twice.printed(), "99");
    }
}

/// The stores that open every run come out of the MLOG rewrites as new lines:
/// they name the keyed elements before any access all the same.
#[test]
fn rewritten_lines_before_any_access_declare_names() {
    let source = "let seed = @tick; let mut a = [0; 16]; \
         for i in 0..16 do { a[i] = (i * 7919 + seed * 31) % 101; } \
         let k = @tick % 16; print(a[k]);";
    let compiled = mist::compile_program(source, &mist::Options::default()).unwrap();
    let twice = emulated(&compiled.program, compiled.output, 2);
    let lines = twice.lines();
    assert_eq!(lines[0], "op mul _v0 @tick 31");
    assert!(lines.contains(&"op mod graphite-press _v0 101"));
    assert!(lines.iter().any(|x| x.starts_with("lookup block")));
    assert_undeclared(&twice);
    assert_eq!(twice.printed(), expected(source).concat().repeat(2));
}

/// A keyed stack's names are never stored by name: after the program, they go
/// first into operands lines leave unused.
#[test]
fn unused_operands_declare_keys() {
    let program = planned(FIB, &keyed());
    let twice = emulated(&program, generate(&program, DEFAULT), 2);
    let text = &twice.output.text;
    assert!(some_like(text, "jump # always * *"));
    let declared = &program.storage.as_ref().unwrap().declared;
    let triangles = twice
        .lines()
        .iter()
        .filter(|x| x.starts_with("draw triangle"))
        .count();
    assert!(triangles < declared.len().div_ceil(6));
    let words: Vec<&str> = text.split_whitespace().collect();
    assert!(declared.iter().all(|name| words.contains(&name.as_str())));
    assert_eq!(twice.printed(), "5555");
    // The unused operand doesn't change what a line computes.
    let floor = |text| {
        mist_vm::emulate(text, emulator::Options::default())
            .unwrap()
            .printed
    };
    assert_eq!(floor("op floor r 2.5 kiln\nprint r"), ["2"]);
    assert_eq!(floor("op abs r -3 kiln\nprint r"), ["3"]);
}

/// A write to a constant key is the keyed variable's `set` (G10); `t` would be a
/// string (STORAGE.md §5.8).
#[test]
fn constant_keyed_arrays_are_initialized_on_the_first_run_only() {
    let program = planned(
        "let t = [3, 1, 4, 1, 5]; let mut m = [0, 0, 0]; \
         let i = floor(@time % 5); m[floor(@time % 3)] = t[i]; \
         print(t[i] + m[floor(@time % 2)]);",
        &keyed(),
    );
    let ran = ran(&program);
    let lines = ran.lines();
    let end = lines.iter().position(|x| *x == "set _decl 1").unwrap();
    let writes = |values: &[&str]| -> Vec<usize> {
        let stores = lines.iter().enumerate().filter(|(_, x)| {
            let words: Vec<&str> = x.split(' ').collect();
            words[0] == "set" && !words[1].starts_with('_') && values.contains(&words[2])
        });
        stores.map(|(n, _)| n).collect()
    };
    let (t, m) = (writes(&["3", "1", "4", "5"]), writes(&["0"]));
    assert!(t.len() == 5 && t.iter().all(|n| *n < end));
    assert!(m.len() == 3 && m.iter().all(|n| *n > end)); // it is written later
    let again = emulated(&program, ran.output.clone(), 3);
    assert_eq!(again.printed(), ran.printed().repeat(3));
}

// Limits.

#[test]
fn large_constants_are_rejected() {
    let program = plain("let x = @tick; print(x * 100000000000000000000);");
    let error = codegen::generate(&program, DEFAULT).unwrap_err();
    assert_has(&error.to_string(), &["can't be written as an MLOG number"]);
}

#[test]
fn fractions_are_plain_decimals() {
    let output = generate(
        &plain("let x = @tick; print(x * 0.0000001 + 2.5);"),
        DEFAULT,
    );
    assert_has(&output.text, &["0.0000001"]);
    assert_lacks(&output.text, &["e-"]);
}

#[test]
fn too_large_a_program_reports_functions_and_inlining() {
    let body: String = (0..500)
        .map(|k| format!("print(x * {k} + @tick); "))
        .collect();
    let calls: String = (0..10)
        .map(|k| format!("big({k}); helper({k}); "))
        .collect();
    let program = plain(&format!(
        "func big(x: number) {{ {body} }} func helper(x: number) {{ print(x); }} \
         {calls} print(@tick);"
    ));
    let Err(CodegenError::Unfit(message)) = codegen::generate(&program, DEFAULT) else {
        panic!("it fits");
    };
    let shown = [
        "more than the 1000",
        "big",
        "inlined helper: 10 call site(s)",
    ];
    assert_has(&message, &shown);
    let output = generate_any(&program, DEFAULT).unwrap();
    assert!(output.lines > LIMIT && output.sizes[&Name::new("big")] > 100);
}

/// The loop runs 4 times, which the estimate knows (G11): more than its lines
/// once, and far less than the 10 times of a loop of unknown length.
#[test]
fn the_report_estimates_what_runs() {
    let output = generate(
        &plain("let t = @tick; for i in 0..4 do { print(i * t); }"),
        DEFAULT,
    );
    let entry = Name::default();
    let (lines, executed) = (output.sizes[&entry] as f64, output.executed[&entry]);
    assert!(lines < executed && executed < 4.0 * lines);
    let report = generate(&with_stack(FIB), DEFAULT).report();
    assert_has(&report, &["stack in memory block bank1, 512 slots"]);
    assert_lacks(&report, &["memory block cell1"]); // fib has no arrays
}

/// Unrolled, the initializations alone take over 1,200 lines. They only become
/// loops to fit (DECISIONS.md V8: no silent speed-for-size trade).
#[test]
fn runs_of_equal_stores_become_loops_only_past_the_limit() {
    let source = "let mut a = [0; 512]; let mut b = [1; 512]; let mut k = [2; 200]; \
         let n = floor(@time % 512); let m = floor(@time % 200); \
         a[n] = b[511 - n] + 3; b[n] = a[n] * 2; k[m] = a[n]; \
         print(a[n] + b[n] + a[m] + b[floor(@time % 9)] + k[m] + k[floor(@time % 8)]);";
    let ran = ran_right(&planned(source, &memory(&["bank1", "bank2"])));
    assert!(ran.output.lines < 100);
    let note = "3 array initialization(s) as loops, to fit the limit";
    assert_has(&ran.output.report(), &[note]);
    // The keyed array's loop looks its keys up.
    assert_has(&ran.output.text, &["lookup block _t1 _t0"]);
    let shape = [
        "write # bank# _t0",
        "op add _t0 _t0 1",
        "jump # lessThanEq _t0 511",
    ];
    let lines = ran.lines();
    let is_loop = |part: &[&str]| part.iter().zip(shape).all(|(x, p)| like(x, p));
    assert!(lines.windows(3).any(is_loop));

    let program = planned(
        "let mut a = [0; 100]; a[floor(@time % 100)] = 1; \
         print(a[floor(@time % 7)] + a[floor(@time % 5)]);",
        &memory(&["bank1"]),
    );
    assert_eq!(
        count(&generate(&program, DEFAULT).text, "write 0 bank1"),
        100
    );
}

// `rand` (OPTIMIZE.md O15).

/// Each call runs each time, none merged or hoisted (copies of a line, made to
/// save jumps, may hold more than one), and `floor(rand(5))` is within 0..4: no
/// check.
#[test]
fn rand_is_never_merged_and_bounds_its_index() {
    let source = "let mut a = [0; 5]; for i in 0..3 do { a[floor(rand(5))] += 1; } \
         print(rand(2) - rand(2)); print(a[floor(rand(5))]);";
    let ran = ran_right(&plain(source));
    assert_eq!(ran.executed("op rand"), 3 + 2 + 1);
    assert_lacks(&ran.output.text, &["greaterThanEq"]);
}

/// Once per pass: never hoisted, though the first pass may be peeled.
#[test]
fn rand_stays_in_a_loop_that_writes_nothing() {
    for source in [
        "let mut s = 0; for i in 0..5 do { s += rand(1); } print(s);",
        "func roll() -> number { rand(6) } \
         let mut s = 0; for i in 0..5 do { s += roll(); } print(s);",
    ] {
        let ran = ran_right(&plain(source));
        assert!(first_loop(&ran).1[0].starts_with("op rand"));
        assert_eq!(ran.executed("op rand"), 5);
    }
}

// Conditions.

#[test]
fn a_branch_on_a_stored_comparison_tests_the_comparison() {
    for negated in ["", "not "] {
        let ran = ran_right(&plain(&format!(
            "let x = floor(@time % 7); let f = x == 0; \
             if {negated}f then {{ print(\"a\"); }} else {{ print(\"b\"); }}"
        )));
        assert_lacks(&ran.output.text, &["op equal", "op not"]);
    }
}

/// The path through the first `else` goes straight to `print "old"`, and the
/// loop's exit, where fresh is true, to `print "fresh"`: only the first test and
/// the one after a loop that ran zero times remain.
#[test]
fn a_condition_already_settled_is_not_tested_again() {
    let ran = ran_right(&plain(
        "let x = floor(@time % 7); let fresh = x == 0; let mut n = 0; \
         if fresh then { while n < x + 5 do { n += 1; } } \
         if fresh then { print(\"fresh\"); } else { print(\"old\"); } print(n);",
    ));
    let lines = ran.lines();
    let tests = lines
        .iter()
        .filter(|x| x.starts_with("jump") && x.contains("equal"));
    assert_eq!(tests.count(), 2, "{}", ran.output.text);
    assert!(ran.executed("jump") <= 2);
}

/// Whether the program keeps a bounds check (a jump to the stop).
fn is_checked(source: &str, options: &Options) -> bool {
    generate(&planned(source, options), DEFAULT)
        .text
        .contains("stop")
}

/// p * p <= limit bounds p; m <= limit bounds m once the outer loop's p has
/// settled, so (m - 1) / 2 is within 0..511.
#[test]
fn a_nested_sieve_needs_no_bounds_checks() {
    let sieve = |limit: u32| {
        format!(
            "let limit = {limit}; let mut composite = [false; 512]; let mut p = 3; \
             while p * p <= limit do {{ if not composite[(p - 1) / 2] then {{ \
             let mut m = p * p; \
             while m <= limit do {{ composite[(m - 1) / 2] = true; m += 2 * p; }} }} \
             p += 2; }} let mut count = 1; \
             for i in 1..512 do {{ if not composite[i] then {{ count += 1; }} }} \
             print(count);"
        )
    };
    let options = memory(&["bank1"]);
    let ran = ran(&planned(&sieve(1023), &options));
    assert_lacks(&ran.output.text, &["stop"]);
    assert_eq!(ran.printed(), "172");
    // One more entry than fits: the check must stay.
    assert!(is_checked(&sieve(1025), &options));
}

#[test]
fn a_condition_on_an_operation_bounds_its_operand() {
    let cases = [
        ("i + 1 < 10", 9, false), // i <= 8
        ("i + 1 < 10", 8, true),
        ("i - 2 <= 5", 8, false), // i <= 7
        ("i - 2 <= 5", 7, true),
        ("12 - i >= 4", 9, false), // i <= 8
        ("3 * i < 30", 10, false), // i < 10
        ("3 * i < 30", 9, true),
        ("i * i <= 80", 9, false), // i <= 8
        ("i * i <= 81", 9, true),  // i can be 9
        ("i * i < 81", 9, false),
    ];
    for (condition, size, checked) in cases {
        let source = format!(
            "let mut a = [0; {size}]; let i = floor(rand(1000)); \
             if {condition} then {{ a[i] = 1; }} print(a[0]);"
        );
        let is_checked = is_checked(&source, &Options::default());
        assert_eq!(is_checked, checked, "{condition} {size}");
    }
}

#[test]
fn loop_conditions_bound_exactly_what_they_can() {
    let checked = |source| is_checked(source, &Options::default());
    // v is tested directly; w grows once from at most 9, so w * w stays finite
    // and bounds w: neither needs a check.
    assert!(!checked(
        "let mut a = [0; 10]; let mut v = 1; while v <= 9 do { a[v] = 1; v *= 3; } \
         let mut w = 1; while w * w <= 81 do { a[w] = 2; w = w * 1e18; } \
         print(a[floor(rand(10))]);"
    ));
    // u can start near 1e162: u * u overflows to null, which passes `<= 81`, so
    // a[u] must keep its check.
    assert!(checked(
        "let mut a = [0; 10]; let x = floor(rand(1e18)); \
         let mut u = x * x * x * x * x * x * x * x * x; \
         while u * u <= 81 do { a[u] = 2; u += 1; } print(a[floor(rand(10))]);"
    ));
    // The same without a loop.
    assert!(checked(
        "let mut a = [0; 11]; let x = floor(rand(1e18)); \
         let y = x * x * x * x * x * x * x * x * x; \
         if y * y <= 100 then { a[y] = 1; } print(a[0]);"
    ));
    // A sensed value can be null; null * null is 0, which passes.
    let output = generate(
        &plain(
            "link b = door1; let mut a = [0; 11]; let x = b.sensor(@x); \
             if x * x <= 100 then { a[x] = 1; } \
             if x + 1 <= 10 then { a[x] = 2; } print(a[0]);",
        ),
        DEFAULT,
    );
    assert_has(&output.text, &["stop"]);
    assert!(count(&output.text, "greaterThanEq") >= 2);
}

// Loop tests at the bottom (DOCS §8.1).

/// The copy runs in place of the header, so also a test that reads the world or
/// calls `rand` has one, and no loop runs a jump back up to its test.
#[test]
fn loop_tests_at_the_bottom_behave_as_at_the_top() {
    for source in [
        // Runs zero times.
        "let n = floor(@time % 7); let mut i = 10; let mut s = 0; \
         while i < n do { s += i; i += 1; } print(s); print(i);",
        "let mut s = 0; for i in 0..floor(@time % 7) + 5 do { s += i; } print(s);",
        "let mut i = 0; while i < 100 do { if i * i > floor(@time % 7) + 20 then \
         { break; } i += 1; } print(i);",
        "let mut s = 0; for i in 0..floor(@time % 7) + 12 do { \
         if i % 3 == 0 then { continue; } s += i; } print(s);",
        "let n = floor(@time % 7) + 10; let mut i = 0; let mut s = 0; while i < n do { \
         i += 1; if i % 2 == 0 then { continue; } s += i; } print(s); print(i);",
        "let n = floor(@time % 7) + 4; let mut s = 0; let mut i = 0; \
         while i < n do { let mut j = i; while j * 2 < n + i do { \
         if j == 5 then { break; } s += j; j += 1; } i += 1; } print(s);",
        // Tests with effects, or that read the world.
        "let mut s = 0; let mut k = 0; while rand(10) < 20 and k < 6 do { \
         k += 1; s += k; } print(s);",
        "let mut k = 0; while @time < 100 and k < 3 do { k += 1; } print(k);",
    ] {
        ran_right(&plain(source));
    }
}

#[test]
fn a_loop_test_is_copied_to_the_bottom_of_the_loop() {
    let source =
        "let n = floor(@time % 7) + 5; let mut i = 0; while i < n do { print(i); i += 1; }";
    let output = generate(&plain(source), DEFAULT);
    let lines: Vec<&str> = output.text.lines().collect();
    // Once before the first pass, once at the bottom; no jump back up to the
    // first, and the loop's lines stand between the two.
    let tests: Vec<usize> = (0..lines.len())
        .filter(|n| lines[*n].starts_with("jump"))
        .collect();
    assert_eq!(tests, [4, 7]);
    assert!(like(lines[7], "jump 5 lessThan _v# _v#"));
    assert!(!some_like(&output.text, "jump # always"));
    // Three instructions before the test, and a test that calls rand, which runs
    // once per test as before.
    let long = "let mut i = 0; while (i * 3 + 1) * 2 - 1 < 99 do { print(i); i += 1; }";
    let effect = "let mut i = 0; while rand(10) + i < 30 do { print(i); i += 1; }";
    for source in [long, effect] {
        let ran = ran_right(&plain(source));
        assert!(!some_like(&ran.output.text, "jump # always"));
        if source == effect {
            assert_eq!(ran.executed("op rand"), ran.executed("print _v0") + 1);
        }
    }
}

/// Enough prints that the program fits exactly with its tests at the top.
#[test]
fn loop_tests_at_the_bottom_give_way_to_the_limit() {
    let loops: String = (0..8)
        .map(|k| format!("let mut i{k} = 0; while i{k} * i{k} < n do {{ i{k} += 1; }} "))
        .collect();
    // Prints of a variable: constants would merge into one (G10).
    let source = |prints: usize| {
        let prints = "print(x); ".repeat(prints);
        format!("let x = @time; {prints}let n = floor(@time % 7) + 9; {loops}")
    };
    // A test at the bottom adds a line to each loop, so the largest program that
    // fits has them all at the top.
    let drafted = |prints| generate_any(&plain(&source(prints)), DRAFT).unwrap();
    let most = (0..LIMIT)
        .rev()
        .find(|prints| drafted(*prints).lines <= LIMIT);
    let ran = ran_right(&plain(&source(most.unwrap())));
    assert!(ran.output.lines <= LIMIT);
}

// A join whose first line is the one reader of its block parameter, before a long
// straight run that no jump leaves (so no copy of 12 lines is made).
const JOIN_CONSUMER: &str = "let mut s = 0; let mut t = 0; let mut i = floor(@time % 1); \
     while i < 30 do { let v = if i % 3 == 0 then { 7 } else { i }; s += v * i; \
     t = (t + s % 7 + abs(t - s) + floor(t / 3) + ceil(s / 5) + max(s, t)) % 1000; \
     s = (s + t % 13 + min(s, t) + floor(s / 7) + ceil(t / 9) + abs(s - t * 2)) % 9973; \
     i += 1; } print(s); print(\" \"); print(t);";

/// The line that reads the edge copy is copied in place of the jump to the join,
/// and reads the copied value; the copies go on both edges (G10). Without build
/// 160's memory, no `select` replaces the branch (G17).
#[test]
fn a_joins_one_reader_of_its_parameter_moves_into_each_predecessor() {
    let old = numbers_only(Options::default());
    let ran_ = ran_right(&planned(JOIN_CONSUMER, &old));
    let lines = ran_.lines();
    let test = lines
        .iter()
        .position(|x| like(x, "op mod _v# _v# 3"))
        .unwrap();
    let i = lines[test].split(' ').nth(3).unwrap();
    let arms = &lines[test + 1..test + 5];
    assert!(like(arms[0], "jump # * * 0") && like(arms[2], "jump # always"));
    assert!(like(arms[1], &format!("op mul _v# {i} {i}")));
    assert!(like(arms[3], &format!("op mul _v# 7 {i}")));
    assert!(
        !lines
            .iter()
            .any(|x| x.starts_with("set ") && x.ends_with(" 7"))
    );
    assert_eq!(ran_.printed(), "5718 998");
    // No edge copy is left to run in the loop: only the first sets run.
    let sets = lines
        .iter()
        .zip(&ran_.counts)
        .filter(|(x, _)| x.starts_with("set "));
    assert!(sets.into_iter().all(|(_, n)| *n == 1));

    // The value is read past the copied line: its copy would stay, so no line is
    // copied for it.
    let source = JOIN_CONSUMER.replace("s += v * i;", "s += v * i; t += v;");
    let text = ran_right(&planned(&source, &old)).output.text;
    assert!(some_like(&text, "set _v# 7") && !some_like(&text, "op mul _v# 7 _v#"));
}

// Spanned arrays (STORAGE.md §5.5).

#[test]
fn an_array_larger_than_a_bank_spans_banks() {
    let source = "let n = floor(@time % 7) + 1000; let mut a = [0; 1000]; \
         for i in 0..n - 6 do { a[i] = i * 2; } a[999] = 7; a[3] = 5; \
         let mut b = [0; 1000]; for i in 0..1000 do { b[i] = a[i]; } b[600] = -1; \
         print(a[600] + b[600]); print(a[999]); print(b[3]); \
         let mut s = 0; for i in 0..1000 do { s += a[i]; } print(s); print(sum_of(&b)); \
         func sum_of(c: &Array<number, 1000>) -> number { \
         let mut t = 0; for i in 0..1000 do { t += c[i]; } t }";
    let program = planned(source, &memory(&["bank1", "bank2", "bank3", "bank4"]));
    assert_eq!(spans(&program)[0].capacity, 512);
    let ran = ran(&program);
    let lines = ran.lines();
    // On the first run: the build guard, then the table.
    assert!(like(lines[1], "jump 1 notEqual @blockCount #"));
    assert!(lines[2..6].iter().any(|x| like(x, "write bank# bank# #")));
    assert_eq!(ran.outcome.printed, expected(source));
}

#[test]
fn an_index_out_of_range_stops() {
    // Spanned; then packed.
    let program = planned(
        "let mut a = [0; 700]; let i = floor(@time % 7) + 699; a[i] = 1; print(a[i]);",
        &memory(&["bank1", "bank2"]),
    );
    assert_eq!(ran(&program).outcome.ending, Ending::Stop);
    let program = plain(
        "let mut a = [false; 600]; let i = floor(@time % 7) + 599; a[i] = true; \
         print(a[floor(@time % 5)]);",
    );
    assert!(!packed(&program).is_empty());
    assert_eq!(ran(&program).outcome.ending, Ending::Stop);
    // The bank of a[k] doesn't change in the loop, so it is found before the loop,
    // ahead of the bounds check that stops the program.
    let program = planned(
        "let mut a = [0; 700]; let k = floor(@time % 7) + 5000; \
         for j in 0..3 do { a[k] = j; } print(a[floor(@time % 5)]);",
        &memory(&["bank1", "bank2"]),
    );
    assert_eq!(check::reference(&program, None).ending, Ending::Stop);
    assert_eq!(ran(&program).outcome.ending, Ending::Stop);
}

#[test]
fn a_spanned_table_goes_where_there_is_room() {
    let source =
        |n| format!("let mut a = [0; {n}]; a[floor(@time % 7)] = 1; print(a[floor(@time % 5)]);");
    let failed = |n, options: &Options| {
        let error = try_planned(&source(n), options, None).unwrap_err();
        error.to_string()
    };
    let table = |program: &Program| {
        let [layout] = spans(program) else { panic!() };
        (layout.table, layout.table_base)
    };
    let banks = memory(&["bank1", "bank2"]);
    assert_has(&failed(700, &numbers_only(banks.clone())), &["build 160"]);
    // 1020 of 1024 numbers: the table fits after the data, in bank2.
    let in_bank2 = (Name::new("bank2"), 1020 - 512);
    assert_eq!(table(&planned(&source(1020), &banks)), in_bank2);
    // Too big for two banks and a table.
    assert_has(&failed(1024, &banks), &["no storage fits"]);
    // An unused block takes the table at its head: no add to find a part, which is
    // read straight from the table, at its own value.
    let more = memory(&["bank1", "bank2", "cell1"]);
    let program = planned(&source(1020), &more);
    assert_eq!(table(&program), ("cell1".into(), 0));
    let ran = ran_right(&program);
    let lines = ran.lines();
    let parts = lines.windows(2).filter(|pair| {
        let part = pair[0]
            .strip_prefix("op shr ")
            .map(|x| x.split(' ').next().unwrap());
        part.is_some_and(|part| like(pair[1], &format!("read * cell1 {part}")))
    });
    assert_eq!(parts.count(), 2);
    // A memory array that needs that block gets it: the table goes back.
    let two = "let mut b = [0; 64]; b[floor(@time % 9)] = 2; print(b[floor(@time % 3)]); ";
    let program = planned(&format!("{two}{}", source(1020)), &more);
    assert_eq!(table(&program), in_bank2);
}

/// 5 rows of 130: 650 numbers over two banks; rows cross the boundary.
#[test]
fn rows_of_a_spanned_array_are_indexed_and_copied() {
    let rows = ["[0; 130]"; 5].join(", ");
    let source = format!(
        "let mut a = [{rows}]; let r = floor(@time % 4); \
         for j in 0..130 do {{ a[r][j] = j; a[4][j] = 2 * j; }} \
         let mut row = [9; 130]; row[5] = 4; a[3] = row; \
         print(a[r][7] + a[3][5] + a[3][129] + a[4][120]);"
    );
    let program = planned(&source, &memory(&["bank1", "bank2"]));
    assert!(!spans(&program).is_empty());
    assert_eq!(ran(&program).outcome.printed, expected(&source));
}

/// 2,000 numbers fill four banks; the small array would share bank5 with the table
/// at its head, off base 0, so the table goes in bank4.
#[test]
fn a_head_table_doesnt_cost_a_memory_array_its_base() {
    let program = planned(
        "let mut a = [0; 2000]; let mut b = [0; 50]; \
         for k in 0..9 do { a[(k * 211) % 2000] += k; b[(k * 7) % 50] += a[k]; } \
         print(a[floor(@time % 7)] + b[floor(@time % 5)]);",
        &memory(&["bank1", "bank2", "bank3", "bank4", "bank5"]),
    );
    let [span] = spans(&program) else { panic!() };
    assert_ne!(span.table_base, 0);
    assert!(matches!(
        layout_of(&program, "b"),
        Layout::Memory { base: 0, .. }
    ));
    ran_right(&program);
}

#[test]
fn cells_only_prefer_keyed_to_spanned_unless_size_comes_first() {
    let source = "let mut a = [0; 100]; for k in 0..50 do { a[(k * 7) % 100] += k; } \
         print(a[floor(@time % 5)]);";
    let cells = memory(&["cell1", "cell2"]);
    let fast = planned(source, &cells);
    assert!(spans(&fast).is_empty() && matches!(layout_of(&fast, "a"), Layout::Keyed { .. }));
    let small = Options {
        prefer_size: true,
        ..cells
    };
    assert!(!spans(&planned(source, &small)).is_empty());
}

// Packed arrays (STORAGE.md §5.5).

#[test]
fn packed_bools_behave_as_unpacked() {
    let source = |row: usize| {
        let row = format!("[{}]", vec!["false"; row].join(", "));
        format!(
            "let n = floor(@time % 7) + 100; let mut a = [false; 120]; \
             let mut b = [true; 60]; a[3] = true; a[119] = true; b[59] = false; \
             for i in 0..n do {{ if i % 3 == 0 then {{ a[i] = true; }} }} \
             for i in 0..60 do {{ b[i] = a[i] and not b[i]; }} \
             let mut c = [{row}, {row}]; c[1][floor(@time % 7) + 60] = true; \
             let mut count = 0; \
             for i in 0..120 do {{ if a[i] then {{ count += 1; }} }} \
             for i in 0..60 do {{ if b[i] then {{ count += 100; }} }} \
             print(count); print(a[3]); print(a[4]); print(b[59]); \
             print(c[1][61] or c[0][61]); print(flip(&mut a, 7)); print(a[7]); \
             func flip(x: &mut Array<bool, 120>, i: number) -> bool \
             {{ x[i] = not x[i]; x[i] }}"
        )
    };
    let (bank, cell) = (memory(&["bank1"]), memory(&["cell1"]));
    let cases = [
        (pack(Options::default()), 70, true),
        (pack(bank.clone()), 70, true),
        (bank, 70, false),
        (cell.clone(), 70, false),
        // a and c each fit the block category, not both (270 of 262): c, the
        // larger, is placed first, and a is packed when the layout finds out
        // (research/ARRAY-GAP.md D1).
        (cell, 75, true),
    ];
    for (options, row, is_packed) in cases {
        let program = planned(&source(row), &options);
        let packed: Vec<Name> = packed(&program).iter().map(|x| x.0).collect();
        assert_eq!(packed.contains(&"a".into()), is_packed);
        assert!(row == 70 || packed == ["a"]);
        assert_eq!(ran(&program).outcome.printed, expected(&source(row)));
    }
}

#[test]
fn bools_are_packed_where_that_costs_less() {
    // Initialized, then used twice: 4 word stores beat 200 element stores.
    let few = |n| {
        plain(&format!(
            "let mut a = [false; {n}]; a[floor(@time % 7)] = true; print(a[floor(@time % 5)]);"
        ))
    };
    assert_eq!(packed(&few(200)), [("a".into(), 200, 4)]);
    // Used in a loop of 1,000: each access costs more packed.
    let busy = "let mut a = [false; 200]; for k in 0..1000 do { let j = (k * 7) % 200; \
         a[j] = not a[j]; } print(a[floor(@time % 5)]);";
    assert!(packed(&plain(busy)).is_empty());
    let small = Options {
        prefer_size: true,
        ..Options::default()
    };
    assert!(!packed(&planned(busy, &small)).is_empty());
    let big = few(2000);
    assert_eq!(packed(&big), [("a".into(), 2000, 38)]);
    // An initialization becomes one store per word: no read-modify-write.
    let text = generate(&big, DEFAULT).text;
    assert!(text.lines().filter(|x| x.starts_with("write")).count() <= 38 + 1);
    // 900 numbers: past the table fallback too (§5.7).
    let numbers = "let mut a = [0; 900]; a[floor(@time % 7)] = 1; print(a[floor(@time % 5)]);";
    let error = try_planned(numbers, &Options::default(), None).unwrap_err();
    assert_has(&error.to_string(), &["only bool arrays are packed"]);
}

/// GVN shares the references of elements 0, 1, 7 and 100 between the
/// initialization and the later stores, whose own stores of false are dead: the
/// words are still set whole, once each.
#[test]
fn elements_set_after_a_packed_initialization_join_its_words() {
    let program = planned(
        "let mut a = [false; 600]; a[0] = true; a[1] = true; a[100] = true; \
         a[7] = true; a[7] = false; a[7] = true; let k = floor(@time % 1); \
         for i in [0, 1, 2, 7, 8, 99, 100, 101] do { print(a[i + k]); }",
        &pack(Options::default()),
    );
    assert!(!packed(&program).is_empty());
    let ran = ran(&program);
    let words: Vec<&str> = ran.output.text.split_whitespace().collect();
    // 2⁰ + 2¹ + 2⁷, and bit 47 of word 1: no read-modify-write.
    assert!(words.contains(&"131") && words.contains(&"140737488355328"));
    // Reads mask with 1 and truncate with 0; a bit set or cleared would not.
    let sets_bit = |x: &&str| {
        (x.starts_with("op and") || x.starts_with("op or"))
            && !matches!(x.split(' ').next_back(), Some("0" | "1"))
    };
    assert!(!ran.lines().iter().any(sets_bit));
    assert_eq!(ran.printed(), "11010010");
}

/// The read, call or store between sees or changes the word, so the stores on
/// either side of it are separate runs.
#[test]
fn a_packed_word_is_not_joined_across_an_access() {
    for between in [
        "print(a[floor(@time % 2)]);",
        "touch(&mut a);",
        "a[floor(@time % 2)] = true;",
    ] {
        let source = format!(
            "let mut a = [false; 60]; a[0] = true; {between} a[1] = true; \
             for i in 0..3 do {{ print(a[i]); }} \
             func touch(x: &mut Array<bool, 60>) {{ x[floor(@time % 2) + 1] = false; \
             print(x[0]); }}"
        );
        let program = planned(&source, &pack(Options::default()));
        assert!(!packed(&program).is_empty());
        assert_eq!(ran(&program).outcome.printed, expected(&source));
    }
}

/// Below 0, the index can't skip `or i 0`: idiv would give word -1.
#[test]
fn a_packed_index_is_truncated() {
    for index in ["-0.5", "2.5", "0.75", "52.5", "53"] {
        let program = planned(
            &format!(
                "let mut a = [false; 120]; a[2] = true; a[53] = true; \
                 let i = {index} + floor(@time % 1); a[i + 0] = a[i]; \
                 print(a[i]); print(a[0]); print(a[2]); print(a[52]); print(a[53]);"
            ),
            &pack(Options::default()),
        );
        assert!(!packed(&program).is_empty());
        ran_right(&program);
    }
}

/// `and` with the bit's mask and a jump against 0, with no `shr` (OPTIMIZE.md
/// O9).
#[test]
fn a_packed_bool_read_in_a_branch_tests_its_bit_with_a_mask() {
    let ran = ran(&planned(
        "let mut a = [false; 120]; a[floor(@time % 1) + 37] = true; \
         if a[37] then { print(\"set\"); } else { print(\"clear\"); } \
         if not a[5] then { print(\" five clear\"); }",
        &pack(Options::default()),
    ));
    assert_lacks(&ran.output.text, &["op shr"]);
    let lines = ran.lines();
    for mask in [1u64 << 37, 1 << 5] {
        let tests = |pair: &[&str]| {
            let is_mask = like(pair[0], &format!("op and * * {mask}"));
            let bit = pair[0].split(' ').nth(2).unwrap_or_default();
            is_mask && like(pair[1], &format!("jump # * {bit} 0"))
        };
        assert!(lines.windows(2).any(tests), "{}", ran.output.text);
    }
    assert_eq!(ran.printed(), "set five clear");
}

#[test]
fn the_build_guard_comes_with_object_memory() {
    let cases = [
        // Numbers that can't be null: any build's memory keeps them.
        (
            "let mut a = [0; 9]; a[floor(@time % 7)] = 1; print(a[floor(@time % 5)]);",
            false,
        ),
        // Strings, or a number that may be null (1 / 0 is null): only build 160's
        // memory keeps them.
        (
            "let mut a = [\"x\"; 9]; a[floor(@time % 7)] = \"y\"; print(a[floor(@time % 5)]);",
            true,
        ),
        (
            "let mut a = [0; 9]; a[floor(@time % 7)] = 1 / floor(@time % 1); \
             print(a[floor(@time % 5)]);",
            true,
        ),
    ];
    for (source, is_guarded) in cases {
        let ran = ran_right(&planned(source, &memory(&["cell1"])));
        assert_eq!(
            ran.output.text.contains("@blockCount"),
            is_guarded,
            "{source}"
        );
    }
}

// Strip-mining loops over spanned and packed arrays (STORAGE.md §5.6).

/// Spanned, which the cost model wouldn't pick for 200 numbers in cells.
fn cells() -> Options {
    let blocks = ["cell1", "cell2", "cell3", "cell4", "cell5"];
    prefer(Strategy::Spanned, memory(&blocks))
}

/// The program as planned with and without strip-mining, which print the same.
#[track_caller]
fn stripped(source: &str, options: &Options) -> [Program; 2] {
    [true, false].map(|strip_mine| {
        let options = Options {
            strip_mine,
            ..options.clone()
        };
        let program = planned(source, &options);
        assert_eq!(
            ran_right(&program).outcome.printed,
            expected(source),
            "{source}"
        );
        program
    })
}

#[test]
fn strip_mining_splits_only_counted_loops() {
    // Numbers, and whether the loops split.
    let spanned = [
        (
            "for i in 0..200 do { a[i] = a[i] * 2 + i; s += a[i]; } print(s);",
            Some(true),
        ),
        // Starts mid-block and stops mid-block.
        (
            "for i in 40..170 do { a[i] += i; } for i in 0..200 do { s += a[i]; } print(s);",
            None,
        ),
        // Shorter than one block, across a boundary.
        (
            "for i in 60..70 do { a[i] = i; } for i in 0..200 do { s += a[i]; } print(s);",
            Some(true),
        ),
        // Runs zero times.
        (
            "for i in 150..t do { a[i] = 5; } for i in 0..200 do { s += a[i]; } print(s);",
            None,
        ),
        // A bound known only at run time, and the counter used after the loop.
        (
            "let n = 100 + t * 10; let mut i = 0; \
             while i < n do { s += a[i]; i += 1; } print(s); print(i);",
            None,
        ),
        // Nested, the inner loop split, the outer one carrying a sum.
        (
            "for r in 0..3 do { for i in 0..200 do { a[i] = a[i] + r + i; } \
             s += a[199 - r]; } print(s);",
            Some(true),
        ),
        // Left alone: an early exit; a counter that can be negative; step 2.
        (
            "for i in 0..200 do { if i == 100 + t then { break; } s += a[i]; } print(s);",
            Some(false),
        ),
        (
            "let mut i = t - 3; while i < 200 do { s += a[i]; i += 1; } print(s);",
            Some(false),
        ),
        (
            "let mut i = 0; while i < 200 do { s += a[i] + i; i += 2; } print(s);",
            Some(false),
        ),
        // Two edges into the loop: an `if` with no `else` falls into it, each edge
        // with its own sum.
        (
            "if t < 3 then { s = 1000; a[5] = 7; } \
             for i in 0..200 do { s += a[i]; } print(s);",
            Some(true),
        ),
    ];
    let size = |program: &Program| program.main.order.len();
    for (body, is_split) in spanned {
        let start = "let mut a = [1; 200]; let mut s = 0; let t = floor(@time % 7); ";
        let [program, whole] = stripped(&format!("{start}{body}"), &cells());
        let Some(is_split) = is_split else { continue };
        assert_eq!(size(&program) > size(&whole), is_split, "{body}");
        if is_split {
            // No bank read is left inside the innermost loops.
            let f = &program.main;
            let inner = &loops(f, &Dominators::new(f))[0];
            let mut instrs = inner.blocks().flat_map(|b| &f[b].instrs);
            assert!(!instrs.any(|i| matches!(i, Instr::Bank { .. })), "{body}");
        }
    }
    // Packed: chunks of 53.
    for body in [
        "let mut c = 0; for i in 0..600 do { a[i] = i % 3 == 0; } \
         for i in 7..590 do { if a[i] then { c += i; } } print(c);",
        "let c = floor(@time % 7); let mut n = 0; \
         if c < 9 then { a[100] = true; n = 1; } \
         for i in 0..600 do { if a[i] then { n += i; } } print(n);",
    ] {
        let source = format!("let mut a = [false; 600]; {body}");
        let [program, whole] = stripped(&source, &pack(Options::default()));
        assert!(size(&program) > size(&whole));
    }
}

/// After the split, the word's `load` through a key or an address leaves the inner
/// loop (OPTIMIZE.md O7). The print before the loop gives it a single entry edge.
#[test]
fn strip_mining_hoists_the_word_load() {
    let source = "let mut a = [false; 600]; for i in 0..600 do { a[i] = i % 7 != 3; } \
         print(\"odd one out:\"); \
         for i in 2..600 do { if not a[i] then { print(i); print(\" \"); } }";
    for options in [Options::default(), memory(&["bank1"])] {
        let [program, whole] = stripped(source, &pack(options));
        let f = &program.main;
        assert!(f.order.len() > whole.main.order.len());
        let found = loops(f, &Dominators::new(f));
        let has = |l: &mist::analysis::dominators::Loop, is: fn(&Instr) -> bool| {
            l.blocks().flat_map(|b| &f[b].instrs).any(is)
        };
        let reading = (found.iter()).filter(|l| !has(l, |i| matches!(i, Instr::Store { .. })));
        let innermost = reading.min_by_key(|l| l.len()).unwrap();
        assert!(!has(innermost, |i| matches!(i, Instr::Load { .. })));
        let odd = (2..600).filter(|i| i % 7 == 3).map(|i| format!("{i} "));
        let printed = format!("odd one out:{}", odd.collect::<String>());
        assert_eq!(ran(&program).printed(), printed);
    }
}

/// The loop runs zero times, and its unproven index is past the block: the load
/// moves to the preheader, the check stays in the loop (OPTIMIZE.md O7), and the
/// value read is never used.
#[test]
fn a_hoisted_load_past_a_block_is_never_used() {
    let program = planned(
        "let mut a = [3; 40]; a[floor(@time % 3)] = 5; \
         let k = floor(@time % 7) + 1000; let n = floor(@time / 1e12); \
         let mut s = 0; let mut i = 0; while i < n do { s += a[k]; i += 1; } \
         print(s); print(a[k - 1000]);",
        &memory(&["cell1"]),
    );
    let f = &program.main;
    let found = loops(f, &Dominators::new(f));
    let [only] = &found[..] else { panic!() };
    let mut instrs = only.blocks().flat_map(|b| &f[b].instrs);
    assert!(!instrs.any(|i| matches!(i, Instr::Load { .. })));
    assert_eq!(ran_right(&program).printed(), "05");
}

// `@counter` tables (STORAGE.md §5.7): arrays past a content category, with no
// memory, in processor variables.

fn tables(kind: Tables) -> Options {
    Options {
        tables: Some(kind),
        ..Options::default()
    }
}

#[test]
fn tables_keep_behavior() {
    let sources = [
        "let mut a = [0; 400]; for k in 0..600 do { a[(k * 37) % 400] += k; } \
         let mut s = 0; for i in 0..400 do { s += a[i] * (i % 7); } print(s);",
        // Across a hybrid's keyed prefix and table, both ways.
        "let mut a = [1; 300]; for i in 250..280 do { a[i] = i; a[299 - i] = a[i] + 1; } \
         let mut s = 0; for i in 0..300 do { s += a[i]; } print(s); print(a[261]);",
        // A fraction truncates; -0.5 is element 0.
        "let mut a = [0; 300]; for i in 0..300 do { a[i] = i * 2; } \
         let z = floor(@time % 1); print(a[z + 263.5]); print(a[z - 0.5]); \
         print(a[z + 2.75]); print(a[z + 261.9]); print(a[z + 1.5]);",
        // Out of range, past the end and before the start.
        "let mut a = [0; 300]; for i in 0..300 do { a[i] = i; } \
         print(a[5]); print(a[@time % 1 + 300]); print(1);",
        "let mut a = [0; 300]; print(a[@time % 1 - 1]); print(1);",
        // A grid, indexed by hand.
        "let mut g = [0; 600]; \
         for y in 0..20 do { for x in 0..30 do { g[y * 30 + x] = x * y; } } \
         let r = floor(@time % 20); print(g[r * 30 + 17]); print(g[599]);",
        // A whole-array copy, element by element.
        "let mut a = [0; 300]; for i in 0..300 do { a[i] = i; } \
         let mut b = a; b[floor(@time % 300)] = 0 - 1; \
         let mut s = 0; for i in 0..300 do { s += b[i]; } print(s); print(b[299]);",
        "let mut a = [7; 700]; a[floor(@time % 700)] = 1; \
         let mut s = 0; for i in 0..700 do { s += a[i]; } print(s);",
        "let mut a = [0; 300]; let mut b = [0; 280]; \
         for i in 0..280 do { a[i] = i; b[279 - i] = a[i] * 2; } \
         print(a[floor(@time % 280)] + b[floor(@time % 3)]); print(b[0]);",
    ];
    for source in sources {
        for kind in [Tables::Full, Tables::Hybrid] {
            let ran = ran_right(&planned(source, &tables(kind)));
            assert_eq!(ran.outcome.printed, expected(source), "{source}");
        }
    }
}

fn numbers(n: u32) -> String {
    format!(
        "let mut a = [0; {n}]; for i in 0..{n} do {{ a[i] = i * 3; }} \
         print(a[floor(@time % {n})] + a[{n} - 1]);"
    )
}

fn strings(n: u32) -> String {
    format!(
        "let mut a = [\"\"; {n}]; for i in 0..{n} do {{ a[i] = \"x\"; }} \
         a[{n} - 2] = \"y\"; print(a[floor(@time % {n})]); print(a[{n} - 2]);"
    )
}

/// By default, a hybrid table is only for an array nothing else holds, not bool, of
/// 263 to 800 elements.
#[test]
fn a_hybrid_table_is_the_fallback() {
    for n in [263, 500, 800] {
        for source in [numbers(n), strings(n)] {
            let program = plain(&source);
            let Layout::Table(table) = layout_of(&program, "a") else {
                panic!("{source}")
            };
            assert!(table.keyed.is_some() && table.prefix == 262);
            let ran = ran(&program);
            assert_has(&ran.output.text, &["@blockCount"]); // `select` needs it (G9)
            assert_eq!(ran.outcome.printed, expected(&source));
        }
    }
}

#[test]
fn the_fallback_leaves_other_layouts_alone() {
    let layout = |source: &str, options| layout_of(&planned(source, &options), "a");
    // Keyed up to a category's size, and memory when there is room.
    let kept = layout(&numbers(262), Options::default());
    assert!(matches!(kept, Layout::Keyed { .. }));
    let kept = layout(&numbers(500), memory(&["bank1"]));
    assert!(matches!(kept, Layout::Memory { .. }));
    // Constant indices stay scalar however large.
    let program = plain("let mut a = [0; 600]; a[5] = 1; print(a[5] + a[599]);");
    assert!(
        !program
            .arrays
            .iter()
            .any(|a| matches!(a.layout, Some(Layout::Table(_))))
    );

    let failed = |source: &str, options: Options| {
        try_planned(source, &options, None).unwrap_err().to_string()
    };
    for source in [numbers(801), strings(2000)] {
        assert_has(&failed(&source, Options::default()), &["past 800 lines"]);
    }
    let old = failed(&numbers(400), numbers_only(Options::default()));
    assert_has(&old, &["needs build 160"]);
}

#[test]
fn the_tables_option_still_decides() {
    let full = tables(Tables::Full);
    let a = layout_of(&planned(&numbers(400), &full), "a");
    assert!(matches!(a, Layout::Table(t) if t.prefix == 0));
    // With it, a table is a candidate even where keyed storage fits.
    let forced = planned(&numbers(200), &prefer(Strategy::Table, full));
    assert!(matches!(layout_of(&forced, "a"), Layout::Table(_)));
    // The small array stays keyed; the hybrid keys what is left free.
    for kind in [Tables::Full, Tables::Hybrid] {
        let program = planned(
            "let mut a = [0; 400]; let mut b = [0; 20]; \
             a[floor(@time % 400)] = 1; b[floor(@time % 20)] = 2; \
             print(a[floor(@time % 3)] + b[floor(@time % 5)]);",
            &tables(kind),
        );
        let (Layout::Table(a), Layout::Keyed { category, .. }) =
            (layout_of(&program, "a"), layout_of(&program, "b"))
        else {
            panic!("other layouts")
        };
        match kind {
            Tables::Full => assert_eq!((a.keyed, a.prefix), (None, 0)),
            _ => {
                assert!(a.keyed.is_some_and(|keyed| keyed != category));
                assert!(a.prefix > 0 && a.prefix % 2 == 0);
            }
        }
    }
}

/// `a` and `b` are parts of `block` (STORAGE.md §5.3): an index past one must
/// stop, not reach the other. `@links` is 1.
#[test]
fn arrays_sharing_a_category_keep_their_bounds() {
    let cases = [
        ("- 2", None),
        ("- 1.5", Some(0)),
        ("+ 2.5", Some(3)),
        ("+ 128", Some(129)),
        ("+ 128.9", Some(129)),
        ("+ 129", None),
    ];
    for options in [Options::default(), numbers_only(Options::default())] {
        for (offset, element) in cases {
            for [name, other] in [["a", "b"], ["b", "a"]] {
                let program = planned(
                    &format!(
                        "let mut a = [0; 130]; let mut b = [0; 130]; \
                         for i in 0..130 do {{ a[i] = i; b[i] = i + 1000; }} \
                         let x = @links {offset}; \
                         print({name}[x]); print(\" \"); print({other}[x]);"
                    ),
                    &options,
                );
                let bases = ["a", "b"].map(|a| match layout_of(&program, a) {
                    Layout::Keyed { base, .. } => base,
                    other => panic!("{other:?}"),
                });
                assert_eq!(bases[0] + bases[1], 130);
                let ran = ran(&program);
                let shown = element.map(|k| {
                    let value = |name| if name == "a" { k } else { k + 1000 };
                    format!("{} {}", value(name), value(other))
                });
                let ending = shown.as_ref().map_or(Ending::Stop, |_| Ending::End);
                assert_eq!(ran.outcome.ending, ending, "{name} {offset}");
                assert_eq!(ran.printed(), shown.unwrap_or_default());
            }
        }
    }
}

/// `first` is null on the way into the loop, which a jump can't hold: the
/// comparison with `@unit` stays as it is, and that is no change, or the rewrites
/// would repeat for ever.
#[test]
fn cleanup_settles_when_a_jump_cannot_take_a_copied_value() {
    ran_right(&plain(
        "let mut first: Unit = null; let mut count = 0; let mut more = true; \
         while more and count < 24 do { ubind @poly as u { \
         if u == first then { more = false; } else { \
         if count == 0 then { first = u; } count += 1; u.move(count, 0); } \
         } else { more = false; } } print(count);",
    ));
    ran_right(&plain(
        "let mut b: Building; let mut n = 0; while n < 3 do \
         { if b == null then { b = @this; } n += 1; } print(b != null);",
    ));
}

/// Only a program that needs the fallback gets a table (§5.7).
#[test]
fn no_corpus_program_gets_a_table() {
    let plain: Vec<Options> = configs()
        .into_iter()
        .filter(|o| o.tables.is_none())
        .collect();
    for source in behavior::programs() {
        for options in &plain {
            let program = planned(&source, options);
            let has_table = |a: &Array| matches!(a.layout, Some(Layout::Table(_)));
            assert!(!program.arrays.iter().any(has_table), "{source}");
        }
    }
}

/// `printflush @this`: a processor holds no text, but the program is valid.
#[test]
fn flushing_to_the_processor_itself_compiles() {
    let ran = ran(&plain(
        "wait(1); print(0); wait(2); @this.print_flush(); wait(0.5);",
    ));
    let lines = [
        "wait 1",
        "print 0",
        "wait 2",
        "printflush @this",
        "wait 0.5",
    ];
    assert_eq!(ran.lines(), lines);
}
