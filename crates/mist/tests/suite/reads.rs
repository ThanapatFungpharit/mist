//! Uses of build 160's `read`: constant strings (STORAGE.md §5.8), jump tables for
//! small arrays (§5.9), dispatch (CODEGEN.md G4) and tabulated expressions
//! (OPTIMIZE.md O15).
//!
//! The other suites check that the interpreter and the emulator agree, and both
//! run what lowering made. Here the printed text of each program is given by
//! itself: written out, or computed by the same loop in Rust.

use mist::storage::{Strategy, Tables};
use mist::{CompileError, Options, compile, compile_program};
use mist_vm::{Emulator, Ending, check};

use crate::codegen::{Ran, emulated, plain, planned, ran_right};
use crate::storage::prefer;
use crate::{assert_has, assert_lacks, count, in_time};

/// `@thisx` is 1 in the emulator, and unknown to the compiler.
const X: &str = "let x = floor(@thisx); ";
const READ: &str = " \"\\u";
const DISPATCH: &str = "read @counter \"";

#[track_caller]
fn compiled(source: &str, options: &Options) -> Ran {
    let compiled = compile_program(source, options).unwrap_or_else(|e| panic!("{source}: {e}"));
    emulated(&compiled.program, compiled.output, 1)
}

/// The program after [`X`], as the compiler makes it.
#[track_caller]
fn ran(source: &str) -> Ran {
    compiled(&format!("{X}{source}"), &Options::default())
}

/// What a sum over `n` passes ends as.
fn sum(n: i64, step: impl Fn(f64, i64) -> f64) -> String {
    (0..n).fold(0.0, step).to_string()
}

/// Each source, what it prints, and something its MLOG has.
fn loops() -> Vec<(&'static str, String, Option<&'static str>)> {
    let weights = [3, 1, 4, 1, 5, 9, 2, 6];
    let halves = [0.5, 1.5, -2.0, 3.0, 4.5, 0.0, 1.0, 2.0];
    let flags = [true, false, false, true, true];
    let grid = [[1, 2, 3], [40, 50, 60]];
    let classified = |k: i64| match k * 13 % 40 - 20 {
        -3 => 1,
        -2 => 20,
        -1 => 300,
        0 => 4,
        1 => 50,
        _ => 6,
    };
    // Of k * 37 % 100 + 0.5.
    let banded = |k: i64| match k * 37 % 100 {
        ..10 => 1,
        10..25 => 2,
        25..50 => 3,
        _ => 4,
    };
    let counted = |i: i64| (0..500).filter(|k| k * k % 5 == i).sum::<i64>();
    // Most mix a value into the sum this way. It starts from a 0 that isn't known
    // while compiling, or the loop would run then (OPTIMIZE.md O24).
    let mixed = |n: i64, value: &dyn Fn(i64) -> f64| sum(n, |s, k| s * 3.0 % 997.0 + value(k));
    let at = |k: i64, size: i64| usize::try_from(k % size).unwrap();
    vec![
        (
            "let a = [3, 1, 4, 1, 5, 9, 2, 6]; let mut s = @links - 1; \
             for k in 0..500 { s = s * 3 % 997 + a[(k * 3) % 8]; } print(s);",
            mixed(500, &|k| f64::from(weights[at(k * 3, 8)])),
            Some(READ),
        ),
        (
            "let a = [0.5, 1.5, -2, 3, 4.5, 0, 1, 2]; let mut s = @links - 1; \
             for k in 0..500 { s = s * 3 % 997 + a[(k * 3) % 8]; } print(s);",
            mixed(500, &|k| halves[at(k * 3, 8)]),
            None,
        ),
        (
            "let a = [true, false, false, true, true]; let mut s = @links - 1; \
             for k in 0..500 { if a[(k * 3) % 5] { s += k; } else { s -= 1; } } \
             print(s);",
            sum(500, |s, k| {
                if flags[at(k * 3, 5)] {
                    s + k as f64
                } else {
                    s - 1.0
                }
            }),
            None,
        ),
        (
            "let a = [[1, 2, 3], [40, 50, 60]]; let mut s = @links - 1; \
             for k in 0..300 { s = s * 3 % 997 + a[k % 2][s % 3]; } print(s);",
            sum(300, |s, k| {
                s * 3.0 % 997.0 + f64::from(grid[at(k, 2)][(s % 3.0) as usize])
            }),
            Some(READ),
        ),
        (
            "let mut s = @links - 1; for k in 0..500 { let q = (k * 13) % 40 - 20; \
             s = s * 3 % 997; \
             match q { -3 => { s += 1; }, -2 => { s += 20; }, -1 => { s += 300; }, \
             0 => { s += 4; }, 1 => { s += 50; }, _ => { s += 6; }, } } print(s);",
            mixed(500, &|k| f64::from(classified(k))),
            None,
        ),
        (
            "let mut s = @links - 1; for k in 0..500 { let h = (k * 37) % 100 + 0.5; \
             s = s * 3 % 997; \
             if h < 10 { s += 1; } else if h < 25 { s += 2; } \
             else if h < 50 { s += 3; } else { s += 4; } } print(s);",
            mixed(500, &|k| f64::from(banded(k))),
            Some(DISPATCH),
        ),
        (
            "let z = @links - 1; let mut a = [0, 0, 0, 0, 0]; \
             for k in 0..500 { a[(k * k + z) % 5] += k; } \
             for i in 0..5 { print(a[i]); print(\" \"); }",
            (0..5).map(|i| format!("{} ", counted(i))).collect(),
            Some(DISPATCH),
        ),
        (
            "let mut s = @links - 1; for k in 0..500 { let b = (k * 7) % 16; \
             s = s * 3 % 997 + (b * b + 3) % 11; } print(s);",
            mixed(500, &|k| (((k * 7 % 16).pow(2) + 3) % 11) as f64),
            Some(READ),
        ),
    ]
}

#[test]
fn loops_print_what_the_same_loop_does_in_rust() {
    for (source, printed, has) in loops() {
        for speed in [true, false] {
            let options = Options {
                speed,
                ..Options::default()
            };
            let ran = compiled(source, &options);
            assert_eq!(
                (ran.printed(), ran.outcome.ending),
                (printed.clone(), Ending::End)
            );
            assert_has(&ran.output.text, has.filter(|_| speed).as_slice());
        }
    }
}

/// A read takes the place of all work between it and the nearest value that saves the most
/// (OPTIMIZE.md O15): here `a`, whether through one operation or two that meet again. What
/// needs a second value, as `z`, stays.
#[test]
fn a_read_starts_at_the_nearest_value() {
    let body = |body: &str| {
        let source = format!(
            "let z = @links - 1; let mut s = z; \
             for k in 0..500 {{ let a = k * 7 % 11; {body} }} print(s);"
        );
        compiled(&source, &Options::default())
    };
    let mixed =
        |value: &dyn Fn(i64) -> i64| sum(500, |s, k| s * 3.0 % 997.0 + value(k * 7 % 11) as f64);
    let meets = body("let b = a * 3 + 1; let c = a * a; s = s * 3 % 997 + (b + c) % 5;");
    assert_eq!(meets.printed(), mixed(&|a| (a * 3 + 1 + a * a) % 5));
    let codes = r#""\u0001\u0000\u0001\u0004\u0004\u0001\u0000\u0001\u0004\u0004\u0001""#;
    assert_has(&meets.output.text, &[codes]);
    assert_lacks(&meets.output.text, &[" 5\n"]);
    let needs_two = body("let b = a * 3 + 1; s = s * 3 % 997 + (b + z) % 5;");
    assert_eq!(needs_two.printed(), mixed(&|a| (a * 3 + 1) % 5));
    let codes = r#""\u0001\u0004\u0007\u000a\u000d\u0010\u0013\u0016\u0019\u001c\u001f""#;
    assert_has(&needs_two.output.text, &[codes, " 5\n"]);
}

/// Finding what a string can stand for takes time that grows with the program, not with its
/// cube: this took 14 seconds in a release build.
#[test]
fn a_long_chain_is_tabulated_soon() {
    let source = "let a = [[1, 2, 3], [40, 50, 60]]; let mut s = @links - 1; \
                  for k in 0..300 { s = s * 3 % 997 + a[k % 2][s % 3]; } print(s);";
    in_time(5, || compile(source, &Options::default()).map(|_| ())).unwrap();
}

#[test]
fn a_string_checks_its_index_with_one_jump() {
    let cases = [
        ("x - 1", "a3b"),
        ("x + 2", "a1b"),
        ("x - 1.5", "a3b"), // truncated to 0 (STORAGE.md M3)
        ("x + 2.5", "a1b"),
        ("x - 2", "a"),
        ("x + 3", "a"),
        ("x + 1000000", "a"),
    ];
    for (index, printed) in cases {
        let ran = ran(&format!(
            "let a = [3, 1, 4, 1]; print(\"a\"); print(a[{index}]); print(\"b\");"
        ));
        let is_inside = printed.ends_with('b');
        let ending = if is_inside { Ending::End } else { Ending::Stop };
        assert_eq!(
            (ran.printed().as_str(), ran.outcome.ending),
            (printed, ending)
        );
        assert_has(&ran.output.text, &["strictEqual"]);
        assert_lacks(&ran.output.text, &["lessThanEq"]);
    }
}

#[test]
fn a_string_holds_content_and_enums() {
    let content = ran("let a = [@copper, @lead, @titanium, @coal]; print(a[x + 1]);");
    assert_has(&content.output.text, &["lookup item", READ]);
    assert_eq!(content.printed(), "@titanium");
    let variants = ran("enum E { A, B, C } let a = [E::C, E::A, E::B, E::C]; \
         match a[x + 1] { E::A => { print(\"A\"); } E::B => { print(\"B\"); } \
         E::C => { print(\"C\"); } }");
    assert_has(&variants.output.text, &[READ]);
    assert_eq!(variants.printed(), "B");
}

#[test]
fn an_array_that_changes_is_no_string() {
    let ran = ran("let mut a = [3, 1, 4, 1]; a[2] = x; print(a[x + 1]); print(a[x]);");
    assert_eq!(ran.printed(), "11");
}

#[test]
fn a_constant_string_is_held_when_read_in_several_places() {
    let cells: Vec<String> = (0..80).map(|k| (k * k % 101).to_string()).collect();
    let ran = ran(&format!(
        "let a = [{}]; print(a[x + 5]); print(\" \"); \
         if x > 0 {{ print(a[x + 40]); }} print(\" \"); print(a[x + 78]);",
        cells.join(", ")
    ));
    assert_eq!(
        ran.printed(),
        [&*cells[6], &cells[41], &cells[79]].join(" ")
    );
    let text = &ran.output.text;
    assert!(count(text, "\\u0024") <= 2 * count(text, "set _s0"));
}

#[test]
fn a_match_on_an_unproven_integer() {
    // What x is, and which arm runs.
    let cases = [
        ("x - 1", "zero"),
        ("x", "one"),
        ("x + 2", "three"),
        ("x + 3", "other"),
        ("x - 2", "other"),
        ("x - 3000", "other"),
        ("x + 90000", "other"),
    ];
    let source = |value: &str| {
        format!(
            "match {value} {{ 0 => {{ print(\"zero\"); }} 1 => {{ print(\"one\"); }} \
             2 => {{ print(\"two\"); }} 3 => {{ print(\"three\"); }} \
             _ => {{ print(\"other\"); }} }}"
        )
    };
    for (value, arm) in cases {
        let ran = ran(&source(value));
        assert_has(&ran.output.text, &[DISPATCH]);
        assert_eq!(ran.printed(), arm);
    }
    // 1.5 equals no case, but `read` would truncate it to 1.
    let ran = compiled(&source("@thisx * 1.5"), &Options::default());
    assert_lacks(&ran.output.text, &[DISPATCH]);
    assert_eq!(ran.printed(), "other");
}

/// A loop's test copied to its bottom jumps past a test already settled: into the
/// middle of a dispatch, which has no lines. The compiler once printed 4001 here.
#[test]
fn a_loop_test_on_the_dispatched_value() {
    let source = "let mut x = 1; let mut n = 0; let mut s = 0; let mut seed = 7; \
         while x != 0 { \
         if x == 1 { s += 1; } else if x == 2 { s += 10; } \
         else if x == 3 { s += 100; } else { s += 1000; } \
         n += 1; seed = (seed * 31 + 11) % 101; x = seed % 5; } \
         print(n); print(\" \"); print(s);";
    for speed in [true, false] {
        let options = Options {
            speed,
            ..Options::default()
        };
        assert_eq!(compiled(source, &options).printed(), "5 1112");
    }
}

/// `old` leaves its arm, and two arrays share an index.
#[test]
fn split_arrays_keep_what_is_used_after_the_arms() {
    let (mut a, mut b, mut s) = ([0i64; 4], [1i64; 4], 0);
    for k in 0..400 {
        let i = (k * k + k) as usize % 4;
        let old = a[i];
        a[i] = old + b[i];
        b[i] = (b[i] * 3 + k) % 50;
        s = (s + old * k) % 9973;
    }
    let printed = format!("{s} {} {} {} {}", a[0], a[1], a[2], a[3]);
    for memory in [vec![], vec!["cell1".into()]] {
        let options = Options {
            memory,
            ..Options::default()
        };
        let ran = compiled(
            "let mut a = [0, 0, 0, 0]; let mut b = [1, 1, 1, 1]; let mut s = 0; \
             for k in 0..400 { let i = (k * k + k) % 4; let old = a[i]; \
             a[i] = old + b[i]; b[i] = (b[i] * 3 + k) % 50; s = (s + old * k) % 9973; } \
             print(s); for i in 0..4 { print(\" \"); print(a[i]); }",
            &options,
        );
        assert_eq!(ran.printed(), printed);
    }
}

#[test]
fn an_unproven_index_is_not_split() {
    let ran = ran("let mut a = [0, 0, 0, 0]; a[x] += 5; a[x + 1] += 6; \
         for i in 0..4 { print(a[i]); } a[x + 3] += 1; print(9);");
    assert_eq!(
        (ran.printed().as_str(), ran.outcome.ending),
        ("0560", Ending::Stop)
    );
}

/// research/MINDCODE-TECHNIQUES.md A5.
#[test]
fn a_key_known_at_compile_time_is_its_variable() {
    let keyed = prefer(Strategy::Keyed, mist::storage::Options::default());
    let program = |source| planned(&format!("{X}{source}"), &keyed);
    let ran = ran_right(&program(
        "let mut a = [x, 2, 3, 4, 5, 6, 7, 8, 9]; a[x + 3] = 7; print(a[0]);",
    ));
    assert_has(&ran.output.text, &["print graphite-press"]);
    assert_lacks(&ran.output.text, &["@this \"graphite-press\""]);
    assert_eq!(ran.printed(), "1");
    // It is read before a store by a run-time key.
    let ran = ran_right(&program(
        "let mut a = [4, 2, 3, 4, 5, 6, 7, 8, 9]; a[0] = x * 4; let old = a[0]; \
         a[x - 1] = 7; print(old); print(a[0]);",
    ));
    assert_eq!(ran.printed(), "47");
}

/// A table call reaches `_a0_<k>` by name (STORAGE.md §5.7).
#[test]
fn a_table_element_is_not_taken_for_a_variable_of_its_own() {
    let source = "func walk(n: number) -> number { let mut a = [n, n * 2, n * 3]; \
         if n <= 0 { 0 } else { let r = walk(n - 1); a[n % 3] += r; \
         a[0] + a[1] + a[2] } } print(walk(4));";
    for tables in [Tables::Full, Tables::Hybrid] {
        let options = Options {
            tables: Some(tables),
            speed: false,
            ..Options::default()
        };
        assert_eq!(compiled(source, &options).printed(), "60");
    }
}

#[test]
fn code_longer_than_the_game_takes_is_an_error() {
    let long = "x".repeat(1100);
    let prints: String = (0..100)
        .map(|k| format!("print(\"{k}{long}\"); print(x); "))
        .collect();
    let error = compile(&format!("{X}{prints}"), &Options::default()).unwrap_err();
    assert!(matches!(error, CompileError::Codegen(_)));
    assert_has(
        &error.to_string(),
        &["characters of code, more than the 102400"],
    );
}

#[test]
fn the_emulator_reads_strings_as_the_game_does() {
    let cases: [(&[&str], &str); 7] = [
        (&["read r \"\\u0005\\u0007\" 1", "print r"], "7"),
        (
            &[
                "read r \"\\u0005\" 4",
                "jump 3 strictEqual r null",
                "print 1",
                "print 2",
            ],
            "2",
        ),
        (
            &["set r 0", "jump 3 strictEqual r null", "print 1", "print 2"],
            "12",
        ),
        (&["lookup item r 6", "sensor r r @id", "print r"], "6"),
        (
            &[
                "sensor r null @id",
                "jump 3 strictEqual r null",
                "print 1",
                "print 2",
            ],
            "2",
        ),
        (
            &[
                "read @counter \"\\u0002\\u0003\" 9",
                "stop",
                "print 1",
                "print 2",
            ],
            "",
        ),
        (
            &[
                "read @counter \"\\u0002\\u0003\" 1",
                "stop",
                "print 1",
                "print 2",
            ],
            "2",
        ),
    ];
    let program = plain("let a = 1;");
    let output = compile("let a = 1;", &Options::default()).unwrap();
    for (lines, printed) in cases {
        let options = check::options(&program, &output);
        let outcome = Emulator::new(&lines.join("\n"), options)
            .unwrap()
            .run(1000, 1)
            .unwrap();
        assert_eq!(outcome.printed.concat(), printed, "{lines:?}");
    }
}
