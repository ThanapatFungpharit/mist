//! Size-for-speed trades (DOCS §8.1): inlining every function, unrolling loops
//! with a constant trip count and duplicating joins that receive constants. Each
//! must keep what the program does, and run fewer instructions.

use mist::analysis::dominators::{Dominators, loops};
use mist::calls::{plan_calls, prepare_calls};
use mist::codegen::{LIMIT, generate_any};
use mist::ir::*;
use mist::storage::{Options, select_storage};
use mist::{compile, compile_program};
use mist_vm::check;
use rayon::prelude::*;

use crate::codegen::{DEFAULT, FIB, emulated, expected, generate, plain, ran};
use crate::{assert_lacks, behavior, optimized};

/// The program at the fastest speed level, planned.
fn fast_with(source: &str, options: &Options) -> Program {
    let mut program = optimized(source);
    prepare_calls(&mut program, true, 4000);
    verify(&program).unwrap_or_else(|e| panic!("{source}: {e}"));
    select_storage(&mut program, options).unwrap_or_else(|e| panic!("{source}: {e}"));
    plan_calls(&mut program, None).unwrap_or_else(|e| panic!("{source}: {e}"));
    program
}

fn fast(source: &str) -> Program {
    fast_with(source, &Options::default())
}

fn loop_count(program: &Program) -> usize {
    loops(&program.main, &Dominators::new(&program.main)).len()
}

#[test]
fn trades_keep_what_the_program_does() {
    let failed: Vec<String> = behavior::programs()
        .into_par_iter()
        .filter(|source| {
            let slow = check::reference(&plain(source), None);
            let program = fast(source);
            let mut is_same = check::is_same(&check::reference(&program, None), &slow);
            let output = generate_any(&program, DEFAULT).unwrap();
            if output.lines <= LIMIT {
                is_same &= check::is_same(&emulated(&program, output, 1).outcome, &slow);
            }
            !is_same
        })
        .collect();
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn unrolling_folds_a_loop_over_an_array() {
    let program = fast(
        "let mut a = [0; 8]; for i in 0..8 do { a[i] = i * 3 + 1; } \
         let mut t = 0; for r in 0..5 do { for i in 0..8 do { t += a[i] * r; } } print(t);",
    );
    assert_eq!(generate(&program, DEFAULT).text, "print 920\n");
}

/// Unrolling is a speed level of the whole compiler (DECISIONS.md V8).
#[test]
fn waits_in_an_unrolled_loop_become_one() {
    let source = "for i in 0..4 do { wait(0.25); }";
    let text = compile(source, &mist::Options::default()).unwrap().text;
    let waits: Vec<&str> = text.lines().filter(|x| x.starts_with("wait")).collect();
    assert_eq!(waits, ["wait 1"]);
}

#[test]
fn unrolling_keeps_break_and_continue() {
    let source = "let x = @tick; let mut s = 0; for i in 0..10 do { \
         if i == x + 5 then { break; } if i % 2 == 0 then { continue; } s += i; } print(s);";
    let program = fast(source);
    let f = &program.main;
    let branches = |b: BlockId| matches!(f[b].terminator, Terminator::Branch { .. });
    let found = loops(f, &Dominators::new(f));
    assert!(!found.iter().flat_map(|l| l.blocks()).any(branches));
    assert_eq!(ran(&program).printed(), "9");
}

#[test]
fn values_leave_an_unrolled_loop() {
    let cases = [
        // Used past the block right after the loop (OPTIMIZE.md O12).
        (
            "let mut a = [0; 4]; let n = @links + 35; let mut at = -1; \
             for i in 0..4 do { a[i] = (n * (i + 3)) % 11; } \
             for i in 0..4 do { if a[i] == 1 then { at = i; } } \
             if at >= 0 then { print(\"at \"); print(at); } else { print(\"none\"); } \
             print(\" \"); print(at * 2);",
            "at 1 2",
        ),
        // A break that does something first joins the loop's normal end.
        (
            "let n = @links + 35; let mut at = -1; let mut t = 0; \
             for i in 0..6 do { t += i * n; if t > 100 then { at = i; break; } } \
             if n > 5 then { print(t); } print(at);",
            "1082",
        ),
        // The same, with a value of each kind of exit used in a later loop.
        (
            "let n = @links + 35; let mut s = 0; for r in 0..n do { let mut t = r; \
             for i in 0..5 do { t += i; if t == 20 then { t = 1; break; } \
             if t > 30 then { t -= 30; break; } } \
             if t % 2 == 0 then { s += t; } else { s -= 1; } } print(s);",
            "140",
        ),
    ];
    for (source, printed) in cases {
        let program = fast(source);
        assert_eq!(loop_count(&program), source.matches("0..n").count());
        assert_eq!(check::reference(&program, None).printed.concat(), printed);
        assert_eq!(ran(&program).printed(), printed);
    }
}

/// Each element is a variable of its own: no lookup, no memory.
#[test]
fn duplicated_joins_make_indices_constant() {
    let source = "func pick(x: number) -> number { if x % 3 == 0 then { 2 } \
         else if x % 2 == 0 then { 1 } else { 0 } } \
         let mut c = [0; 3]; let n = @tick + 20; let mut i = 0; \
         while i < n do { c[pick(i)] += 1; i += 1; } print(c[0]); print(c[1]); print(c[2]);";
    let ran = ran(&fast(source));
    assert_lacks(&ran.output.text, &["lookup", "read"]);
    assert_eq!(ran.outcome.printed, expected(source));
}

/// Unrolled fully this would need some 4000 lines.
#[test]
fn the_compiler_backs_off_to_fit() {
    let source = "let x = @tick; let mut s = 0; \
         for i in 0..200 do { s += (x + i) * (x - i) % 7 + i / (x + 1); } print(s);";
    let compiled = compile_program(source, &mist::Options::default()).unwrap();
    assert!(compiled.output.lines <= LIMIT);
    let ran = emulated(&compiled.program, compiled.output, 1);
    let slow = check::reference(&plain(source), None);
    assert!(check::is_same(&ran.outcome, &slow));
}

#[test]
fn speed_runs_fewer_instructions() {
    let source = include_str!("../../../../bench/calls.mist");
    let [slow, quick] = [false, true].map(|speed| {
        let options = mist::Options {
            speed,
            ..mist::Options::default()
        };
        let compiled = compile_program(source, &options).unwrap();
        let ran = emulated(&compiled.program, compiled.output, 1);
        ran.counts.iter().sum::<u64>()
    });
    assert!(quick < slow, "{quick} {slow}");
}

/// The same program from one thread and from all: results are combined in a fixed
/// order. `sort` takes several speed levels and a beam that branches.
#[test]
fn threads_never_change_the_program() {
    let source = include_str!("../../../../bench/sort.mist");
    let text = || compile(source, &mist::Options::default()).unwrap().text;
    let alone = rayon::ThreadPoolBuilder::new().num_threads(1).build();
    assert_eq!(alone.unwrap().install(text), text());
}

/// The sieve's last unrolled iteration is an `if` with no `else` that falls into
/// the print loop, which then has two edges in. Each goes to the outer header, so
/// the loop is split and its `idiv` runs once a word, not once an element
/// (STORAGE.md §5.6).
#[test]
fn strip_mining_splits_a_loop_entered_by_an_unrolled_if() {
    let source = "let mut a = [false; 600]; \
         for i in 2..sqrt(600) do { if a[i] then { continue; } \
         let mut j = i * i; while j < 600 do { a[j] = true; j += i; } } \
         for i in 2..600 do { if not a[i] then { print(i); print(\" \"); } }";
    let is_prime = |n: &u32| (2..*n).all(|d| !n.is_multiple_of(d));
    let primes: String = (2..600).filter(is_prime).map(|n| format!("{n} ")).collect();
    let [split, whole] = [true, false].map(|strip_mine| {
        let options = Options {
            pack: true,
            strip_mine,
            ..Options::default()
        };
        let ran = ran(&fast_with(source, &options));
        assert_eq!(ran.printed(), primes);
        ran.executed("op idiv")
    });
    // The print loop's 598 elements share 12 words.
    assert!(split + 500 < whole, "{split} {whole}");
}

/// At most the copies of one way out run, whatever the number of passes
/// (OPTIMIZE.md O19).
#[test]
fn a_loop_that_shifts_its_values_copies_none() {
    let cases = [
        // gcd(3600, 96): two names that trade places.
        (
            "let n = @links; let mut a = n * 3600; let mut b = n * 96; \
             while b != 0 do { let t = a % b; a = b; b = t; } print(a);",
            "48",
        ),
        // Three in turn; the loop may end in any of the copies.
        (
            "let n = @links + 10; let mut a = 0; let mut b = 0; let mut c = 1; \
             for i in 0..n do { let t = a + b + c; a = b; b = c; c = t; } \
             print(a); print(\" \"); print(b); print(\" \"); print(c);",
            "149 274 504",
        ),
        // A swap, with a way out in the middle.
        (
            "let n = @links * 7; let mut a = n; let mut b = n + 1; let mut s = 0; \
             while true do { s = s * 2 + a; if s > 500 then { break; } \
             let t = a; a = b; b = t; } print(s); print(\" \"); print(a);",
            "931 7",
        ),
    ];
    for (source, printed) in cases {
        let ran = ran(&fast(source));
        assert_eq!(ran.printed(), printed);
        let copies = ran
            .lines()
            .into_iter()
            .zip(&ran.counts)
            .filter(|(line, _)| {
                let mut words = line.split(' ');
                words.next() == Some("set") && words.nth(1).is_some_and(|x| x.starts_with("_v"))
            });
        assert!(
            copies.map(|(_, n)| n).sum::<u64>() <= 3,
            "{}",
            ran.output.text
        );
    }
}

#[test]
fn a_program_needs_no_speed_trades() {
    let slow = mist::Options {
        speed: false,
        stack: Some("bank2".into()),
        ..mist::Options::default()
    };
    let compiled = compile_program(FIB, &slow).unwrap();
    assert_eq!(
        emulated(&compiled.program, compiled.output, 1).printed(),
        "55"
    );
}
