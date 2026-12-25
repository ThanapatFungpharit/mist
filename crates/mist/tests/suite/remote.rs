//! Processor communication: exposed variables, remote processors (MINDUSTRY.md
//! W6, W7), functions run on helper processors (CALLS.md C7) and their placement
//! under `#[parallel(…)]` (C8, GRAMMAR.md D17).

use mist::calls::remote::{Remote, call_remotely, helper, offloadable};
use mist::calls::{plan_calls, prepare_calls};
use mist::codegen::{LIMIT, Output};
use mist::intern::Name;
use mist::ir::Program;
use mist::processors::Kind;
use mist::storage::{self, select_storage};
use mist::syntax::{parse, printer};
use mist::{Options, compile};
use mist_vm::{Emulator, Ending, Outcome, emulator};

use crate::codegen::{DEFAULT, expected, generate};
use crate::examples::{linked, with_helpers};
use crate::{assert_each, assert_has, assert_rejected, errors, optimized};

const LOGIC2: &str = "#[parallel(logic = 2)]\n";
pub const LOGIC4: &str = "#[parallel(logic = 4)]\n";

#[track_caller]
fn compiled(source: &str) -> Output {
    compile(source, &Options::default()).unwrap_or_else(|e| panic!("{source}: {e}"))
}

fn lines(source: &str) -> Vec<String> {
    compiled(source).text.lines().map(str::to_owned).collect()
}

/// The ticks one processor of that kind takes to run the program.
fn ticks(source: &str, kind: Kind) -> u64 {
    let mut output = compiled(source);
    output.processor = Some(kind);
    linked(&output, &[]).0.ticks
}

/// Runs the program with its helpers, which must print what one processor does.
#[track_caller]
fn right(source: &str, output: &Output) -> (u64, Outcome) {
    let (main, outcome) = with_helpers(output);
    assert_eq!(outcome.printed.concat(), expected(source).concat());
    (main.ticks, outcome)
}

// Syntax and checking (W6, W7).

#[test]
fn exposed_and_remotes_parse() {
    let source = "expose job: number; remote w = processor2 { job: number, done: bool, }";
    let printed = "(expose job number)\n(remote w processor2 (job number) (done bool))";
    assert_eq!(printer::program(&parse(source).unwrap()), printed);
    let source = "#[parallel(micro = 1, hyper = 2)]\nprint(1);";
    let printed = "(#parallel (micro 1) (hyper 2))\n(expr (call print 1))";
    assert_eq!(printer::program(&parse(source).unwrap()), printed);
    let cases = [
        (
            "remote w = worker { x: number }",
            "isn't a linked block name",
        ),
        (
            "print(1);\n#[parallel(logic = 2)]",
            "must come at the top of the file",
        ),
    ];
    assert_rejected(&cases, parse);
}

#[test]
fn shared_variables_check() {
    let sources = [
        // Visible in functions.
        "expose job: number;
         remote w = processor2 { job: number, done: bool, name: str }
         func f() -> number { job += 1; job + w.job }
         w.done = true; w.job += 2; w.name = \"x\"; print(f());",
        // Only content names are keyed arrays' variables (W6).
        "expose e: number; expose time: number; e = 2; print(e + @e); print(time);",
    ];
    assert_each(&sources, |source| errors(source).is_empty());
}

#[test]
fn shared_variables_take_scalars_and_safe_names() {
    let found = errors(
        "enum E { A }
         struct P { x: number }
         expose a: Array<number, 2>;
         expose e: E;
         expose p: P;
         expose _x: number;
         expose x1: number;
         expose copper: number;
         expose ok: number;
         expose ok: bool;
         remote w = processor2 { n: number, n: number }",
    );
    let expected = [
        "an Array<number, 2> can't be shared between processors: it must be one MLOG variable",
        "an E can't be shared between processors: a 'match' on a variant number another \
         processor wrote could jump anywhere",
        "a P can't be shared between processors: it must be one MLOG variable",
        "exposed variable '_x' starts with '_', as the compiler's own variables do",
        "exposed variable 'x1' ends with a digit, as linked blocks' names do",
        "exposed variable 'copper' is named like '@copper', a name keyed arrays use for \
         their elements",
        "'ok' is already declared",
        "variable 'n' is declared twice for remote processor 'w'",
    ];
    assert_eq!(found, expected);
}

#[test]
fn shared_variables_cannot_be_borrowed() {
    let found = errors(
        "expose job: number;
         remote w = processor2 { a: number }
         func g(x: &mut number) {}
         func h(x: &number) {}
         g(&mut job);
         h(&w.a);
         print(w.b);
         let w = 3;
         print(w);",
    );
    let expected = [
        "cannot borrow exposed variable 'job': another processor may change it; copy it \
         into a 'let' first",
        "cannot borrow remote variable 'w.a': another processor may change it; copy it \
         into a 'let' first",
        "remote processor 'w' declares no variable 'b'",
    ];
    assert_eq!(found, expected);
    let link = "link w = processor2; print(w.a);";
    assert_eq!(errors(link), ["a Building has no fields"]);
}

#[test]
fn the_attribute_is_checked() {
    let range = "'logic' must be a whole number of processors, at most 32";
    for (attribute, message) in [
        (
            "#[serial(logic = 1)]",
            "unknown attribute 'serial'; use 'parallel' or 'world'",
        ),
        (
            "#[parallel(logic = 1)] #[parallel(logic = 1)]",
            "attribute 'parallel' is given twice",
        ),
        (
            "#[parallel(fast = 1)]",
            "'parallel' takes 'micro', 'logic' and 'hyper', not 'fast'",
        ),
        (
            "#[parallel(logic = 1, logic = 2)]",
            "'logic' is given twice",
        ),
        ("#[parallel(logic = 1.5)]", range),
        ("#[parallel(logic = 33)]", range),
        (
            "#[parallel(logic = 0)]",
            "'parallel' needs at least one processor",
        ),
    ] {
        assert_eq!(errors(&format!("{attribute}\nprint(1);")), [message]);
    }
}

// Shared variables in MLOG.

#[test]
fn an_exposed_variable_is_written_and_read_by_its_name() {
    let source = "expose job: number; expose ready: bool; job += 1; \
         let x = job; print(x); print(x + 1); print(ready);";
    let expected = [
        "op add job job 1",
        "set _v0 job",
        "print _v0",
        "op add _v0 _v0 1",
        "print _v0",
        "op notEqual _v0 ready 0",
        "print _v0",
    ];
    assert_eq!(lines(source), expected);
    // Another processor may write `job` between the two reads.
    let twice = lines("expose job: number; print(job); print(job);");
    assert_eq!(twice, ["print job", "print job"]);
}

#[test]
fn exposed_variables_keep_their_values_from_run_to_run() {
    let output = compiled("expose n: number; n += 1; print(n);");
    let options = emulator::Options {
        restarts_at_zero: output.restarts_at_zero,
        ..emulator::Options::default()
    };
    let mut emulator = Emulator::new(&output.text, options).unwrap();
    assert_eq!(emulator.run(1_000, 3).unwrap().printed, ["1", "2", "3"]);
}

#[test]
fn a_remote_variable_is_read_and_written_by_name() {
    let source = "remote w = processor2 { input: number, busy: bool, name: str } \
         w.input = 5; if not w.busy then { w.name = \"hi\"; } print(w.input);";
    let expected = [
        "write 5 processor2 \"input\"",
        "read _v0 processor2 \"busy\"",
        "jump 4 notEqual _v0 0",
        "write \"hi\" processor2 \"name\"",
        "read _v0 processor2 \"input\"",
        "print _v0",
    ];
    assert_eq!(lines(source), expected);
}

#[test]
fn two_programs_talk_through_a_processors_variables() {
    let worker = compiled("expose job: number; expose done: number; done = job * 2;");
    let boss = compiled(
        "remote w = processor2 { job: number, done: number } \
         w.job = 21; repeat {} until w.done == 42; print(w.done);",
    );
    let (_, got) = linked(&boss, &[("processor2".into(), &worker, Kind::Micro)]);
    assert_eq!(
        (got.printed.concat().as_str(), got.ending),
        ("42", Ending::End)
    );
}

// Helper processors (C7).

/// `count` functions of `length` steps each, called in turn on `seed`, read once:
/// every argument is known at the start.
pub fn chain(count: usize, length: usize) -> String {
    let function = |k| {
        let steps = (0..length).map(|j| format!("a = (a * {} + {k}) % 1009; ", 3 + j));
        let steps: String = steps.collect();
        format!("func f{k}(x: number) -> number {{ let mut a = x; {steps}a }}\n")
    };
    let functions: String = (0..count).map(function).collect();
    let calls: String = (0..count)
        .map(|k| format!("print(f{k}(s + {k})); "))
        .collect();
    format!("expose seed: number;\n{functions}let s = seed; {calls}")
}

/// Strings, bools, enums, `&mut` and recursion all cross.
#[test]
fn every_kind_of_function_runs_on_a_helper() {
    let source = r#"
        expose seed: number;
        enum Mode { Low, High }
        func mix(x: number, k: number) -> number {
            let mut a = x;
            for i in 0..6 do { a = (a * 7 + k + i) % 101; }
            a
        }
        func label(high: bool) -> str { if high then { "high" } else { "low" } }
        func mode(x: number) -> Mode { if x > 50 then { Mode::High } else { Mode::Low } }
        func bump(v: &mut number, by: number) -> bool { *v = *v + by; *v > 10 }
        func fact(n: number) -> number { if n <= 1 then { 1 } else { n * fact(n - 1) } }
        let s = seed;
        let a = mix(s, 3);
        print(a);
        print(label(a > 40));
        print(match mode(a) { Mode::High => "H", Mode::Low => "L" });
        let mut c = a;
        let over = bump(&mut c, 7);
        print(c);
        print(over);
        print(fact(s + 5));
        print(mix(c, 1));"#;
    let finished = |mut program: Program| {
        prepare_calls(&mut program, false, 0);
        select_storage(&mut program, &storage::Options::default()).unwrap();
        plan_calls(&mut program, None).unwrap();
        generate(&program, DEFAULT)
    };
    let base = optimized(source);
    let moved = offloadable(&base);
    assert_eq!(moved.len(), 5, "{moved:?}");
    let remote = |(k, name): (usize, &Name)| {
        let processor = "processor1".into();
        (
            *name,
            Remote {
                processor,
                number: k + 1,
            },
        )
    };
    let mut main = base.clone();
    call_remotely(&mut main, &moved.iter().enumerate().map(remote).collect());
    let (main, helper) = (finished(main), finished(helper(base, &moved)));
    let (_, got) = linked(&main, &[("processor1".into(), &helper, Kind::Micro)]);
    assert_eq!(got.ending, Ending::End);
    assert_eq!(got.printed.concat(), "77highH84112018");
    assert_eq!(expected(source).concat(), "77highH84112018");
}

// Placement (C8).

#[test]
fn functions_move_to_helpers_when_the_program_does_not_fit() {
    let source = chain(12, 45);
    assert!(compile(&source, &Options::default()).is_err());
    let output = compiled(&format!("{LOGIC4}{source}"));
    assert!(output.lines <= LIMIT && !output.helpers.is_empty());
    assert!(output.helpers.iter().all(|(_, own)| own.lines <= LIMIT));
    assert_eq!(right(&source, &output).1.ending, Ending::End);
}

#[test]
fn without_a_function_to_move_the_error_says_so() {
    let prints: String = (1..600).map(|k| format!("print(x * {k}); ")).collect();
    let source = format!("expose n: number; func f(x: number) {{ {prints} }} f(n);");
    let error = compile(&format!("{LOGIC2}{source}"), &Options::default())
        .err()
        .unwrap();
    assert_has(&error.to_string(), &["no function could move"]);
}

/// One helper given several functions runs a call only once the result of the one
/// before is read.
#[test]
fn calls_to_the_same_helper_run_in_turn() {
    let source = format!("{LOGIC4}{}", chain(12, 45));
    let output = compiled(&source);
    assert!(output.helpers.len() < 9);
    let mut is_busy = rustc_hash::FxHashSet::default();
    for line in output.text.lines() {
        match line.split(' ').collect::<Vec<_>>()[..] {
            ["write", _, helper, "\"mistcall\""] => {
                assert!(is_busy.insert(helper), "{line} in\n{}", output.text);
            }
            ["read", _, helper, "\"mistr0\""] => {
                is_busy.remove(helper);
            }
            _ => {}
        }
    }
    let printed = with_helpers(&output).1.printed.concat();
    assert_eq!(printed, "0324648972287611935250574898213537");
}

/// The program fits, yet with three idle processors two of three long functions
/// move, and all three run at once.
#[test]
fn calls_to_different_helpers_run_at_once() {
    let source = chain(3, 30);
    let output = compiled(&format!("{LOGIC4}{source}"));
    assert_eq!(output.helpers.len(), 2);
    let places = |is_it: &dyn Fn(&str) -> bool| -> Vec<usize> {
        let lines = output.text.lines().enumerate();
        lines.filter(|(_, x)| is_it(x)).map(|(n, _)| n).collect()
    };
    let starts = places(&|x| x.starts_with("write 1 "));
    let waits = places(&|x| x.starts_with("read") && x.ends_with("\"mistcall\""));
    // Both helpers start before the program waits for either, and the program runs
    // the third function meanwhile.
    assert_eq!(starts.len(), 2);
    assert!(starts.iter().max() < waits.iter().min(), "{}", output.text);
    let (together, _) = right(&source, &output);
    assert!(together * 2 < ticks(&source, Kind::Logic));
    // The estimate ranks placements; it is close to the emulated ticks.
    let estimate = output.ticks;
    assert!((estimate - together as f64).abs() <= 0.1 * together as f64);
}

/// A call costs its protocol and the wait loop's ticks; a function shorter than
/// that runs faster in place.
#[test]
fn a_short_function_stays_where_calling_it_costs_more() {
    let source = "expose seed: number;\nfunc f(x: number) -> number { x * 3 + 1 }\n\
         let s = seed; print(f(s)); print(f(s + 1));";
    let output = compiled(&format!("{LOGIC4}{source}"));
    assert!(output.helpers.is_empty());
    assert_eq!(output.text, compiled(source).text);
}

#[test]
fn one_processor_compiles_as_without_the_attribute() {
    let source = chain(2, 30);
    for kind in ["micro", "logic", "hyper"] {
        let output = compiled(&format!("#[parallel({kind} = 1)]\n{source}"));
        assert_eq!(output.text, compiled(&source).text);
        assert!(output.helpers.is_empty());
    }
}

/// The program runs on the fastest kind given; micro helpers at 2 instructions a
/// tick only slow a hyper processor at 25 down.
#[test]
fn a_faster_main_processor_keeps_the_work() {
    let output = compiled(&format!(
        "#[parallel(hyper = 1, micro = 2)]\n{}",
        chain(3, 30)
    ));
    assert_eq!(output.processor, Some(Kind::Hyper));
    assert!(output.helpers.is_empty());
}

/// A hyper processor with logic helpers, a third as fast: of six long functions, it
/// hands each helper one while it runs the other three.
#[test]
fn helpers_of_each_kind_are_timed_at_their_speed() {
    let source = chain(6, 45);
    let output = compiled(&format!("#[parallel(hyper = 1, logic = 3)]\n{source}"));
    assert_eq!(output.processor, Some(Kind::Hyper));
    let kinds: Vec<Kind> = output.helpers.iter().map(|(h, _)| h.kind).collect();
    assert_eq!(kinds, [Kind::Logic; 3]);
    let (together, _) = right(&source, &output);
    let alone = ticks(&source, Kind::Hyper);
    assert!((together as f64) < alone as f64 * 0.7, "{together} {alone}");
}

#[test]
fn helpers_are_named_after_the_programs_own_links() {
    let source = chain(3, 30).replace("let s = seed;", "let s = seed; other.write(1, 0);");
    let output = compiled(&format!("{LOGIC4}link other = processor1;\n{source}"));
    let names: Vec<&str> = output
        .helpers
        .iter()
        .map(|(h, _)| h.name.as_str())
        .collect();
    assert_eq!(names, ["processor2", "processor3"]);
}

/// A function that may stop (an index it can't prove, DOCS §6.3) stops its helper,
/// which says so in its call variable; the program, waiting, stops too instead of
/// waiting forever. What `work`, which can't stop, prints meanwhile is as on one
/// processor.
#[test]
fn a_helper_that_stops_stops_the_program() {
    let functions = "expose seed: number;
        func pick(i: number) -> number {
            let a = [3, 5, 7, 9]; let mut t = 1;
            for j in 0..40 do { t = (t * 7 + a[(t + j) % 4]) % 101; } t + a[i]
        }
        func work(x: number) -> number {
            let mut t = x; for j in 0..40 do { t = (t * 13 + j) % 1009; } t
        }\n";
    for (calls, ending) in [
        ("print(pick(s + 9)); print(work(s));", Ending::Stop),
        ("print(pick(s + 2)); print(work(s));", Ending::End),
        // The helper may start first and stop while the program runs `work`.
        ("print(work(s)); print(pick(s + 9));", Ending::Stop),
    ] {
        let source = format!("{functions}let s = seed; {calls}");
        let output = compiled(&format!("{LOGIC2}{source}"));
        // Which function is worth moving depends on their order.
        if calls.starts_with("print(pick") {
            assert_has(&output.helpers[0].1.text, &["set mistcall -1"]);
            let is_test = |x: &str| x.starts_with("jump") && x.contains("lessThan");
            assert!(output.text.lines().any(is_test), "{}", output.text);
        }
        assert_eq!(right(&source, &output).1.ending, ending, "{calls}");
    }
}

#[test]
fn a_helper_cannot_be_a_memory_block() {
    let options = Options {
        memory: vec!["processor1".into()],
        ..Options::default()
    };
    let source = format!("{LOGIC2}{}", chain(2, 30));
    let error = compile(&source, &options).err().unwrap();
    assert_has(&error.to_string(), &["can't also be a memory block"]);
}

/// What a closure uses goes to the helper and back like any argument by reference
/// (SEMANTICS.md S32).
#[test]
fn closures_run_on_helpers() {
    let source = "expose seed: number;
        func work(n: number, f: func(number) -> number) -> number {
            let mut t = 0;
            for i in 0..n do { t += f(i) * sqrt(i + 1) + sin(i) * cos(i); }
            t
        }
        let k = seed; let mut calls = 0;
        let a = work(40 + k, |x| x + k + 1);
        let b = work(50 + k, |x| { calls += 1; x * 2 });
        print(floor(a), \" \", floor(b), \" \", calls);";
    let output = compiled(&format!("{LOGIC4}{source}"));
    assert!(!output.helpers.is_empty());
    let (_, outcome) = right(source, &output);
    assert!(outcome.printed.concat().ends_with(" 50"));
}
