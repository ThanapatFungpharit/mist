//! Bounds checks: left out in `unsafe` blocks (SEMANTICS.md S20), proven one side
//! at a time (OPTIMIZE.md O20), done by jump tables (STORAGE.md M10); and `select`
//! (CODEGEN.md G17). What each program prints is written out or worked out in Rust,
//! as the interpreter and the compiler share their lowering.

use std::collections::BTreeSet;

use mist::ir::{Instr, printer};
use mist::mlog::Value;
use mist::semantics::check_source;
use mist::syntax::{parse, printer as source_printer};
use mist::{Options, compile, compile_program};
use mist_vm::{Emulator, Ending, Outcome, check, emulator};
use rayon::prelude::*;

use crate::codegen::{DEFAULT, generate, like, plain, ran};
use crate::remote::{LOGIC4, chain};
use crate::testing::Random;
use crate::{count, errors, lowered, optimized};

/// The sides of bounds checks the program runs, in order.
fn checks_in(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    let is_check =
        |x: &str| like(x, "jump # lessThanEq * -1") || like(x, "jump # greaterThanEq * #");
    let checks = lines.iter().filter(|x| is_check(x)).filter_map(|x| {
        let words: Vec<&str> = x.split(' ').collect();
        let target: usize = words[1].parse().unwrap();
        (lines[target] == "stop").then(|| words[2].to_owned())
    });
    checks.collect()
}

fn text_of(source: &str) -> String {
    generate(&plain(source), DEFAULT).text
}

fn checks(source: &str) -> Vec<String> {
    checks_in(&text_of(source))
}

/// The run of the compiled program with `@waveTime` as given, a number of which the
/// compiler knows nothing, and `@time` too.
#[track_caller]
fn behaves_with(source: &str, time: f64, options: &Options) -> Outcome {
    let compiled = compile_program(source, options).unwrap_or_else(|e| panic!("{source}: {e}"));
    let options = emulator::Options {
        builtins: ["waveTime", "time"]
            .map(|name| (name.into(), Value::Number(time)))
            .into_iter()
            .collect(),
        ..check::options(&compiled.program, &compiled.output)
    };
    Emulator::new(&compiled.output.text, options)
        .unwrap()
        .run(emulator::STEPS, 1)
        .unwrap()
}

#[track_caller]
fn behaves(source: &str, time: f64) -> Outcome {
    behaves_with(source, time, &Options::default())
}

#[track_caller]
fn printed(source: &str, time: f64) -> String {
    let out = behaves(source, time);
    assert_eq!(out.ending, Ending::End, "{source}");
    out.printed.concat()
}

fn slow() -> Options {
    Options {
        speed: false,
        ..Options::default()
    }
}

/// Each number, and a space after it.
fn spaced(numbers: &[f64]) -> String {
    numbers.iter().map(|x| format!("{x} ")).collect()
}

// unsafe blocks (GRAMMAR.md D18, SEMANTICS.md S20).

const UNKNOWN: &str = "let mut a = [10, 20, 30]; let i = @waveTime; ";

/// A program after [`UNKNOWN`].
fn unknown(rest: &str) -> String {
    format!("{UNKNOWN}{rest}")
}

#[test]
fn an_unsafe_block_checks_no_index() {
    assert_ne!(checks(&unknown("a[i] = 7; print(a[0]);")), [""; 0]);
    for (rest, expected) in [
        ("unsafe { a[i] = 7; } print(a[0]); print(a[1]);", "107"),
        // Blocks inside it are unsafe too.
        (
            "let mut s = 0; unsafe { while s < 40 { if s >= 0 { s += a[i]; } } } print(s);",
            "40",
        ),
        // It has a value.
        ("let x = unsafe { a[i] }; print(x + 1);", "21"),
        ("print(1 + unsafe { let j = i + 1; a[j] });", "31"),
    ] {
        let source = unknown(rest);
        assert_eq!(checks(&source), [""; 0], "{rest}");
        assert_eq!(printed(&source, 1.0), expected, "{rest}");
    }
}

/// Before it, after it, and in a function it calls.
#[test]
fn checks_outside_an_unsafe_block_stay() {
    let after = unknown("unsafe { a[i] = 1; } a[i] += 2; print(a[1]);");
    assert!(!checks(&after).is_empty());
    assert_eq!(printed(&after, 1.0), "3");
    assert_eq!(behaves(&after, 3.0).ending, Ending::Stop);
    let called = format!(
        "func at(a: &Array<number, 3>, i: number) -> number {{ a[i] }} {UNKNOWN}\
         a[i % 3] = 5; print(unsafe {{ at(&a, i) }});"
    );
    assert_eq!(printed(&called, 1.0), "5");
    assert_eq!(behaves(&called, 5.0).ending, Ending::Stop);
}

/// GVN may not let the unsafe element stand for the checked one.
#[test]
fn an_unsafe_access_is_not_a_proof() {
    let source = unknown("let x = unsafe { a[i] }; let y = a[i]; print(x + y);");
    assert_eq!(checks(&source).len(), 2);
    assert_eq!(behaves(&source, 4.0).ending, Ending::Stop);
    assert_eq!(printed(&source, 1.0), "40");
}

#[test]
fn an_unsafe_block_still_checks_everything_else() {
    let range = "index 2 is out of range for Array<number, 2> (valid: 0 to 1)";
    assert_eq!(errors("let a = [1, 2]; print(unsafe { a[2] });"), [range]);
    assert_ne!(errors("let x = unsafe { 1 }; unsafe { x = 2; }"), [""; 0]);
    assert_ne!(errors("let mut x = 1; unsafe { x = \"a\"; }"), [""; 0]);
    let options = Options {
        is_unsafe: true,
        ..Options::default()
    };
    let error = compile("let a = [1, 2]; print(a[2]);", &options)
        .err()
        .unwrap();
    assert!(
        error.to_string().contains("index 2 is out of range"),
        "{error}"
    );
}

/// An instance for a short array may have accesses that only the others run
/// (SEMANTICS.md S29).
#[test]
fn an_access_for_longer_arrays_is_compiled_too() {
    let functions = "
func at<const N>(a: &mut Array<number, N>, x: number) -> number {
    if N > 2 { a[2] += x; a[2] } else if x > 1 { if a.len == 2 { a[1] } else { a[0] } } else { -1 }
}
func peaks<const N>(a: &Array<number, N>) -> number {
    let mut n = 0;
    for i in 1..N - 1 { if a[i] > a[i - 1] and a[i] > a[i + 1] { n += 1; } }
    n
}
let mut a = [@waveTime]; let mut b = [4, @waveTime]; let mut c = [1, @waveTime, -3];
";
    let calls = "print(at(&mut a, @waveTime), \" \", at(&mut b, @waveTime), \" \", at(&mut c, @waveTime), \" \", peaks(&a), peaks(&b), peaks(&c));";
    let source = format!("{functions}{calls}");
    for options in [Options::default(), slow()] {
        let run = behaves_with(&source, 7.0, &options);
        assert_eq!(run.ending, Ending::End);
        assert_eq!(run.printed.concat(), "7 7 4 001");
    }
}

#[test]
fn unsafe_is_a_keyword_before_a_block_only() {
    for source in ["let unsafe = 1;", "unsafe print(1);", "unsafe func f() { }"] {
        assert!(parse(source).is_err(), "{source}");
    }
    let program = parse("unsafe { print(1); }").unwrap();
    assert!(source_printer::program(&program).starts_with("(expr (unsafe"));
}

#[test]
fn an_unsafe_sub_array_is_copied_without_checks() {
    let source = "func last(r: &Array<number, 2>) -> number { r[1] } \
         let mut m = [[1, 2], [3, 4]]; let i = @waveTime; m[@links % 2][0] = 9; ";
    assert_eq!(
        printed(&format!("{source}print(unsafe {{ last(&m[i]) }});"), 1.0),
        "4"
    );
    let checked = behaves(&format!("{source}print(last(&m[i]));"), 2.0);
    assert_eq!(checked.ending, Ending::Stop);
}

/// Whether each element read at an index only known at run time is unsafe.
fn marks(program: &mist::ir::Program) -> Vec<bool> {
    let functions = program.each_function();
    let marks = functions.flat_map(|f| f.instrs()).filter_map(|i| match i {
        Instr::Elem {
            indices, is_unsafe, ..
        } if indices[0].value().is_some() => Some(*is_unsafe),
        _ => None,
    });
    marks.collect()
}

#[test]
fn the_ir_marks_unsafe_elements() {
    let program = lowered(&unknown("print(unsafe { a[i] }); print(a[i]);"));
    assert_eq!(marks(&program), [true, false]);
    assert_eq!(count(&printer::program(&program), " unsafe"), 1);
}

/// `--unsafe` covers the whole program (S20).
#[test]
fn the_unsafe_option_covers_the_program_and_its_functions() {
    let source = format!(
        "func at(a: &Array<number, 3>, i: number) -> number {{ a[i] }} {UNKNOWN}\
         a[i] += 5; print(at(&a, i)); print(a[0]);"
    );
    let (program, analysis) = check_source(&source).unwrap();
    let everywhere = marks(&mist::ir::lower(&program, &analysis, true));
    assert!(everywhere.len() >= 2 && everywhere.iter().all(|m| *m));
    for speed in [true, false] {
        let safe = Options {
            speed,
            ..Options::default()
        };
        let quick = Options {
            is_unsafe: true,
            ..safe.clone()
        };
        assert_eq!(behaves_with(&source, 3.0, &safe).ending, Ending::Stop);
        assert_eq!(checks_in(&compile(&source, &quick).unwrap().text), [""; 0]);
        let out = behaves_with(&source, 1.0, &quick);
        assert_eq!(
            (out.ending, out.printed.concat().as_str()),
            (Ending::End, "2510")
        );
    }
}

/// A failed check on a helper tells the program before it stops. The functions
/// don't fit one processor together.
#[test]
fn the_unsafe_option_covers_helper_processors() {
    let table = "let mut t = [1, 2, 3]; t[a % 5] = a; t[a * 7 % 4] }";
    let source = format!("{LOGIC4}{}", chain(12, 45).replace("a }", table));
    for is_unsafe in [false, true] {
        let options = Options {
            is_unsafe,
            ..slow()
        };
        let output = compile(&source, &options).unwrap();
        assert!(!output.helpers.is_empty());
        for (_, own) in &output.helpers {
            assert_ne!(own.text.contains("set mistcall -1\nstop"), is_unsafe);
        }
    }
}

#[test]
fn unsafe_runs_fewer_instructions() {
    let source = |step: &str| {
        unknown(&format!(
            "let mut t = 0; while t < 50 {{ {step} t += 1; }} print(a[1]);"
        ))
    };
    let safe = ran(&plain(&source("a[(i + t) % 4 - 1] += 1;")));
    let quick = ran(&plain(&source("unsafe { a[(i + t) % 4 - 1] += 1; }")));
    assert!(quick.output.estimate < safe.output.estimate);
    assert_eq!(safe.outcome.ending, Ending::Stop);
}

// One side at a time (OPTIMIZE.md O20).

/// Values loaded from an array may be null: no range, yet the tests hold for the
/// number each reads as.
#[test]
fn only_unproven_sides_are_tested() {
    let setup = "let mut a = [1, 2, 3]; a[@links % 3] = 4; let mut v = [0; 4]; v[@links % 4] = 2; \
         let i = v[@links * 3 % 4]; let j = v[@links * 7 % 4]; ";
    let (low, high) = ("lessThanEq", "greaterThanEq");
    for (body, sides) in [
        ("print(a[i]);", vec![low, high]),
        ("if i >= 0 { print(a[i]); }", vec![high]),
        ("if i < 3 { print(a[i]); }", vec![low]),
        ("if i >= 0 and i < 3 { print(a[i]); }", vec![]),
        ("if i <= 3 and i >= 0 { print(a[i]); }", vec![high]),
        ("print(a[abs(i) % 3]);", vec![]),
        ("if i >= j { print(a[i - j]); }", vec![high]),
        ("if i > j { print(a[j - i]); }", vec![low, high]),
    ] {
        assert_eq!(checks(&format!("{setup}{body}")), sides, "{body}");
    }
}

#[test]
fn a_later_check_stands_for_an_earlier_one() {
    let both = unknown("a[@links % 3] = 4; let s = a[i - 1] + a[i]; print(s);");
    // 0 <= i - 1 and i < 3: the other two follow.
    let mut sides = checks(&both);
    sides.sort();
    assert_eq!(sides, ["greaterThanEq", "lessThanEq"]);
    for (time, ending) in [
        (0.0, Ending::Stop),
        (1.0, Ending::End),
        (2.0, Ending::End),
        (3.0, Ending::Stop),
    ] {
        assert_eq!(behaves(&both, time).ending, ending, "{time}");
    }
    // Something seen in between keeps the first check where it is.
    let seen = behaves(&unknown("print(a[i - 1]); print(\" \"); print(a[i]);"), 3.0);
    assert_eq!(
        (seen.printed.concat().as_str(), seen.ending),
        ("30 ", Ending::Stop)
    );
}

/// Each implies the other, so one of them has to stay.
#[test]
fn checks_of_the_same_index_dont_both_go() {
    for other in ["a[i]", "b[i]", "a[i + 0]"] {
        let source = unknown(&format!(
            "let mut b = [4, 5, 6]; b[i % 3] = 8; let s = a[i] + {other}; print(s);"
        ));
        let ending = |time| behaves(&source, time).ending;
        assert_eq!(
            [3.0, -1.0, 1.0].map(ending),
            [Ending::Stop, Ending::Stop, Ending::End],
            "{other}"
        );
    }
}

/// `abs(w) < 3` after a test of `floor(w)`: facts about one-argument operations
/// once crashed range analysis.
#[test]
fn a_function_of_one_value_bounds_itself() {
    let source = "let mut a = [0; 9]; let w = @waveTime * 0.5; let x = floor(w); \
         if x <= 4 { if abs(w) < 3 { a[w] = 1; } } print(a[x % 9]);";
    assert_eq!(printed(source, 5.0), "1");
}

#[test]
fn optimizing_twice_keeps_the_checks_left() {
    let mut program = optimized(&unknown("print(a[i - 1] + a[i]);"));
    let once = printer::program(&program);
    mist::opt::optimize(&mut program);
    assert_eq!(printer::program(&program), once);
}

// Jump tables that check the bounds (STORAGE.md M10).

fn tally(n: usize) -> String {
    format!(
        "let mut a = [0; {n}]; for k in 0..{n} {{ a[k] = k * k % 7; }} \
         let mut i = @waveTime; let mut t = 0; \
         while t < 200 {{ a[i] += t; i = (i * 5 + 3) % {n}; t += 1; }} \
         for k in 0..{n} {{ print(a[k]); print(\" \"); }}"
    )
}

#[test]
fn a_table_updates_the_right_element() {
    for n in [12, 20] {
        let source = tally(n);
        let output = compile(&source, &Options::default()).unwrap();
        assert!(output.text.contains("read @counter"));
        for time in [0.0, 3.0, 7.5] {
            let mut a: Vec<f64> = (0..n).map(|k| (k * k % 7) as f64).collect();
            let mut i = time;
            for t in 0..200 {
                a[i as usize] += f64::from(t);
                i = (i * 5.0 + 3.0) % n as f64;
            }
            assert_eq!(printed(&source, time), spaced(&a));
        }
    }
}

#[test]
fn a_table_stops_out_of_range() {
    let branching = "let mut a = [4; 12]; let mut i = @waveTime; let mut s = 0; let mut t = 0; \
         while t < 50 { if a[i] > t { s += 1; } a[(t * 5) % 12] = t; \
         i = (i * 5 + 3) % 12; t += 1; } print(s);";
    for source in [&tally(12), branching] {
        for time in [-1.0, -7.0, 12.0, 13.5, 4000.0] {
            let out = behaves(source, time);
            assert_eq!((out.ending, out.printed.len()), (Ending::Stop, 0), "{time}");
        }
    }
}

/// (IR.md §4.2)
#[test]
fn a_table_truncates_a_small_negative_index_to_zero() {
    let source = "let mut a = [5; 12]; let i = @waveTime; let mut t = 0; \
         while t < 50 { a[i] += t; t += 1; } print(a[0]);";
    assert_eq!(printed(source, -0.5), "1230");
    assert_eq!(printed(source, 0.0), "1230");
}

#[test]
fn a_table_truncates_the_index_and_nothing_else() {
    let source = "let mut a = [4; 5]; let w = @waveTime * 0.5; \
         for q in 0..5 { a[q] = (q * 7 + @waveTime) % 11; } a[w] += w; print(a[2]);";
    assert_eq!(printed(source, 5.0), "10.5"); // (2 * 7 + 5) % 11 + 2.5
}

/// Splitting the first access renames what it loads: the second's index.
#[test]
fn the_index_of_a_table_may_come_out_of_another() {
    let source = "let mut a = [0; 12]; let mut b = [0; 12]; \
         for k in 0..12 { b[k] = k; } let i = @waveTime; let mut t = 0; \
         while t < i * 10 { let x = t * 3 + i; a[(x + 1) % 12] += 1; \
         let j = a[(x + 1) % 12]; if t % 2 == 0 { b[j] += t; } t += 1; } \
         for k in 0..12 { print(b[k]); print(\" \"); }";
    let mut a = [0_usize; 12];
    let mut b: Vec<f64> = (0..12).map(f64::from).collect();
    for t in 0..40 {
        let k = (t * 3 + 4 + 1) % 12;
        a[k] += 1;
        if t % 2 == 0 {
            b[a[k]] += t as f64;
        }
    }
    let output = compile(source, &Options::default()).unwrap();
    assert!(output.text.contains("read @counter"));
    assert_eq!(printed(source, 4.0), spaced(&b));
}

#[test]
fn a_table_makes_the_program_faster() {
    let estimate = |options| compile(&tally(12), options).unwrap().estimate;
    assert!(estimate(&Options::default()) < estimate(&slow()));
}

// Each arm of a table can end with the block's branch (M10).

#[test]
fn the_arms_of_a_table_test_the_element() {
    for n in [3, 6, 10] {
        let source = format!(
            "let mut a = [0; {n}]; for k in 0..{n} {{ a[k] = (k * 37 + @waveTime) % 23; }} \
             let mut t = 0; while t < 40 {{ let mut most = 0; let mut least = 0; \
             for k in 1..{n} {{ if a[k] > a[most] {{ most = k; }} \
             if a[k] < a[least] {{ least = k; }} }} \
             a[most] -= 2; a[least] += 1; t += 1; }} \
             for k in 0..{n} {{ print(a[k]); print(\" \"); }}"
        );
        // With 3 elements, copies of the code know each index instead.
        let output = compile(&source, &Options::default()).unwrap();
        assert!(n == 3 || output.text.contains("read @counter"));
        for time in [0, 5] {
            let mut a: Vec<f64> = (0..n).map(|k| f64::from((k * 37 + time) % 23)).collect();
            for _ in 0..40 {
                // The first of equal elements.
                let first = |is_better: fn(f64, f64) -> bool| {
                    (1..a.len()).fold(0, |best, k| if is_better(a[k], a[best]) { k } else { best })
                };
                let (most, least) = (first(|x, y| x > y), first(|x, y| x < y));
                a[most] -= 2.0;
                a[least] += 1.0;
            }
            assert_eq!(printed(&source, f64::from(time)), spaced(&a));
        }
    }
}

/// The loaded value, the index and a fraction go on past the branch.
#[test]
fn the_arms_of_a_table_branch_to_different_blocks() {
    let source = "let mut a = [0; 12]; for k in 0..12 { a[k] = k * 5 % 12; } \
         let mut i = @waveTime; let mut s = 0; let mut t = 0; while t < 60 { \
         if a[i] > 6 { a[i] -= 3; s += i; } else { a[i] += 2; s -= t; } \
         i = (i * 5 + 3) % 12; t += 1; } print(s); print(\" \"); \
         for k in 0..12 { print(a[k]); print(\" \"); }";
    for time in [0.0, 3.0, 7.5] {
        let mut a: Vec<f64> = (0..12).map(|k| f64::from(k * 5 % 12)).collect();
        let (mut i, mut s) = (time, 0.0);
        for t in 0..60 {
            if a[i as usize] > 6.0 {
                a[i as usize] -= 3.0;
                s += i;
            } else {
                a[i as usize] += 2.0;
                s -= f64::from(t);
            }
            i = (i * 5.0 + 3.0) % 12.0;
        }
        assert_eq!(printed(source, time), spaced(&[s]) + &spaced(&a));
    }
}

// select (CODEGEN.md G17).

fn looping(body: &str) -> String {
    format!("let mut s = 0; for i in 0..floor(@waveTime) * 9 {{ {body} }} print(s);")
}

#[test]
fn select_chooses_a_value() {
    let larger = |s, i| if i % 4 > s % 5 { i } else { s };
    let smaller = |s, i| (if s > i * 3 { i } else { s }) + 2;
    for (body, passes, step) in [
        (
            "if i % 4 > s % 5 { s = i; }",
            27,
            &larger as &dyn Fn(i32, i32) -> i32,
        ),
        (
            "let v = if s > i * 3 { i } else { s }; s = v + 2;",
            18,
            &smaller,
        ),
    ] {
        let source = looping(body);
        let output = compile(&source, &Options::default()).unwrap();
        assert!(output.text.contains("select "), "{}", output.text);
        let expected = (0..passes).fold(0, step).to_string();
        assert_eq!(printed(&source, f64::from(passes / 9)), expected);
    }
}

#[test]
fn select_replaces_only_arms_that_set_variables() {
    let straight = text_of("let x = @waveTime; let y = if x > 3 { 1 } else { x }; print(y);");
    assert_eq!(
        straight,
        "set _v0 @waveTime\nselect _v0 lessThanEq _v0 3 _v0 1\nprint _v0\n"
    );
    // Arms that do more than set variables keep their jump.
    let arms = text_of(&looping("if i > 4 { print(i); s = i; }"));
    assert!(!arms.contains("select"));
}

/// An 8-entry cache, as `lru-cache` in research/mindcode-bench: it has 242 hits
/// with a seed of 36.
#[test]
fn both_ways_the_same_value_is_a_set() {
    let source = "
        let mut key = [-1; 8];
        let mut used = [0; 8];
        let mut hits = 0;
        let mut x = floor(@waveTime);
        for t in 1..400 {
            x = (x * 1103 + 12345) % 65536;
            let k = x % 14;
            let mut at = -1;
            let mut oldest = 0;
            for i in 0..8 {
                if key[i] == k { at = i; }
                if used[i] < used[oldest] { oldest = i; }
            }
            if at >= 0 { hits += 1; } else { at = oldest; key[at] = k; }
            used[at] = t;
        }
        print(hits);";
    let text = text_of(source);
    let same = text
        .lines()
        .filter(|x| x.starts_with("select "))
        .filter(|x| {
            let words: Vec<&str> = x.split(' ').collect();
            words[words.len() - 1] == words[words.len() - 2]
        });
    assert_eq!(same.count(), 0, "{text}");
    assert_eq!(printed(source, 36.0), "242");
}

// Random programs: the unoptimized IR in the interpreter and the compiled MLOG print
// and stop alike. `@waveTime` is 1 in both, hidden from the optimizer.

const NAMES: [&str; 3] = ["u", "v", "w"];

fn expression(r: &mut Random, depth: u32) -> String {
    if depth > 2 || r.share() < 0.35 {
        let numbers = ["0", "1", "2", "3", "5", "7", "0.5"];
        let of_name = r.share() < 0.75;
        return (if of_name {
            r.choose(&NAMES)
        } else {
            r.choose(&numbers)
        })
        .to_owned();
    }
    let (a, b) = (expression(r, depth + 1), expression(r, depth + 1));
    match r.below(7) {
        0 => format!("({a} + {b})"),
        1 => format!("({a} - {b})"),
        2 => format!("min({a}, {b})"),
        3 => format!("max({a}, {b})"),
        4 => format!("abs({a})"),
        5 => format!("floor({a})"),
        _ => format!("({a} % {})", r.choose(&["3", "5", "2.5"])),
    }
}

fn random_program(seed: u64) -> String {
    let mut r = Random::new(seed);
    let k = r.choose(&[1, 2, 3, 5, 8]);
    let mut out = format!(
        "let mut a = [1; {}]; let mut b = [2; 12]; let mut s = 0; \
         let mut u = @waveTime * {k}; let mut v = u - 2; let mut w = u * 0.5; ",
        r.choose(&[3, 6, 9])
    );
    for _ in 0..4 + r.below(5) {
        let (array, name) = (r.choose(&["a", "b"]), r.choose(&NAMES));
        let (i, x) = (expression(&mut r, 0), expression(&mut r, 2));
        let c = r.choose(&["<", "<=", ">", ">="]);
        let test = format!("{} {c} {}", expression(&mut r, 2), expression(&mut r, 2));
        out += &match r.below(6) {
            0 => format!("{array}[{i}] += {x}; "),
            1 => format!("s += {array}[{i}]; "),
            2 => format!("if {test} {{ {array}[{i}] = {x}; }} "),
            3 => format!("if {test} {{ {name} = {x}; }} "),
            4 => format!("for q in 0..min({x}, 6) {{ {array}[{i}] += q; s += b[q]; }} "),
            _ => "print(s); ".to_owned(),
        };
    }
    out + "print(s); print(a[0]); print(a[2]); print(b[1]); print(b[5]);"
}

#[test]
fn random_indices_stop_where_they_should() {
    let endings: BTreeSet<String> = (0..400)
        .into_par_iter()
        .filter_map(|seed| {
            let source = random_program(seed);
            // A constant index may be out of range.
            let (program, analysis) = check_source(&source).unwrap();
            if !analysis.is_ok() {
                return None;
            }
            let options = mist_vm::interpreter::Options {
                mlog_print: true,
                ..Default::default()
            };
            let lowered = mist::ir::lower(&program, &analysis, false);
            let want = mist_vm::interpret(&lowered, &options);
            let got = behaves(&source, 1.0);
            assert_eq!(got.ending, want.ending, "{source}");
            assert_eq!(got.printed.concat(), want.printed.concat(), "{source}");
            Some(format!("{:?}", want.ending))
        })
        .collect();
    assert_eq!(endings.into_iter().collect::<Vec<_>>(), ["End", "Stop"]);
}

/// The game's clock only counts up from 0 (OPTIMIZE.md O10), so what is worked out from
/// it needs no check for a negative index.
#[test]
fn the_clock_is_never_negative() {
    for clock in ["@time", "@tick", "@second", "@minute"] {
        let source = format!(
            "let mut a = [0; 16]; let mut slot = floor({clock} % 16);
             for k in 0..100 {{
                 a[slot] += k;
                 slot += 5;
                 if slot >= 16 {{ slot -= 16; }}
             }}
             let mut s = 0; for x in a {{ s += x; }} print(s);"
        );
        assert_eq!(checks(&source), Vec::<String>::new(), "{clock}");
    }
    let source = "let mut a = [0; 16]; let mut slot = floor(@time % 16);
        for k in 0..100 { a[slot] += k; slot += 5; if slot >= 16 { slot -= 16; } }
        for x in a { print(x, \" \"); }";
    for time in [0.0, 7.9, 1_234_567.5] {
        let mut expected = [0; 16];
        let start = (time % 16.0) as usize;
        for k in 0..100 {
            expected[(start + 5 * k) % 16] += k;
        }
        let expected: String = expected.iter().map(|x| format!("{x} ")).collect();
        assert_eq!(printed(source, time), expected, "{time}");
    }
}
