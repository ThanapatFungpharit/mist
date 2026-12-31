//! Size-for-speed trades (DOCS §8.1): inlining every function, unrolling loops
//! with a constant trip count and duplicating joins that receive constants. Each
//! must keep what the program does, and run fewer instructions.

use mist::analysis::dominators::{Dominators, loops};
use mist::calls::{plan_calls, prepare_calls};
use mist::codegen::{LIMIT, generate_any};
use mist::intern::Name;
use mist::ir::*;
use mist::storage::{Options, select_storage};
use mist::{compile, compile_program};
use mist_vm::check;
use rayon::prelude::*;

use crate::codegen::{DEFAULT, FIB, emulated, expected, generate, plain, ran, try_planned};
use crate::{assert_has, assert_lacks, behavior, in_time, optimized};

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
            let mut slow = check::reference(&plain(source), None);
            let program = fast(source);
            let quick = check::reference(&program, None);
            if slow.overflow && !quick.overflow {
                // Its arrays left the stack a smaller category: a bank holds all of it.
                let roomy = try_planned(source, &Options::default(), Some("bank9")).unwrap();
                slow = check::reference(&roomy, None);
                assert!(!slow.overflow, "{source}");
            }
            let mut is_same = check::is_same(&quick, &slow);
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
        "let mut a = [0; 8]; for i in 0..8 { a[i] = i * 3 + 1; } \
         let mut t = 0; for r in 0..5 { for i in 0..8 { t += a[i] * r; } } print(t);",
    );
    assert_eq!(generate(&program, DEFAULT).text, "print 920\n");
}

/// Unrolling is a speed level of the whole compiler (DECISIONS.md V8).
#[test]
fn waits_in_an_unrolled_loop_become_one() {
    let source = "for i in 0..4 { wait(0.25); }";
    let text = compile(source, &mist::Options::default()).unwrap().text;
    let waits: Vec<&str> = text.lines().filter(|x| x.starts_with("wait")).collect();
    assert_eq!(waits, ["wait 1"]);
}

#[test]
fn unrolling_keeps_break_and_continue() {
    let source = "let x = @tick; let mut s = 0; for i in 0..10 { \
         if i == x + 5 { break; } if i % 2 == 0 { continue; } s += i; } print(s);";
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
             for i in 0..4 { a[i] = (n * (i + 3)) % 11; } \
             for i in 0..4 { if a[i] == 1 { at = i; } } \
             if at >= 0 { print(\"at \"); print(at); } else { print(\"none\"); } \
             print(\" \"); print(at * 2);",
            "at 1 2",
        ),
        // A break that does something first joins the loop's normal end.
        (
            "let n = @links + 35; let mut at = -1; let mut t = 0; \
             for i in 0..6 { t += i * n; if t > 100 { at = i; break; } } \
             if n > 5 { print(t); } print(at);",
            "1082",
        ),
        // The same, with a value of each kind of exit used in a later loop.
        (
            "let n = @links + 35; let mut s = 0; for r in 0..n { let mut t = r; \
             for i in 0..5 { t += i; if t == 20 { t = 1; break; } \
             if t > 30 { t -= 30; break; } } \
             if t % 2 == 0 { s += t; } else { s -= 1; } } print(s);",
            "140",
        ),
    ];
    for (source, printed) in cases {
        let program = fast(source);
        // A loop to `n` may be two: its repeated body, and the laps left (O21).
        assert!(loop_count(&program) <= 2 * source.matches("0..n").count());
        assert_eq!(check::reference(&program, None).printed.concat(), printed);
        assert_eq!(ran(&program).printed(), printed);
    }
}

/// What `source` prints, compiled as a whole and at the fastest level alone: with
/// the loops whose bodies are repeated, whatever the estimate prefers. `@links` is
/// 1, and `n` 36.
#[track_caller]
fn assert_prints(source: &str, printed: &str) {
    let source = format!("let n = @links + 35; {source}");
    assert_eq!(ran(&fast(&source)).printed(), printed, "{source}");
    let whole = compile_program(&source, &mist::Options::default()).unwrap();
    let ran = emulated(&whole.program, whole.output, 1);
    assert_eq!(ran.printed(), printed, "{source}");
}

/// The unrolled loop leaves a block with an edge from each lap. The range of `n` there was
/// widened as in a loop, and moved by one each time it was found (OPTIMIZE.md O10).
#[test]
fn ranges_after_an_unrolled_loop_settle() {
    // The cell holds zeros, so one lap runs.
    for (laps, test, printed) in [
        (7, "1 + c > b", "0 6 1"),
        (100, "1 + c > b", "0 99 1"),
        (9, "2 + c > b", "0 8 1"),
        (7, "1 + c < b", ""),
    ] {
        let source = format!(
            "link cell = cell1; let mut a = cell.read(0); let b = cell.read(1);
             let mut c = 1; let mut w = {laps};
             while w > 0 and a < 1 {{ w -= 1; a += 1; c -= 1; }}
             if {test} {{ print(c, \" \", w, \" \", a); }}"
        );
        assert_prints(&source, printed);
    }
}

/// Each operation once looked through all of those before it (OPTIMIZE.md O15).
#[test]
fn a_long_run_of_statements_compiles_in_time() {
    let lines = "a = a * 3 + 1;\n".repeat(12_000);
    let source = format!("let mut a = @time;\n{lines}print(a);");
    let options = mist::Options {
        speed: false,
        ..mist::Options::default()
    };
    let error = in_time(8, move || mist::compile(&source, &options)).unwrap_err();
    assert_has(&error.to_string(), &["more than the 1000"]);
}

/// What `next` gives is an `Option`, which each way out of it makes with a constant. So
/// the test of it goes (OPTIMIZE.md O13), and the loop is a counted one like any other.
#[test]
fn a_loop_over_next_runs_as_fast_as_one_by_hand() {
    const COUNT: &str = "struct Count { at: number, end: number } impl Count { \
         func next(&mut self) -> Option<number> { \
         if self.at >= self.end { return None; } self.at += 1; Some(self.at) } }";
    // It leaves as `next` does, so that both are laid out alike.
    let by_hand = |body: &str| {
        format!(
            "let mut t = 0; let mut at = @links; \
             loop {{ if at >= 200 {{ break; }} at += 1; {body} }} print(t);"
        )
    };
    for (own, hand, printed) in [
        (
            format!(
                "{COUNT} let mut t = 0; for x in (Count {{ at: @links, end: 200 }}) {{ t += x * x % 7; }} print(t);"
            ),
            by_hand("t += at * at % 7;"),
            "400",
        ),
        // The value is used in more blocks than one.
        (
            format!(
                "{COUNT} let mut t = 0; let mut c = Count {{ at: @links, end: 200 }}; \
                     while let Some(x) = c.next() {{ if x % 3 == 0 {{ continue; }} t += x; }} print(t);"
            ),
            by_hand("if at % 3 == 0 { continue; } t += at;"),
            "13466",
        ),
        // The count is used after the loop.
        (
            format!(
                "{COUNT} let mut t = 0; let mut c = Count {{ at: @links, end: 200 }}; \
                     while let Some(x) = c.next() {{ if t > 5000 {{ break; }} t += x; }} print(t, c.at);"
            ),
            by_hand("if t > 5000 { break; } t += at;").replace("print(t)", "print(t, at)"),
            "5049101",
        ),
    ] {
        let steps = |source: &str| {
            let compiled = compile_program(source, &mist::Options::default()).unwrap();
            let ran = emulated(&compiled.program, compiled.output, 1);
            assert_eq!(ran.printed(), printed, "{source}");
            ran.counts.iter().sum::<u64>()
        };
        let (own_steps, hand_steps) = (steps(&own), steps(&hand));
        assert!(
            own_steps <= hand_steps,
            "{own_steps} and {hand_steps}: {own}"
        );
    }
}

/// One test for several copies of a counted loop's body, with what is left over
/// done by the loop itself (OPTIMIZE.md O21).
#[test]
fn counted_loops_print_what_rust_does() {
    // Every number of laps, none included.
    for laps in -1..20 {
        let sum = (0..laps).fold(0, |s, i| (s * 3 + i) % 1009);
        assert_prints(
            &format!(
                "let mut s = 0; for i in 0..n - {} {{ s = (s * 3 + i) % 1009; }} print(s);",
                36 - laps
            ),
            &sum.to_string(),
        );
    }
    let mut kept = Vec::new();
    for i in 0..36 {
        if i % 3 != 0 {
            if i * i > 900 {
                kept.push(-i);
                break;
            }
            kept.push(i);
        }
    }
    let (last, sum) = (-kept.pop().unwrap(), kept.iter().sum::<i32>());
    assert_prints(
        "let mut s = 0; let mut last = 0; for i in 0..n { if i % 3 == 0 { continue; } \
         if i * i > n * 25 { last = i; break; } s += i; } print(s); print(\" \"); print(last);",
        &format!("{sum} {last}"),
    );
    // Down, by more than 1, to a bound that isn't whole.
    let down: i32 = (0..).map(|k| 36 - 3 * k).take_while(|j| *j >= 4).sum();
    assert_prints(
        "let mut s = 0; let mut j = n; while j >= 3.5 { s += j; j -= 3; } print(s);",
        &down.to_string(),
    );
    let short = (0..36).flat_map(|a| (0..a % 7).map(move |b| a * b + 1));
    assert_prints(
        "let mut s = 0; for a in 0..n { for b in 0..a % 7 { s += a * b + 1; } } print(s);",
        &short.sum::<i32>().to_string(),
    );
}

/// The test of all copies at once holds for bounds that aren't whole, and `null`
/// reads as 0 in it as in the loop's own (O21).
#[test]
fn counted_loops_end_at_any_bound() {
    let laps = |bound: f64, is_through: bool| {
        let is_in = |i: &i32| {
            let i = f64::from(*i);
            if is_through { i <= bound } else { i < bound }
        };
        (0..).take_while(is_in).count()
    };
    // What `n / 0` is reads as 0.
    let bounds = [
        ("n / 0", 0.0),
        ("n / 8", 4.5),
        ("n / 9", 4.0),
        ("n / -8", -4.5),
        ("n / 5 + 0.99", 8.19),
        ("n / 7", 36.0 / 7.0),
    ];
    for (bound, value) in bounds {
        for (cmp, is_through) in [("<", false), ("<=", true)] {
            assert_prints(
                &format!(
                    "let b = {bound}; let mut laps = 0; let mut i = 0; \
                     while i {cmp} b {{ laps += 1; i += 1; }} print(laps);"
                ),
                &laps(value, is_through).to_string(),
            );
        }
    }
}

/// A body repeated until its values come back needs no test of them (O21).
#[test]
fn loops_whose_values_cycle_print_what_rust_does() {
    let (mut up, mut s) = (true, 0);
    let mut by_phase = [0; 3];
    let (mut k, mut hits) = (0, 0);
    for i in 0..36 {
        s += if up { i } else { -2 * i };
        up = !up;
        by_phase[i as usize % 3] += i;
        k += 1;
        if k == 4 {
            (k, hits) = (0, hits + i);
        }
    }
    assert_prints(
        "let mut up = true; let mut s = 0; \
         for i in 0..n { if up { s += i; } else { s -= 2 * i; } up = not up; } print(s);",
        &s.to_string(),
    );
    assert_prints(
        "let mut p = 0; let mut a = 0; let mut b = 0; let mut c = 0; for i in 0..n { \
         if p == 0 { a += i; } else if p == 1 { b += i; } else { c += i; } \
         p = (p + 1) % 3; } print(a); print(\" \"); print(b); print(\" \"); print(c);",
        &by_phase.map(|x| x.to_string()).join(" "),
    );
    assert_prints(
        "let mut k = 0; let mut s = 0; \
         for i in 0..n { k += 1; if k == 4 { k = 0; s += i; } } print(s);",
        &hits.to_string(),
    );
    // The digits of 7777 * 36 = 279972, from the last, of alternating signs.
    assert_prints(
        "let mut x = n * 7777; let mut sign = 1; let mut s = 0; while x > 0 { \
         s += sign * (x % 10); sign = -sign; x = div_floor(x, 10); } print(s);",
        &(2 - 7 + 9 - 9 + 7 - 2).to_string(),
    );
}

/// A loop on constants alone is what it ends with, whatever its laps depend on
/// (O24).
#[test]
fn loops_on_constants_run_while_compiling() {
    let gcd = "func gcd(a: number, b: number) -> number { let mut x = a; let mut y = b; \
               while y != 0 { let t = x % y; x = y; y = t; } x } ";
    let collatz = "let mut longest = 0; let mut at = 0; for n in 1..100 { let mut x = n; \
                   let mut steps = 0; while x != 1 { if x % 2 == 0 { x = x / 2; } \
                   else { x = 3 * x + 1; } steps += 1; } \
                   if steps > longest { longest = steps; at = n; } } \
                   print(at); print(\" \"); print(longest);";
    let sum = format!(
        "{gcd} let mut s = 0; for a in 1..60 {{ for b in 1..60 {{ s += gcd(a, b); }} }} \
         print(s);"
    );
    for (source, printed) in [
        (sum.as_str(), "print 9500\n"),
        (collatz, "print \"97 118\"\n"),
    ] {
        let output = compile(source, &mist::Options::default()).unwrap();
        assert_eq!(output.text, printed);
    }
    // What a loop does, or an input that isn't known, keeps it.
    let kept = format!("{gcd} print(gcd(@links + 35, 24));");
    let program = fast(&kept);
    assert_eq!(loop_count(&program), 1);
    assert_eq!(ran(&program).printed(), "12");
    let endless = optimized("let mut i = 0; while i >= 0 { i = (i + 1) % 7; }");
    assert_eq!(loop_count(&endless), 1);
}

/// What only some paths need is computed on them (O23).
#[test]
fn values_are_computed_where_they_are_used() {
    let source = "let mut s = 0; for i in 0..n { let far = sqrt(i * 7 + n); let near = i * i % 11; \
                  if @time > 5 { s += far; } else { s += near; } } print(s);";
    let near: i32 = (0..36).map(|i| i * i % 11).sum();
    assert_prints(source, &near.to_string());
    let program = fast(&format!("let n = @links + 35; {source}"));
    let ran = ran(&program);
    // The branch is never taken, so no root is ever computed.
    let roots = (ran.lines().into_iter().zip(&ran.counts)).filter(|(x, _)| x.contains("op sqrt"));
    let roots: Vec<u64> = roots.map(|(_, count)| *count).collect();
    assert!(
        !roots.is_empty() && roots.iter().all(|n| *n == 0),
        "{roots:?}"
    );
}

/// Each element is a variable of its own: no lookup, no memory.
#[test]
fn duplicated_joins_make_indices_constant() {
    let source = "func pick(x: number) -> number { if x % 3 == 0 { 2 } \
         else if x % 2 == 0 { 1 } else { 0 } } \
         let mut c = [0; 3]; let n = @tick + 20; let mut i = 0; \
         while i < n { c[pick(i)] += 1; i += 1; } print(c[0]); print(c[1]); print(c[2]);";
    let ran = ran(&fast(source));
    assert_lacks(&ran.output.text, &["lookup", "read"]);
    assert_eq!(ran.outcome.printed, expected(source));
}

/// Unrolled fully this would need some 4000 lines.
#[test]
fn the_compiler_backs_off_to_fit() {
    let source = "let x = @tick; let mut s = 0; \
         for i in 0..200 { s += (x + i) * (x - i) % 7 + i / (x + 1); } print(s);";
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
/// (STORAGE.md §5.6). What `@links` decides keeps the compiler from running
/// the sieve itself (OPTIMIZE.md O24).
#[test]
fn strip_mining_splits_a_loop_entered_by_an_unrolled_if() {
    let source = "let mut a = [false; 600]; \
         for i in 2..sqrt(600) { if a[i] or @links > 5 { continue; } \
         let mut j = i * i; while j < 600 { a[j] = true; j += i; } } \
         for i in 2..600 { if not a[i] { print(i); print(\" \"); } }";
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
             while b != 0 { let t = a % b; a = b; b = t; } print(a);",
            "48",
        ),
        // Three in turn; the loop may end in any of the copies.
        (
            "let n = @links + 10; let mut a = 0; let mut b = 0; let mut c = 1; \
             for i in 0..n { let t = a + b + c; a = b; b = c; c = t; } \
             print(a); print(\" \"); print(b); print(\" \"); print(c);",
            "149 274 504",
        ),
        // A swap, with a way out in the middle.
        (
            "let n = @links * 7; let mut a = n; let mut b = n + 1; let mut s = 0; \
             while true { s = s * 2 + a; if s > 500 { break; } \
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

/// What the fastest program prints, in the emulator.
fn printed(source: &str) -> String {
    let compiled = compile_program(source, &mist::Options::default()).unwrap();
    let run = emulated(&compiled.program, compiled.output, 1);
    run.outcome.printed.concat()
}

/// A division by 0 gives null, which prints as such and reads as 0.
#[test]
fn null_reads_as_zero_in_arithmetic_only() {
    let source = "let n = @links; let x = 5 / (n - n); let y = x + 0; print(y * 2 + n - n); \
                  print(\" \"); print(x); print(\" \"); let z = x + 0; print(z);";
    assert_eq!(printed(source), "0 null 0");
}

/// One template for text chosen at run time, filled by `format`.
#[test]
fn chosen_text_goes_into_a_template() {
    let source = "link display = message1; let k = @links % 3; for i in 0..4 { let n = (i + k) % 3; print(n); print(\" full\"); \
                  print(if n == 1 { \" crate, \" } else { \" crates, \" }); } print(\"done\"); display.print_flush();";
    let one = compile_program(source, &mist::Options::default()).unwrap();
    assert!(one.output.text.contains("format"), "{}", one.output.text);
    let k = check::options(&one.program, &one.output).builtins[&Name::new("links")].number() % 3.0;
    let expected: String = (0..4)
        .map(|i| (i + k as i64) % 3)
        .map(|n| format!("{n} full crate{}, ", if n == 1 { "" } else { "s" }))
        .collect();
    assert_eq!(printed(source), expected + "done");
}

/// The blocks of a loop stay together (CODEGEN.md G4), so a program of many small
/// loops needs no jump back from each.
#[test]
fn what_follows_a_loop_stands_right_after_it() {
    let source = "let mut s = 0; for i in 0..60 { let mut d = (@links * 7919 + i * 104729) % 65536; \
                  while d != 0 { s += 1; d = d & (d - 1); } } print(s);";
    let compiled = compile_program(source, &mist::Options::default()).unwrap();
    let loops = compiled.output.text.matches("op and").count();
    let jumps = compiled.output.text.matches(" always").count();
    assert!(jumps * 4 <= loops.max(4), "{loops} loops, {jumps} jumps");
}
