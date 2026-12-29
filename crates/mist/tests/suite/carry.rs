//! Elements reused on other laps and ways (OPTIMIZE.md O26): a program prints the same
//! with and without, and reads fewer of them.
//!
//! What each program prints is worked out here by the same steps in Rust, as the
//! interpreter and the emulator both run what the compiler made. `@links` is 1 in these
//! runs, which the compiler doesn't know.

use mist::calls::{plan_calls, prepare_calls};
use mist::codegen::generate_any;
use mist::ir::{Program, verify};
use mist::opt::{carry, optimize};
use mist::storage::{Options, select_storage};
use mist::{compile_program, intern::Name};
use mist_vm::{Emulator, Ending, check};
use rayon::prelude::*;

use crate::codegen::{DRAFT, Ran, emulated, plain, ran_right, try_planned};
use crate::storage::memory;
use crate::testing::Random;
use crate::{behavior, optimized, testing};

/// The program with its elements reused, if there are any to.
fn try_carried(source: &str, options: &Options, stack: Option<&'static str>) -> Option<Program> {
    let mut program = optimized(source);
    prepare_calls(&mut program, false, 0);
    select_storage(&mut program, options).ok()?;
    if !carry(&mut program) {
        return None;
    }
    verify(&program).unwrap_or_else(|e| panic!("{source}: {e}"));
    optimize(&mut program);
    verify(&program).unwrap_or_else(|e| panic!("{source}: {e}"));
    plan_calls(&mut program, stack.map(Name::new)).ok()?;
    Some(program)
}

/// A loop that reads and writes an array through indices that move on some laps only.
fn random_loop(random: &mut Random) -> String {
    let index = |random: &mut Random| {
        let i = random.choose(&["i", "j", "k"]);
        match random.below(8) {
            0..5 => i.to_string(),
            5 => format!("({i} + 1) % 12"),
            6 => format!("({i} * m) % 12"),
            _ => format!("floor({i} / 2)"),
        }
    };
    let statement = |random: &mut Random| {
        let (to, from) = (index(random), index(random));
        let i = random.choose(&["i", "j", "k"]);
        match random.below(10) {
            0..4 => format!("s = (s * 3 + a[{to}] - a[{from}]) % 1009;"),
            4 => format!("a[{to}] = a[{from}] + 1;"),
            5 => format!("let t = a[{to}]; a[{to}] = a[{from}]; a[{from}] = t;"),
            6..8 => format!("{i} = ({i} + 1) % 12;"),
            8 => format!("if {i} > 0 {{ {i} -= 1; }}"),
            _ => format!("{i} += 1; if {i} == 12 {{ break; }}"),
        }
    };
    let mut body = String::new();
    for _ in 0..1 + random.below(3) {
        let test = random.choose(&["s % 2 == 0", "a[i] > a[j]", "n % 3 == 0", "i < j"]);
        let [first, then, other] = [(); 3].map(|()| statement(random));
        body += &format!("{first} if {test} {{ {then} }} else {{ {other} }} ");
    }
    let last = random.choose(&[
        "",
        "if s % 7 == 1 { continue; } ",
        "if s % 97 == 5 { break; } ",
    ]);
    let moved = statement(random);
    format!(
        "let m = @links; let mut a = [0; 12]; for x in 0..12 {{ a[x] = (x * 7) % 12 * m; }}
        let mut i = 0; let mut j = 11; let mut k = m * 3; let mut s = 0; let mut n = 0;
        while n < 60 * m {{ n += 1; {body}{last}{moved} }}
        print(i, j, k, s, n); for x in a {{ print(\" \", x); }}"
    )
}

/// The behavior tests' programs, those of the repository, and random loops.
fn programs() -> Vec<String> {
    let mut all = behavior::programs();
    all.extend(testing::programs().into_iter().map(|(_, source)| source));
    let mut random = Random::new(26);
    all.extend((0..400).map(|_| random_loop(&mut random)));
    all
}

/// The program before tail duplication, whose copies would tell other elements apart.
fn drafted(program: &Program) -> Option<Ran> {
    let output = generate_any(program, DRAFT).ok()?;
    Some(emulated(program, output, 1))
}

/// The reads of keyed elements that ran.
fn reads(ran: &Ran) -> u64 {
    ran.executed("read * @this *")
}

/// Runs the program without and with its elements reused: it must print `expected` both
/// times. Gives the drafts of both.
#[track_caller]
fn both(source: &str, expected: &str) -> (Ran, Ran) {
    let program = try_carried(source, &Options::default(), None);
    let program = program.unwrap_or_else(|| panic!("nothing reused in {source}"));
    let [before, after] = [plain(source), program].map(|program| {
        let ran = ran_right(&program);
        assert_eq!(ran.printed(), expected, "{source}");
        assert_eq!(ran.outcome.ending, Ending::End, "{source}");
        drafted(&program).unwrap()
    });
    (before, after)
}

/// Runs a program in which nothing may be reused, or not what would be wrong.
#[track_caller]
fn right(source: &str, expected: &str) {
    assert_eq!(ran_right(&plain(source)).printed(), expected, "{source}");
    if let Some(program) = try_carried(source, &Options::default(), None) {
        assert_eq!(ran_right(&program).printed(), expected, "{source}");
    }
    let compiled = compile_program(source, &mist::Options::default()).unwrap();
    let ran = emulated(&compiled.program, compiled.output, 1);
    assert_eq!(ran.printed(), expected, "{source}");
}

const TWO_SUM: &str = "let mut a = [0; 60];
for i in 0..60 { a[i] = i * 3 + @links % 5; }
let mut pairs = 0;
for target in 50..150 {
    let mut lo = 0;
    let mut hi = 59;
    while lo < hi {
        let s = a[lo] + a[hi];
        if s == target { pairs += 1; lo += 1; hi -= 1; }
        else if s < target { lo += 1; }
        else { hi -= 1; }
    }
}
print(pairs);";

fn two_sum(links: i64) -> String {
    let a: Vec<i64> = (0..60).map(|i| i * 3 + links % 5).collect();
    let pairs = (50..150).map(|target| {
        let sums = (0..60).flat_map(|lo| (lo + 1..60).map(move |hi| (lo, hi)));
        sums.filter(|(lo, hi)| a[*lo] + a[*hi] == target).count()
    });
    pairs.sum::<usize>().to_string()
}

/// Each lap moves one index, so the other's element is the one read a lap ago.
#[test]
fn two_indices_read_one_element_a_lap() {
    let (before, after) = both(TWO_SUM, &two_sum(1));
    assert!(
        reads(&after) * 10 < reads(&before) * 7,
        "{} of {}",
        reads(&after),
        reads(&before)
    );
    assert!(after.counts.iter().sum::<u64>() < before.counts.iter().sum());
}

/// The compiler itself chooses the program that reuses them.
#[test]
fn the_compiler_reuses_them_where_it_pays() {
    let compiled = compile_program(TWO_SUM, &mist::Options::default()).unwrap();
    assert!(compiled.program.carried);
    let mut options = check::options(&compiled.program, &compiled.output);
    options
        .builtins
        .insert("@links".into(), mist::mlog::Value::Number(36.0));
    let mut emulator = Emulator::new(&compiled.output.text, options).unwrap();
    let outcome = emulator.run(100_000, 1).unwrap();
    assert_eq!(outcome.ending, Ending::End);
    assert_eq!(outcome.printed.concat(), "561");
    assert_eq!(two_sum(36), "561");
    // 43,050 without.
    let steps: u64 = emulator.counts.iter().sum();
    assert!(steps < 40_000, "{steps}");
}

/// The second of two neighbours is the first of the next two, and is found once.
#[test]
fn swapped_neighbours_carry_one() {
    let source = "let mut a = [0; 24]; let mut x = @links;
for i in 0..24 { x = (x * 1103 + 12345) % 1000; a[i] = x; }
for i in 0..23 { for j in 0..23 - i {
    if a[j] > a[j + 1] { let t = a[j]; a[j] = a[j + 1]; a[j + 1] = t; }
} }
for i in 0..24 { print(a[i]); print(\" \"); }";
    let mut x = 1;
    let mut a: Vec<i64> = (0..24)
        .map(|_| {
            x = (x * 1103 + 12345) % 1000;
            x
        })
        .collect();
    a.sort_unstable();
    let expected: String = a.iter().map(|x| format!("{x} ")).collect();
    let (before, after) = both(source, &expected);
    let found = [before, after].map(|ran| ran.executed("lookup"));
    assert!(found[1] * 3 < found[0] * 2, "{found:?}");
}

/// A write through another index, which may be the same, ends the reuse.
#[test]
fn a_write_that_may_touch_it_ends_the_reuse() {
    let source = "let mut a = [0; 40]; let k = @links;
for i in 0..40 { a[i] = i * @links; }
let mut lo = 0; let mut hi = 39; let mut s = 0;
while lo < hi {
    s += a[lo] * 2 + a[hi];
    a[(lo * k) % 40] += 7;
    if s % 3 == 0 { lo += 1; } else { hi -= 1; }
}
print(s);";
    let mut a: Vec<i64> = (0..40).collect();
    let (mut lo, mut hi, mut s) = (0, 39, 0);
    while lo < hi {
        s += a[lo] * 2 + a[hi];
        a[lo] += 7;
        if s % 3 == 0 {
            lo += 1;
        } else {
            hi -= 1;
        }
    }
    right(source, &s.to_string());
}

/// A function that writes the array does too.
#[test]
fn a_call_that_writes_it_ends_the_reuse() {
    let source = "func bump(a: &mut Array<number, 40>, at: number, left: number) -> number {
    a[at] += 1;
    if left > 0 { bump(a, (at + 7) % 40, left - 1) } else { a[at] }
}
let mut a = [0; 40];
for i in 0..40 { a[i] = i * @links; }
let mut lo = 0; let mut hi = 39; let mut s = 0;
while lo < hi {
    s += a[lo] * 2 + a[hi];
    s += bump(&mut a, lo, 6 + @links);
    if s % 3 == 0 { lo += 1; } else { hi -= 1; }
}
print(s);";
    let mut a: Vec<i64> = (0..40).collect();
    let (mut lo, mut hi, mut s) = (0, 39, 0);
    while lo < hi {
        s += a[lo] * 2 + a[hi];
        let mut at = lo;
        for left in (0..=7).rev() {
            a[at] += 1;
            if left > 0 {
                at = (at + 7) % 40;
            }
        }
        s += a[at];
        if s % 3 == 0 {
            lo += 1;
        } else {
            hi -= 1;
        }
    }
    right(source, &s.to_string());
}

/// An index that leaves the array on a later lap stops the program where it did.
#[test]
fn an_index_out_of_range_stops_where_it_did() {
    let source = "let mut a = [0; 30];
for i in 0..30 { a[i] = i * 3 + @links; }
let mut lo = 0; let mut hi = 20; let mut n = 0;
while n < 100 {
    print(n); print(\" \");
    let s = a[lo] + a[hi];
    if s % 2 == 0 { lo += 1; } else { hi += 1; }
    n += 1;
}
print(\"never\");";
    let a: Vec<i64> = (0..30).map(|i| i * 3 + 1).collect();
    let (mut lo, mut hi, mut expected) = (0, 20, String::new());
    for n in 0..100 {
        expected += &format!("{n} ");
        let (Some(x), Some(y)) = (a.get(lo), a.get(hi)) else {
            break;
        };
        if (x + y) % 2 == 0 {
            lo += 1;
        } else {
            hi += 1;
        }
    }
    assert!(expected.len() < 200, "it stops");
    let before = ran_right(&plain(source));
    assert!(
        before.printed().starts_with(&expected),
        "{}",
        before.printed()
    );
    assert!(!before.printed().contains("never"));
    right(source, &before.printed());
}

/// Two indices that aren't whole may read one element, and a step doesn't tell them
/// apart.
#[test]
fn an_index_that_is_not_whole_is_right() {
    let source = "let mut a = [0; 40];
for i in 0..40 { a[i] = i * i * @links; }
let mut x = @links / 2; let mut s = 0;
while x < 38 {
    s = (s * 3 + a[floor(x)] + a[floor(x + 1)] * 2) % 10007;
    a[floor(x + 0.5)] += 1;
    x += 0.5;
}
print(s);";
    let mut a: Vec<i64> = (0..40).map(|i| i * i).collect();
    let (mut x, mut s) = (0.5_f64, 0);
    while x < 38.0 {
        s = (s * 3 + a[x as usize] + a[(x + 1.0) as usize] * 2) % 10007;
        a[(x + 0.5) as usize] += 1;
        x += 0.5;
    }
    right(source, &s.to_string());
}

/// Loops that run no lap, or end by `break` or `continue`, with their values used after.
#[test]
fn values_after_the_loop_are_right() {
    let source = "let mut a = [0; 40];
for i in 0..40 { a[i] = (i * 7) % 11 * @links; }
for start in 0..12 {
    let mut lo = start * 2; let mut hi = 20; let mut s = 0;
    while lo < hi {
        let t = a[lo] + a[hi];
        if t == 13 { break; }
        s += t;
        if t % 3 == 1 { lo += 1; continue; }
        hi -= 1;
    }
    print(lo); print(\",\"); print(hi); print(\",\"); print(s); print(\" \");
}";
    let a: Vec<i64> = (0..40).map(|i| (i * 7) % 11).collect();
    let mut expected = String::new();
    for start in 0..12 {
        let (mut lo, mut hi, mut s) = (start * 2, 20, 0);
        while lo < hi {
            let t = a[lo] + a[hi];
            if t == 13 {
                break;
            }
            s += t;
            if t % 3 == 1 {
                lo += 1;
                continue;
            }
            hi -= 1;
        }
        expected += &format!("{lo},{hi},{s} ");
    }
    both(source, &expected);
}

/// Every program does the same with its elements reused, also with its arrays in memory.
#[test]
fn reuse_keeps_what_the_program_does() {
    let sources = programs();
    let setups = [
        (Options::default(), None),
        (memory(&["bank1", "bank2"]), Some("bank9")),
    ];
    let cases: Vec<_> = (sources.iter())
        .flat_map(|source| setups.iter().map(move |setup| (source, setup)))
        .collect();
    let checked: Vec<Option<bool>> = (cases.par_iter())
        .map(|(source, (options, stack))| {
            let program = try_carried(source, options, *stack)?;
            let before = try_planned(source, options, *stack).ok()?;
            let expected = check::reference(&before, None);
            let got = check::reference(&program, None);
            Some(expected.overflow || got.overflow || check::is_same(&got, &expected))
        })
        .collect();
    let failed: Vec<_> = (cases.iter().zip(&checked))
        .filter(|(_, is_same)| **is_same == Some(false))
        .map(|((source, _), _)| source)
        .collect();
    assert!(failed.is_empty(), "{failed:#?}");
    let reused = checked.iter().flatten().count();
    assert!(reused > 60, "only {reused} programs reuse anything");
}

/// No program finds or reads more elements with them reused. A few run more in all, by
/// what passing them on takes, which is why the compiler compares both; together they run
/// fewer.
#[test]
fn reuse_never_reads_more() {
    let sources = programs();
    let options = Options::default();
    let work = |ran: &Ran| {
        let found = ran.executed("lookup") + ran.executed("sensor * * @name");
        (ran.counts.iter().sum::<u64>(), reads(ran) + found)
    };
    let checked: Vec<Option<[(u64, u64); 2]>> = (sources.par_iter())
        .map(|source| {
            let after = drafted(&try_carried(source, &options, None)?)?;
            let before = drafted(&try_planned(source, &options, None).ok()?)?;
            // Cut off after some steps, the faster one gets further.
            let is_whole = before.outcome.ending != Ending::Timeout;
            is_whole.then(|| [work(&before), work(&after)])
        })
        .collect();
    let failed: Vec<_> = (sources.iter().zip(&checked))
        .filter_map(|(source, counts)| Some((source, (*counts)?)))
        .filter(|(_, [before, after])| after.1 > before.1)
        .collect();
    assert!(failed.is_empty(), "{failed:#?}");
    let compared: Vec<_> = checked.into_iter().flatten().collect();
    assert!(compared.len() > 60, "only {}", compared.len());
    let steps = |n: usize| compared.iter().map(|both| both[n].0).sum::<u64>();
    assert!(
        steps(1) * 100 < steps(0) * 98,
        "{} of {}",
        steps(1),
        steps(0)
    );
}
