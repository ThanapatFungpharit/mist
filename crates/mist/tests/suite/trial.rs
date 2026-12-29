//! Trial runs: what branches do on stand-ins for what the compiler can't know
//! (CODEGEN.md G11).

use mist::analysis::frequency::Frequencies;
use mist::intern::Name;
use mist::ir::{Const, Instr, Operand, Program, Terminator};
use mist::numbers::Number;
use mist::{Options, compile_program};
use mist_vm::Ending;
use mist_vm::interpreter::{self, profile};

use crate::codegen::emulated;

/// What `@links` is in the trial runs.
const COUNTS: [f64; 3] = [5.0, 10.0, 20.0];

fn compiled(source: &str, blocks: &[&str]) -> Program {
    let options = Options {
        memory: blocks.iter().map(|b| Name::new(*b)).collect(),
        ..Options::default()
    };
    let compiled = compile_program(source, &options);
    compiled.unwrap_or_else(|e| panic!("{source}: {e}")).program
}

/// How often the branches of the entry function went each way in the trial runs, for those
/// that were counted, in order.
fn counted(source: &str) -> Vec<[u32; 2]> {
    let program = compiled(source, &[]);
    let tried = program.main.tried.iter().filter(|x| !x.is_vague);
    let ways = tried.map(|x| x.ways).filter(|x| *x != [0, 0]);
    ways.collect()
}

/// How often the block of the entry function that runs most does, by the estimate.
fn most(source: &str) -> f64 {
    let program = compiled(source, &[]);
    let runs = &Frequencies::new(&program).blocks[0].runs;
    runs.iter().copied().fold(0.0, f64::max)
}

/// Every branch of `source` must be counted as the reference interpreter counts it.
/// Returns how many times one was taken.
#[track_caller]
fn assert_agrees(source: &str, blocks: &[&str]) -> u64 {
    let program = compiled(source, blocks);
    let runs = COUNTS.map(|links| {
        let options = interpreter::Options {
            builtins: [("links".into(), links)].into_iter().collect(),
            ..interpreter::Options::default()
        };
        let (outcome, branches) = profile(&program, &options);
        assert_ne!(outcome.ending, Ending::Timeout, "{source}");
        branches
    });
    let mut all = 0;
    for f in program.each_function() {
        for (b, block) in f.each_block() {
            if matches!(block.terminator, Terminator::Branch { .. }) {
                let tried = f.tried[b.index()];
                assert!(!tried.is_vague, "{} {b:?} in {source}", f.name);
                let found = tried.ways.map(u64::from);
                let ways = runs.iter().filter_map(|run| run.get(&(f.name, b)));
                let wanted = ways.fold([0, 0], |[yes, no], x| [yes + x[0], no + x[1]]);
                assert_eq!(found, wanted, "{} {b:?} in {source}", f.name);
                all += wanted[0] + wanted[1];
            }
        }
    }
    all
}

/// Arrays of each layout, calls that keep values on the stack, text, enums and content:
/// all that a program can work out for itself.
#[test]
fn trial_runs_do_what_the_program_does() {
    let programs = [
        // Variables found by name, and jump tables.
        "let n = @links; let mut a = [0; 30]; \
         for i in 0..30 { a[i] = (i * 17 + n) % 31; } \
         for i in 0..29 { for j in 0..29 - i { if a[j] > a[j + 1] { \
         let t = a[j]; a[j] = a[j + 1]; a[j + 1] = t; } } } print(a[3]);",
        // An index that doubles.
        "let n = @links; let mut heap = [0; 40]; let mut i = 1; \
         for k in 0..60 { i = 2 * i + k % 2; if i >= 40 { i = 1; } heap[i] += n; \
         if heap[i] > 30 { heap[i] -= 25; } } print(heap[1]);",
        // Bools, which may be packed, and whole arrays copied.
        "let n = @links; let mut a = [false; 60]; let mut b = [[false; 60]; 2]; \
         for i in 0..200 { let k = (i * n + 7) % 60; a[k] = !a[k]; if i % 50 == 0 { b[i / 50 % 2] = copy(&a); } } \
         let mut c = 0; for i in 0..60 { if b[1][i] { c += 1; } if a[i] != b[0][i] { c += 100; } } print(c);",
        // Values and an array kept over calls that come back.
        "func walk(n: number, x: number) -> number { let mut own = [x, n, x + n]; \
         if n <= 0 { return x; } let left = walk(n - 1, x + 1); own[n % 3] += left; \
         let right = walk(n - 2, x * 2 % 7); if own[0] > own[1] { left + right } else { own[2] + right } } \
         print(walk(floor(@links / 2), 3));",
        // Enums, constant text, a match and `rand`-free arithmetic.
        "enum Mode { Idle, Run, Stop } const NEXT = [Mode::Run, Mode::Stop, Mode::Run, Mode::Idle, Mode::Stop]; \
         let n = @links; let mut m = Mode::Idle; let mut s = 0; \
         for i in 0..60 { match m { Mode::Idle => { s += 1; } Mode::Run => { s += n; } \
         Mode::Stop => { if s > 40 { s -= 30; } } } m = NEXT[(i * n + s) % 5]; } print(s);",
    ];
    for source in programs {
        let taken = assert_agrees(source, &[]);
        assert!(taken > 20, "{taken} in {source}");
        assert_agrees(source, &["bank1"]);
        // Arrays over several memory blocks.
        assert_agrees(source, &["cell1", "cell2", "cell3"]);
    }
}

/// What only the world knows is neither counted nor takes the program to an end: the
/// index is unknown, the laps aren't.
#[test]
fn the_unknown_is_not_counted() {
    let source = "let mut counts = [0; 6]; let start = floor(@tick % 6); \
                  for k in 0..700 { counts[(k * 7 + start) % 6] += k; } \
                  for i in 0..6 { print(counts[i]); }";
    assert!(counted("if @tick > 5 { print(1); } else { print(@time); }").is_empty());
    // The laps may be counted by tests in several copies of the body, all in all once each.
    let laps = most(source);
    assert!(laps < 702.0, "{laps}");
    let program = compiled(source, &[]);
    let is_ended = program.main.tried.iter().any(|x| x.ways.contains(&3));
    assert!(is_ended, "{:?}", program.main.tried);
}

/// The estimate gives a way that stops the program no weight, so a run doesn't take it
/// either: it would end long before the loop does.
#[test]
fn a_test_on_the_unknown_stops_no_run() {
    for test in ["@time < k", "@time >= k"] {
        let source = format!("for k in 0..3000 {{ if {test} {{ stop(); }} print(k); }}");
        let ended = counted(&source);
        let ends: u32 = ended.iter().map(|[yes, no]| yes.min(no)).sum();
        assert_eq!(ends, 3, "{ended:?} in {source}");
    }
}

/// How often the tests of the entry function against 4.5 were counted.
fn compared(source: &str, blocks: &[&str]) -> u32 {
    let program = compiled(source, blocks);
    let limit = Const::Number(Number::Float(4.5));
    let is_limit = |x: &Operand| *x == Operand::Const(limit);
    let mut found = Vec::new();
    for (b, block) in program.main.each_block() {
        if let Terminator::Branch { left, right, .. } = &block.terminator
            && (is_limit(left) || is_limit(right))
        {
            let tried = program.main.tried[b.index()];
            let [yes, no] = tried.ways;
            found.push(if tried.is_vague { 0 } else { yes + no });
        }
    }
    assert!(!found.is_empty(), "no test in {source}");
    found.iter().sum()
}

/// What only depends on the way that an unknown test went is unknown as well.
#[test]
fn what_follows_from_the_unknown_is_unknown() {
    // Each with something in the place of `T`: a number that the run knows, or not.
    let programs = [
        // Set on one of the ways.
        "let t = T; let n = @links; let mut m = n / 7; if t % 11 > 5 { m = n / 3; } \
         if m > 4.5 { print(m); } else { print(n); }",
        // Set by a loop that ends after some laps.
        "let t = T; let mut i = 0; while i * i < t { i += 1.5; } \
         if i > 4.5 { print(i); } else { print(t); }",
        // Written on one of the ways.
        "let t = T; let n = @links; let mut a = [n; 9]; \
         if t % 11 > 5 { a[n % 7] = 1; } if a[n % 7] > 4.5 { print(n); } else { print(a[n % 5]); }",
        // Written to an element, or to a number of a memory block, but which?
        "let t = T; let n = @links; let mut a = [n; 9]; a[floor(t) % 9] = 1; \
         if a[n % 7] > 4.5 { print(n); } else { print(a[n % 5]); }",
        "link bank = bank1; let t = T; let n = @links; bank.write(n, n); bank.write(floor(t) % 9, 1); \
         if bank.read(n) > 4.5 { print(n); } else { print(1); }",
        // The result of a function.
        "func f(t: number, n: number) -> number { let mut s = n; for i in 0..n { s = (s * 7 + i) % 31; \
         if s > t { return s; } } s * 2 } let t = T; let n = @links; let x = f(t, n) + f(n, t); \
         if x > 4.5 { print(x); } else { print(n); }",
    ];
    for source in programs {
        // Arrays in variables, and in a memory block.
        for blocks in [&[][..], &["cell1"]] {
            assert_eq!(
                compared(&source.replace('T', "@time"), blocks),
                0,
                "{source}"
            );
            assert_eq!(
                compared(&source.replace('T', "@links * 3"), blocks),
                3,
                "{source}"
            );
        }
    }
}

/// The runs know the first lap only, on which the inner loop does nothing. That says
/// little of the others.
#[test]
fn a_first_lap_is_not_every_lap() {
    let source = "let t = floor(@time); let mut row = 0; let mut s = 0; \
                  while row >= 0 { for r in 0..row { s += r * t % 7; print(s); } \
                  if (s + t) % 5 > 1 { row += 1; } else { row -= 1; } } print(s);";
    let program = compiled(source, &[]);
    let mut bare = program.clone();
    bare.each_function_mut().for_each(|f| f.tried.clear());
    let [with, without] = [&program, &bare].map(|program| {
        let runs = &Frequencies::new(program).blocks[0].runs;
        let is_print = |i: &Instr| matches!(i, Instr::Mindustry { name, .. } if *name == "print");
        let inner = (program.main.each_block()).filter(|(_, x)| x.instrs.iter().any(is_print));
        inner.map(|(b, _)| runs[b.index()]).fold(0.0, f64::max)
    });
    assert!(
        with > without / 2.0,
        "{with}, and {without} by the guess alone"
    );
}

/// How often the inner test runs, and on which laps, was made up.
#[test]
fn a_test_on_a_made_up_way_keeps_the_guess() {
    let source = "let t = T; let n = @links; let mut s = 0; for i in 0..3000 { \
                  s = (s * 5 + t) % 7; if s > 2 { if i * n % 9 > 4.5 { print(i); } else { print(n); } } }";
    assert_eq!(compared(&source.replace('T', "@time"), &[]), 0);
    assert!(compared(&source.replace('T', "@links * 3"), &[]) > 1000);
}

/// Whichever way the unknown test goes, the lap counter grows by one.
#[test]
fn the_same_step_on_each_way_is_known() {
    let source = "let mut i = 0; let mut s = 0; while i < 3000 { \
                  if @time > s { print(s); s += 2; i += 1; continue; } s -= 1; print(i); i += 1; }";
    let ends: u32 = counted(source).iter().map(|[yes, no]| yes.min(no)).sum();
    assert_eq!(ends, 3, "{:?}", counted(source));
}

/// Of ten numbers that only the game knows, the greatest and the least, again and again.
/// The runs can't tell which those are, and took what they made up for a fact: the program
/// chosen ran 3,215 instructions.
#[test]
fn made_up_choices_are_no_evidence() {
    let source = "let mut a = [0; 10]; for k in 0..10 { a[k] = (k * 37 + @time) % 23; } \
                  let mut t = 0; while t < 40 { let mut most = 0; let mut least = 0; \
                  for k in 1..10 { if a[k] > a[most] { most = k; } if a[k] < a[least] { least = k; } } \
                  a[most] -= 2; a[least] += 1; t += 1; } \
                  for k in 0..10 { print(a[k]); print(\" \"); }";
    let made = compile_program(source, &Options::default()).unwrap();
    let steps: u64 = emulated(&made.program, made.output, 1).counts.iter().sum();
    assert!(steps < 2_800, "{steps}");
}

/// The estimate knows what an array holds: the guess has no idea, and takes half.
#[test]
fn a_test_on_elements_is_counted() {
    let source = "let n = @links; let mut a = [0; 50]; \
                  for i in 0..50 { a[i] = i * n % 50; } let mut s = 0; \
                  for i in 0..50 { if a[i] > 1000 { s += a[i] * n; a[i] = s; print(s); } } print(s);";
    let program = compiled(source, &[]);
    let f = &program.main;
    let runs = Frequencies::new(&program);
    let rare = f.each_block().filter(|(_, block)| {
        let mut instrs = block.instrs.iter();
        instrs.any(|i| matches!(i, Instr::Mindustry { name, .. } if *name == "print"))
    });
    // The first prints are in the loop.
    let (b, _) = rare.into_iter().next().unwrap();
    let often = runs.blocks[0].runs[b.index()];
    assert!(often < 1.5, "{often}");
}

/// How often the program prints, by the estimate.
fn prints(source: &str) -> f64 {
    let program = compiled(source, &[]);
    let runs = &Frequencies::new(&program).blocks[0].runs;
    let is_print = |i: &&Instr| matches!(i, Instr::Mindustry { name, .. } if *name == "print");
    let blocks = program.main.each_block();
    let often = blocks.map(|(b, block)| {
        let prints = block.instrs.iter().filter(is_print).count();
        runs[b.index()] * prints as f64
    });
    often.sum()
}

/// A run that ends inside a loop doesn't know how long that goes on: the guess does.
#[test]
fn a_loop_too_long_for_a_run_still_ends() {
    let source = "let n = @links; let mut s = 0; for i in 0..1000 { \
                  for j in 0..150 { s = (s * 5 + n * j) % 1009; } print(s); }";
    let often = prints(source);
    assert!((990.0..1010.0).contains(&often), "{often}");
    let source = "let n = @links; let mut s = 0; \
                  for i in 0..1000000 { s = (s * 5 + n) % 1009; } print(s);";
    assert!(most(source) < 10_001.0);
}

/// With 20 links the program stops in the loop, at the end of its array: its laps aren't
/// counted, and those with 5 and 10 are.
#[test]
fn a_loop_that_the_program_stops_in_is_left_out() {
    // Too long to be repeated in the body.
    let body = "s = (s * 3 + i) % 1009; print(s);".repeat(60);
    let source = format!(
        "let n = @links; let mut a = [0; 12]; let mut s = 0; \
         for i in 0..n {{ {body} a[i] = s; }} print(a[n - 1]);"
    );
    for blocks in [&[][..], &["cell1"]] {
        let program = compiled(&source, blocks);
        let mut tried = program.main.tried.iter();
        // 5 laps and 10, and the end of each.
        let is_left_out = tried.any(|x| x.ways == [15, 2] || x.ways == [2, 15]);
        assert!(is_left_out, "{:?}", program.main.tried);
    }
}

/// Programs that end a run early, or that never end, are compiled like any other.
#[test]
fn a_run_may_end_anywhere() {
    for source in [
        "func f(n: number) -> number { if n < 0 { 0 } else { f(n + 1) + n } } print(f(@links));",
        "let mut n = @links; while true { n = n * 2 % 1000003; if n == 5 { print(n); } }",
        "let n = @links; let mut a = [0; 4]; a[n] = 1; print(a[0]);",
        "if @links > 0 { stop(); } print(1);",
    ] {
        compiled(source, &["bank1"]);
    }
}

#[test]
fn rand_is_the_same_on_every_compilation() {
    let source = "let mut hits = 0; for i in 0..500 { let x = rand(1); let y = rand(1); \
                  if x * x + y * y < 1 { hits += 1; print(hits); } } print(hits);";
    let first = counted(source);
    assert_eq!(first, counted(source));
    // About pi / 4 of them.
    let is_hit = |x: &[u32; 2]| {
        let [yes, no] = x.map(f64::from);
        (0.7..0.87).contains(&(yes.max(no) / (yes + no))) && yes + no > 80.0
    };
    assert!(first.iter().any(is_hit), "{first:?}");
}
