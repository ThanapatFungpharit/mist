//! Processor communication: exposed variables, remote processors (MINDUSTRY.md
//! W6, W7), functions run on helper processors (CALLS.md C7) and their placement
//! by a `processors` declaration (C8, GRAMMAR.md D30).

use mist::calls::placement::{Assignment, Estimator};
use mist::calls::remote::{Remote, acting, call_remotely, helper, offloadable};
use mist::calls::{plan_calls, prepare_calls};
use mist::codegen::{LIMIT, Output};
use mist::intern::Name;
use mist::ir::Program;
use mist::processors::{Helper, Kind};
use mist::storage::{self, select_storage};
use mist::syntax::{parse, printer};
use mist::{Options, compile};
use mist_vm::{Emulator, Ending, Outcome, emulator};

use crate::codegen::{DEFAULT, expected, generate};
use crate::examples::{linked, with_helpers};
use crate::{assert_each, assert_has, assert_rejected, errors, optimized};

const LOGIC2: &str = "processors { logic: 2 }\n";
pub const LOGIC4: &str = "processors { logic: 4 }\n";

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
    let cases = [(
        "remote w = worker { x: number }",
        "isn't a linked block name",
    )];
    assert_rejected(&cases, parse);
}

#[test]
fn a_processors_declaration_parses() {
    let source = "processors { main: hyper, processor1: logic, } print(1);";
    let printed = "(processors (main hyper) (processor1 logic))\n(expr (call print 1))";
    assert_eq!(printer::program(&parse(source).unwrap()), printed);
    let count = parse("print(1); processors { logic: 4 }").unwrap();
    assert!(printer::program(&count).ends_with("(processors (logic 4))"));
    let cases = [
        (
            "processors { main }",
            "expected ':' after the processor's name, found '}'",
        ),
        (
            "processors { main: \"logic\" }",
            "expected a kind such as 'logic', or a number of processors, found",
        ),
        (
            "export processors { logic: 2 }",
            "expected 'func', 'struct', 'enum', 'const', 'type' or 'trait' after 'export'",
        ),
    ];
    assert_rejected(&cases, parse);
    // A name anywhere else (GRAMMAR.md D46).
    assert!(parse("let processors = 1; print(processors);").is_ok());
}

/// `#[…]` is kept for attributes of the declaration after it, of which there are none
/// yet. The two there were say what to write now.
#[test]
fn attributes_give_the_declaration_to_write() {
    let declared = "processors are a declaration, not an attribute:\n  processors";
    for (source, message) in [
        (
            "#[parallel(logic = 4)] print(1);",
            format!("{declared} {{ logic: 4 }}"),
        ),
        // A kind that had none doesn't make it mixed.
        (
            "#[parallel(micro = 0, logic = 2)]",
            format!("{declared} {{ logic: 2 }}"),
        ),
        // Helpers were numbered after the processors that the program links.
        (
            "#[parallel(logic = 2, hyper = 1)] link a = processor1;",
            format!("{declared} {{ main: hyper, processor2: logic, processor3: logic }}"),
        ),
        // One that was wrong gets an example.
        (
            "#[parallel(fast = 1)]",
            format!("{declared} {{ logic: 4 }}"),
        ),
        (
            "#[parallel(logic = 4000000000)]",
            format!("{declared} {{ logic: 4 }}"),
        ),
        (
            "print(1); #[world]",
            format!("{declared} {{ main: world }}"),
        ),
        (
            "#[inline] func f() { }",
            "unknown attribute 'inline': Mist has none yet".to_owned(),
        ),
        ("#[]", "expected an attribute's name, found ']'".to_owned()),
        (
            "#[derive(Copy, Clone)] struct P { x: number }",
            "unknown attribute 'derive': Mist has none yet".to_owned(),
        ),
    ] {
        let error = parse(source).unwrap_err();
        assert_eq!((error.message, error.rule), (message, "D17"), "{source}");
    }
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
        "expose e: number; expose time: number; e = 2; print(e); print(time + @time);",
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
fn the_processors_are_checked() {
    let range = "'logic' must be a whole number of processors, from 1 to 32";
    let mixed = "name each processor when their kinds differ:\n  \
                 processors { main: hyper, processor1: logic, processor2: logic }";
    let unnamed = "isn't a processor; name 'main', or a linked block such as 'processor1'";
    let no_helpers = "a world processor has no helpers";
    for (entries, message) in [
        (
            "",
            "name the main processor, as in 'processors { main: logic }'",
        ),
        (
            "main: hyper, logic: 2",
            "give the kind of each block, as in 'main: hyper', or one count, as in 'logic: 4', \
             not both",
        ),
        (
            "fast: 2",
            "'fast' isn't a kind of processor; use 'micro', 'logic' or 'hyper'",
        ),
        (
            "main: fast",
            "'fast' isn't a kind of processor; use 'micro', 'logic', 'hyper' or 'world'",
        ),
        ("logic: 0", range),
        ("logic: 1.5", range),
        ("logic: 33", range),
        ("logic: 1, logic: 2", "'logic' is given twice"),
        ("main: logic, main: micro", "'main' is given twice"),
        ("logic: 2, hyper: 1", mixed),
        ("main: logic, worker: logic", &format!("'worker' {unnamed}")),
        (
            "main: logic, processor0: logic",
            &format!("'processor0' {unnamed}"),
        ),
        (
            "processor1: logic",
            "'main' is missing: give the kind of the processor that runs the program, as in \
             'main: logic'",
        ),
        (
            "main: logic, processor1: world",
            "a world processor can't be a helper",
        ),
        ("main: world, processor1: logic", no_helpers),
        (
            "world: 1",
            &format!("{no_helpers}: write 'processors {{ main: world }}'"),
        ),
    ] {
        let source = format!("processors {{ {entries} }}\nprint(1);");
        assert_eq!(errors(&source), [message], "{entries}");
    }
    assert_eq!(
        errors("processors { logic: 2 } processors { logic: 2 }"),
        ["the processors are already declared"]
    );
    for other in ["link other = processor1;", "remote other = processor1 { }"] {
        assert_eq!(
            errors(&format!(
                "processors {{ main: logic, processor1: micro }} {other}"
            )),
            ["block 'processor1' is already linked as 'other': a helper is a block of its own"]
        );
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
         w.input = 5; if not w.busy { w.name = \"hi\"; } print(w.input);";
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
            for i in 0..6 { a = (a * 7 + k + i) % 101; }
            a
        }
        func label(high: bool) -> str { if high { "high" } else { "low" } }
        func mode(x: number) -> Mode { if x > 50 { Mode::High } else { Mode::Low } }
        func bump(v: &mut number, by: number) -> bool { *v = *v + by; *v > 10 }
        func fact(n: number) -> number { if n <= 1 { 1 } else { n * fact(n - 1) } }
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

/// The program with `moved` on a helper, whatever the placement would choose: what it
/// did, and the text of both.
fn on_helper(source: &str, moved: &[&str]) -> (Outcome, String, String) {
    let finished = |mut program: Program| {
        let free = mist::calls::movable(&program);
        mist::calls::schedule(&mut program, &free);
        prepare_calls(&mut program, false, 0);
        mist::calls::schedule(&mut program, &rustc_hash::FxHashSet::default());
        select_storage(&mut program, &storage::Options::default()).unwrap();
        plan_calls(&mut program, None).unwrap();
        mist::ir::verify::verify(&program).unwrap();
        generate(&program, DEFAULT)
    };
    let (main, helper) = with_remote_calls(source, moved);
    let (main, helper) = (finished(main), finished(helper));
    let (_, got) = linked(&main, &[("processor1".into(), &helper, Kind::Hyper)]);
    (got, main.text, helper.text)
}

/// The program with calls to `moved` on one helper, and the helper's.
fn with_remote_calls(source: &str, moved: &[&str]) -> (Program, Program) {
    let base = optimized(source);
    let moved: Vec<Name> = moved.iter().map(|name| Name::new(*name)).collect();
    let can_move = [offloadable(&base), acting(&base)].concat();
    assert!(
        moved.iter().all(|name| can_move.contains(name)),
        "{can_move:?}"
    );
    let remotes = moved.iter().enumerate().map(|(k, name)| {
        let processor = "processor1".into();
        let number = k + 1;
        (*name, Remote { processor, number })
    });
    let mut main = base.clone();
    call_remotely(&mut main, &remotes.collect());
    (main, helper(base, &moved))
}

/// A helper binds the unit it is given, and the program's commands before and after
/// the call stay before and after it (C7).
#[test]
fn a_function_that_commands_a_unit_runs_on_a_helper() {
    let source = "expose seed: number;
        func go(other: Unit, u: Unit, x: number) -> number {
            u.move(x, 7);
            u.aim_unit(other, true);
            x * 2
        }
        func around(u: Unit, other: Unit, x: number) -> number {
            u.boost(true);
            go(other, u, x + 1)
        }
        let s = seed;
        ubind @flare as u {
            let other = u.radar(UnitFilter::Enemy, UnitFilter::Any, UnitFilter::Any, Pick::Nearest);
            u.set_flag(1);
            let a = go(other, u, s + 3);
            u.set_flag(2);
            let b = around(u, other, s + 5);
            u.set_flag(3);
            print(a, \" \", b);
        }";
    let (got, main, helper) = on_helper(source, &["go", "around"]);
    assert_eq!(got.ending, Ending::End);
    assert_eq!(got.printed.concat(), "6 12");
    let log = [
        "ucontrol flag <flare> 1",
        "ucontrol move <flare> 3 7",
        "ucontrol targetp <flare> <uradar <flare>> 1",
        "ucontrol flag <flare> 2",
        "ucontrol boost <flare> 1",
        "ucontrol move <flare> 6 7",
        "ucontrol targetp <flare> <uradar <flare>> 1",
        "ucontrol flag <flare> 3",
    ];
    let shown = |line: &String| line.trim_end().replace(" 0 0 0", "").replace(" 0", "");
    assert_eq!(got.log.iter().map(shown).collect::<Vec<_>>(), log);
    assert!(!main.contains("ucontrol move"), "{main}");
    assert!(
        helper.contains("ubind mista") || helper.contains("ubind _"),
        "{helper}"
    );
}

/// A call that acts waits for the calculation that its helper still runs, and nothing
/// of the program's own passes it.
#[test]
fn commands_and_calculations_share_a_helper() {
    let source = "expose seed: number;
        func work(x: number) -> number {
            let mut t = x; for j in 0..40 { t = (t * 13 + j) % 1009; } t
        }
        func go(u: Unit, x: number) -> number { u.move(x, 7); x + 1 }
        let s = seed;
        ubind @flare as u {
            let a = work(s + 1);
            u.set_flag(1);
            let b = go(u, s + 2);
            u.set_flag(2);
            let c = work(s + 3);
            print(a, \" \", b, \" \", c);
        }";
    let (got, ..) = on_helper(source, &["work", "go"]);
    assert_eq!(got.printed.concat(), expected(source).concat());
    let first = |line: &String| line.split(' ').nth(1).unwrap().to_owned();
    assert_eq!(
        got.log.iter().map(first).collect::<Vec<_>>(),
        ["flag", "move", "flag"]
    );
}

/// One that stops, stops the program, after what it did (C7).
#[test]
fn a_command_that_stops_stops_the_program() {
    let source = "expose seed: number;
        func go(u: Unit, i: number) -> number {
            let a = [3, 5, 7, 9];
            u.set_flag(i);
            a[i]
        }
        let s = seed;
        ubind @flare as u { print(go(u, s + 2)); print(go(u, s + 9)); u.set_flag(1); }";
    let (got, ..) = on_helper(source, &["go"]);
    assert_eq!(
        (got.printed.concat().as_str(), got.ending),
        ("7", Ending::Stop)
    );
    assert_eq!(got.log.len(), 2, "{:?}", got.log);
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

/// `count` functions that give their unit `length` commands each.
fn commands(count: usize, length: usize) -> String {
    let function = |k| {
        let steps = (0..length).map(|j| format!("u.move(x + {j}, x * {}); ", j + k + 2));
        let steps: String = steps.collect();
        format!("func f{k}(u: Unit, x: number) -> number {{ {steps}x + {k} }}\n")
    };
    let functions: String = (0..count).map(function).collect();
    format!("expose seed: number;\n{functions}")
}

/// Compiles for two hyper processors and runs both, which must do what one would.
#[track_caller]
fn acts_right(source: &str) -> Output {
    let error = compile(source, &Options::default()).err().unwrap();
    assert_has(&error.to_string(), &["more than the 1000"]);
    let output = compiled(&format!("processors {{ hyper: 2 }}\n{source}"));
    let (_, own) = &output.helpers[0];
    assert!(output.lines <= LIMIT && own.lines <= LIMIT);
    let options = mist_vm::interpreter::Options {
        mlog_print: true,
        ..Default::default()
    };
    let one = mist_vm::interpret(&crate::lowered(source), &options);
    let (_, both) = with_helpers(&output);
    assert_eq!(both.ending, Ending::End);
    assert_eq!(both.printed.concat(), one.printed.concat());
    assert!(both.log.len() > 400 && both.log == one.log);
    output
}

/// Where calculations aren't enough, functions that command a unit move too.
#[test]
fn unit_code_moves_to_a_helper_when_the_program_does_not_fit() {
    let calls: String = (0..8)
        .map(|k| format!("print(f{k}(u, s + {k})); u.set_flag({k}); "))
        .collect();
    let source = format!(
        "{}let s = seed; ubind @flare as u {{ {calls} }}",
        commands(8, 60)
    );
    acts_right(&source);
}

/// A helper has no code to start a function that only its own functions call.
#[test]
fn a_helper_starts_only_what_the_program_calls() {
    let calls: String = (0..5).map(|k| format!("t += f{k}(u, x + {k}); ")).collect();
    let sets: String = (0..450)
        .map(|k| format!("u.set_flag(s * {}); ", k + 2))
        .collect();
    let source = format!(
        "{}func work(x: number) -> number {{
             let mut t = x; for j in 0..40 {{ t = (t * 13 + j) % 1009; }} t
         }}
         func all(u: Unit, x: number) -> number {{
             let mut t = work(x) + work(x + 1); {calls} t
         }}
         let s = seed; ubind @flare as u {{ print(all(u, s)); {sets} }}",
        commands(5, 60)
    );
    let output = acts_right(&source);
    let starts = |text: &str| text.matches("set mistcall 0").count();
    assert_eq!(
        starts(&output.helpers[0].1.text),
        1,
        "{}",
        output.helpers[0].1.text
    );
}

/// A helper a little too large gives back the calculations that the program has room
/// for, and keeps the large function that would fit nowhere else.
#[test]
fn a_helper_gives_back_small_functions_first() {
    let steps: String = (0..40)
        .map(|j| format!("a = (a * {} + 1) % 1009; ", 3 + j))
        .collect();
    let small: String = (0..4)
        .map(|k| format!("func g{k}(x: number) -> number {{ let mut a = x + {k}; {steps}a }}\n"))
        .collect();
    let prints: String = (0..4)
        .map(|k| format!("print(g{k}(s) + g{k}(s + 1)); "))
        .collect();
    let sets: String = (0..200)
        .map(|k| format!("u.set_flag(s * {}); ", k + 2))
        .collect();
    let source = format!(
        "{}{small}let s = seed; {prints} ubind @flare as u {{ print(f0(u, s)); {sets} }}",
        commands(1, 300)
    );
    let output = acts_right(&source);
    assert!(output.helpers[0].1.text.contains("ucontrol move"));
}

/// The game gives a unit to the processor that commanded it last, so a program that
/// asks for a unit's `@controller` keeps its commands on one.
#[test]
fn a_program_that_asks_who_controls_a_unit_keeps_its_commands() {
    let asks = "expose seed: number;
        func go(u: Unit, x: number) { u.move(x, 7); }
        func far(u: Unit, x: number) -> number { u.sensor(@x) + x }
        let s = seed;
        ubind @flare as u {
            go(u, s); print(far(u, s));
            if u.sensor(@controller) == @this { u.set_flag(0); }
        }";
    assert_eq!(acting(&optimized(asks)), [Name::new("far")]);
    let mut other = acting(&optimized(
        &asks.replace("u.sensor(@controller) == @this", "s == 0"),
    ));
    other.sort_unstable();
    assert_eq!(other.len(), 2);

    let calls: String = (0..8)
        .map(|k| format!("print(f{k}(u, s + {k})); "))
        .collect();
    let source = format!(
        "processors {{ hyper: 2 }} {}let s = seed; ubind @flare as u {{
             {calls} if u.sensor(@controller) == @this {{ u.set_flag(0); }} }}",
        commands(8, 60)
    );
    let error = compile(&source, &Options::default()).err().unwrap();
    assert_has(&error.to_string(), &["@controller"]);
}

/// Two functions whose calls each need one part of them: inlined, the program fits,
/// so nothing that commands a unit moves.
#[test]
fn unit_code_stays_where_some_speed_level_fits() {
    let function = |k: usize| {
        let part = |p: usize| -> String {
            let steps = (0..30).map(|j| format!("u.move(x + {}, x * {}); ", j + k, j + 3));
            format!(
                "if a * 7 + b == {} {{ {} }} ",
                p * 8,
                steps.collect::<String>()
            )
        };
        let parts: String = (0..10).map(part).collect();
        format!("func f{k}(u: Unit, a: number, b: number, x: number) {{ {parts} }}\n")
    };
    let calls: String = (1..4)
        .map(|n| format!("f0(u, {n}, {n}, s + {n}); f1(u, {n}, {n}, s + {n}); "))
        .collect();
    let source = format!(
        "expose seed: number;\n{}{}let s = seed; ubind @flare as u {{ {calls} }}",
        function(0),
        function(1)
    );
    let alone = compiled(&source);
    let output = compiled(&format!("processors {{ hyper: 2 }}\n{source}"));
    assert!(output.helpers.is_empty());
    assert_eq!(output.text, alone.text);
}

/// Every helper is tried, not only the first two.
#[test]
fn unit_code_spreads_over_all_helpers() {
    let calls: String = (0..4)
        .map(|k| format!("print(f{k}(u, s + {k})); "))
        .collect();
    let source = format!(
        "{}let s = seed; ubind @flare as u {{ {calls} }}",
        commands(4, 290)
    );
    let output = compiled(&format!("processors {{ hyper: 4 }}\n{source}"));
    assert_eq!(output.helpers.len(), 3);
}

/// A helper too small for the calculations alone gives one back, for which unit code
/// makes room.
#[test]
fn calculations_come_back_for_unit_code() {
    let pure = |k: usize| {
        let steps: String = (0..270)
            .map(|j| format!("a = (a * {} + {k}) % 1009; ", 3 + j))
            .collect();
        format!("func g{k}(x: number) -> number {{ let mut a = x; {steps}a }}\n")
    };
    let sets: String = (0..130)
        .map(|k| format!("u.set_flag(s * {}); ", k + 2))
        .collect();
    let source = format!(
        "{}{}{}let s = seed; print(g0(s)); print(g1(s));
         ubind @flare as u {{ print(f0(u, s)); {sets} }}",
        commands(1, 80),
        pure(0),
        pure(1)
    );
    let output = compiled(&format!("processors {{ hyper: 2 }}\n{source}"));
    let (_, both) = with_helpers(&output);
    assert_eq!(both.printed.concat(), expected(&source).concat());
}

/// The largest function, with all that it calls, is too large for the helper as
/// well: it comes back, not the calculation there, and what it calls goes.
#[test]
fn a_function_too_large_for_the_helper_comes_back() {
    let calls: String = (0..8).map(|k| format!("t += f{k}(u, x + {k}); ")).collect();
    let source = format!(
        "{}func work(x: number) -> number {{
             let mut t = x; for j in 0..40 {{ t = (t * 13 + j) % 1009; }} t
         }}
         func all(u: Unit, x: number) -> number {{ let mut t = 0; {calls} t }}
         let s = seed; print(work(s));
         ubind @flare as u {{ print(all(u, s)); u.set_flag(work(s + 1)); }}",
        commands(8, 60)
    );
    acts_right(&source);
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
fn one_processor_compiles_as_without_the_declaration() {
    let source = chain(2, 30);
    for kind in ["micro", "logic", "hyper"] {
        for entry in [format!("{kind}: 1"), format!("main: {kind}")] {
            let output = compiled(&format!("processors {{ {entry} }}\n{source}"));
            assert_eq!(output.text, compiled(&source).text);
            assert!(output.helpers.is_empty());
        }
    }
}

/// Micro helpers at 2 instructions a tick only slow a hyper processor at 25 down.
#[test]
fn a_faster_main_processor_keeps_the_work() {
    let output = compiled(&format!(
        "processors {{ main: hyper, processor1: micro, processor2: micro }}\n{}",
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
    let output = compiled(&format!(
        "processors {{ main: hyper, processor1: logic, processor2: logic, processor3: logic }}\n\
         {source}"
    ));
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

/// The main processor may be the slowest: the work then goes to the faster ones. The
/// order of the declaration, and where it stands, change nothing.
#[test]
fn a_program_runs_on_the_main_processor_that_it_names() {
    let source = chain(3, 30);
    let first = compiled(&format!(
        "processors {{ main: micro, processor1: hyper, processor3: logic }}\n{source}"
    ));
    assert_eq!(first.processor, Some(Kind::Micro));
    let helpers = first.helpers.iter();
    let helpers: Vec<_> = helpers.map(|(h, _)| (h.name.as_str(), h.kind)).collect();
    assert!(
        helpers.contains(&("processor1", Kind::Hyper)),
        "{helpers:?}"
    );
    let (together, _) = right(&source, &first);
    assert!(together < ticks(&source, Kind::Micro) / 2);
    let last = compiled(&format!(
        "{source}\nprocessors {{ processor3: logic, processor1: hyper, main: micro }}"
    ));
    assert_eq!(first.text, last.text);
    let texts = |output: &Output| -> Vec<(String, String)> {
        let helpers = output.helpers.iter();
        helpers
            .map(|(h, own)| (h.name.clone(), own.text.clone()))
            .collect()
    };
    assert_eq!(texts(&first), texts(&last));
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
            for j in 0..40 { t = (t * 7 + a[(t + j) % 4]) % 101; } t + a[i]
        }
        func work(x: number) -> number {
            let mut t = x; for j in 0..40 { t = (t * 13 + j) % 1009; } t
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

/// What the program shows after the call stays after the wait: on one processor, the
/// stop comes first.
#[test]
fn nothing_shows_before_a_helper_that_stops() {
    let source = "expose seed: number;
        link display = message1;
        func risky(n: number, m: number) -> number {
            let mut data = [3, 1, 4, 1, 5, 9, 2, 6]; let mut t = 0;
            for k in 0..n { let i = (k * k + m) % 9; t += data[i]; data[(i + 1) % 8] = t % 7; }
            t
        }
        func digits(n: number) -> number {
            let mut total = 0;
            for k in 0..n {
                let mut x = k * 7919;
                while x > 0 { total += x % 10; x = div_floor(x, 10); }
            }
            total
        }
        let s = seed; let a = risky(s + 300, s + 1); let b = digits(s + 80);
        print(\"after\"); display.print_flush(); print(a, b);";
    let output = compiled(&format!("{LOGIC2}{source}"));
    assert_eq!(output.helpers.len(), 1);
    let (_, outcome) = with_helpers(&output);
    assert_eq!(outcome.ending, Ending::Stop);
    assert_eq!(outcome.printed.concat(), "");
    assert!(outcome.log.is_empty(), "{:?}", outcome.log);
    right(source, &output);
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
            for i in 0..n { t += f(i) * sqrt(i + 1) + sin(i) * cos(i); }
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

// Waits across blocks (C13).

/// Counts the steps of 3n + 1; on 1 to 59, 1438 of them.
const COLLATZ: &str = "expose seed: number;
func collatz(from: number, to: number) -> number {
    let mut total = 0;
    for k in from..to {
        let mut x = k;
        while x != 1 { x = if x % 2 == 0 { x / 2 } else { 3 * x + 1 }; total += 1; }
    }
    total
}\n";
/// Adds digits up outside any function; with `s` 0, to 1988.
const DIGITS: &str = "let mut total = 0;
for k in 0..(s + 80) {
    let mut x = k * 7919;
    while x > 0 { total += x % 10; x = div_floor(x, 10); }
}\n";
/// The same in a loop that stays with the program, as it may print.
fn digits_here() -> String {
    DIGITS.replace(
        "total += x % 10;",
        "total += x % 10; if total < 0 { print(\"!\"); }",
    )
}
const CALL: &str = "let s = seed; let a = collatz(s + 1, s + 60);\n";

/// Whether the program, with `collatz` on a helper, waits for it in another block than
/// the one that starts it. It must print what one processor does.
#[track_caller]
fn wait_crosses(source: &str) -> bool {
    let (mut main, _) = with_remote_calls(source, &["collatz"]);
    let free = mist::calls::movable(&main);
    mist::calls::schedule(&mut main, &free);
    mist::ir::verify::verify(&main).unwrap();
    let mut crossed = Vec::new();
    for f in main.each_function() {
        for (_, block) in f.each_block() {
            let has = |step: &str| {
                block
                    .instrs
                    .iter()
                    .any(|i| matches!(i, mist::ir::Instr::Mindustry { name, .. } if *name == step))
            };
            if has(mist::calls::remote::WAIT) {
                crossed.push(!has("Building.write_var"));
            }
        }
    }
    let [crossed] = crossed[..] else {
        panic!("one wait: {crossed:?}");
    };
    let (outcome, ..) = on_helper(source, &["collatz"]);
    assert_eq!(outcome.printed.concat(), expected(source).concat());
    crossed
}

#[test]
fn a_wait_crosses_a_loop() {
    let source = format!("{COLLATZ}{CALL}{DIGITS}print(a, \" \", total);");
    assert!(wait_crosses(&source));
    let (outcome, ..) = on_helper(&source, &["collatz"]);
    assert_eq!(outcome.printed.concat(), "1438 1988");
}

#[test]
fn a_wait_crosses_a_branch() {
    let branch = "if s >= 0 { print(\"on \"); } print(a);";
    assert!(wait_crosses(&format!("{COLLATZ}{CALL}{branch}")));
}

#[test]
fn a_wait_crosses_a_function_that_commands_units() {
    let source = format!(
        "{COLLATZ}func go(u: Unit, x: number) {{ for k in 0..(x + 5) {{ u.move(k, x); }} }}
         {CALL} ubind @poly as u {{ go(u, s); }} print(a);"
    );
    assert!(wait_crosses(&source));
}

/// A helper is ready for the next lap's call only once this lap has waited for it.
#[test]
fn a_wait_stays_within_its_lap() {
    let source = format!(
        "{COLLATZ}let s = seed; let mut sum = 0;
         for j in 0..(s + 10) {{
             let a = collatz(s + 1 + j, s + 12 + j);
             let mut x = (j + 3) * 791900019;
             while x > 0 {{ sum += x % 10; x = div_floor(x, 10); }}
             sum += a;
         }}
         print(sum);"
    );
    assert!(wait_crosses(&source));
    let (outcome, ..) = on_helper(&source, &["collatz"]);
    assert_eq!(outcome.printed.concat(), "1493");
}

#[test]
fn a_wait_stays_where_not_every_way_on_can_wait() {
    for rest in [
        // A use on one side only, one in a loop, and a value that a join takes.
        "if s >= 0 { print(a); } print(\"x\");",
        "for k in 0..(s + 3) { print(a); }",
        "let mut b = 7; if s >= 0 { b = a; } print(b);",
    ] {
        assert!(!wait_crosses(&format!("{COLLATZ}{CALL}{rest}")), "{rest}");
    }
}

/// Where one way to a loop has made its test already, it goes past the test: the loop is
/// entered at two blocks. A wait that went into it would, on the second lap, read the
/// result of the loop's own call.
#[test]
fn a_wait_stays_before_a_loop_entered_at_two_blocks() {
    let source = format!(
        "{COLLATZ}expose laps: number; expose other: number;
         let s = seed; let u = other; laps = 0;
         let p = s + 1; let q = s + 60; let r = s + 9; print(r, \" \");
         let a = collatz(p, q);
         if u < 3 {{ print(\"B\"); }} else {{ if s > -1 {{ print(\"A\"); }} else {{ stop(); }} }}
         while s > -1 {{
             print(a, \" \"); laps += 1;
             let c = collatz(p, r); print(c, \";\");
             if laps > 2 {{ break; }}
         }}
         stop();"
    );
    let (outcome, ..) = on_helper(&source, &["collatz"]);
    assert_eq!(outcome.printed.concat(), "9 B1438 42;1438 42;1438 42;");
}

/// The program could start again, and call a helper that is still busy.
#[test]
fn a_wait_stays_before_an_early_return() {
    let source = format!(
        "{COLLATZ}func pass(s: number) {{
             let a = collatz(s + 1, s + 60);
             if s > 5 {{ print(\"no\"); return; }}
             print(a);
         }}
         pass(seed);"
    );
    assert!(!wait_crosses(&source));
}

/// A guard that stops the program needs no results, so the wait may pass it.
#[test]
fn a_wait_crosses_a_check_that_stops() {
    let guard = "if s < 0 { print(\"bad\"); stop(); }\n";
    let source = format!("{COLLATZ}{CALL}{guard}{DIGITS}print(a, \" \", total);");
    assert!(wait_crosses(&source));
    assert_faster(&source, "1438 1988");
    // What it prints before it stops may be a result.
    let source = format!("{COLLATZ}{CALL}if s >= 0 {{ print(a); stop(); }} print(\"x\");");
    assert!(!wait_crosses(&source));
}

/// What calculates with the results of two helpers comes once, after both waits.
#[test]
fn two_helpers_results_are_calculated_with_once() {
    let twice = COLLATZ.replace("expose seed: number;\n", "");
    let twice = twice
        .replace("collatz", "twice")
        .replace("total += 1", "total += 2");
    for (result, printed) in [
        ("a + b", "3522"),
        ("a - b", "-646"),
        ("max(a, b)", "2084"),
        ("(a + b) * (a - b)", "-2275212"),
    ] {
        let source = format!(
            "{COLLATZ}{twice}{CALL}let b = twice(s + 2, s + 50); let c = {result};
             {}print(c, \" \", total);",
            digits_here()
        );
        let output = compiled(&format!("processors {{ logic: 3 }}\n{source}"));
        assert_eq!(output.helpers.len(), 2, "{result}");
        let (together, outcome) = right(&source, &output);
        assert_eq!(outcome.printed.concat(), format!("{printed} 1988"));
        let alone = ticks(&source, Kind::Logic);
        assert!(together * 3 < alone * 2, "{together} of {alone}: {result}");
    }
}

/// With one helper, the program must take a sixth less time than alone, and print this.
#[track_caller]
fn assert_faster(source: &str, printed: &str) {
    let output = compiled(&format!("{LOGIC2}{source}"));
    assert_eq!(output.helpers.len(), 1, "{source}");
    let (together, outcome) = right(source, &output);
    assert_eq!(outcome.printed.concat(), printed);
    let alone = ticks(source, Kind::Logic);
    assert!(together * 6 < alone * 5, "{together} of {alone}: {source}");
}

/// Placement counts what the program does, in any block, before it waits.
#[test]
fn helpers_run_while_the_program_loops_and_branches() {
    let print = "print(a, \" \", total);";
    assert_faster(&format!("{COLLATZ}{CALL}{DIGITS}{print}"), "1438 1988");
    let branch = "if s >= 0 { print(\"on \"); }\n";
    let source = format!("{COLLATZ}{CALL}{branch}{DIGITS}{print}");
    assert_faster(&source, "on 1438 1988");
}

/// What comes between a call and its wait counts whole, a loop's body too.
#[test]
fn the_estimate_counts_the_loops_before_a_wait() {
    let steps = |v: &str, n: usize| format!("{v} = ({v} * 7 + 3) % 1009; ").repeat(n);
    let source = format!(
        "expose seed: number;
         func halves(from: number, n: number) -> number {{
             let mut t = from; let mut x = n;
             while x != 0 {{ {} x = div_floor(x, 2); }}
             t
         }}
         let s = seed; let mut a = s; let t = halves(s, s * s + 9);
         for j in 0..(s + 40) {{ {} print(a); }} print(t);",
        steps("t", 10),
        steps("a", 60),
    );
    let program = optimized(&source);
    let name = "processor1".into();
    let helpers = [Helper {
        name,
        kind: Kind::Logic,
    }];
    let ticks = |main: Kind, moved: &[(Name, usize)]| {
        let estimator = Estimator::new(&program, &helpers, main);
        estimator.ticks(&moved.iter().copied().collect::<Assignment>())
    };
    let alone = ticks(Kind::Logic, &[]);
    let moved = ticks(Kind::Logic, &[(Name::new("halves"), 0)]);
    // About 10 laps of 30 instructions, at 8 a tick, all done meanwhile.
    assert!(alone - moved > 25.0, "{moved} of {alone}");
}

// Loops outside functions (C14).

/// What `collatz(s + 1, s + 60)` does, outside any function.
const STEPS: &str = "let mut steps = 0;
for k in (s + 1)..(s + 60) {
    let mut x = k;
    while x != 1 { x = if x % 2 == 0 { x / 2 } else { 3 * x + 1 }; steps += 1; }
}\n";

#[test]
fn two_loops_outside_functions_run_at_once() {
    let source =
        format!("expose seed: number; let s = seed;\n{STEPS}{DIGITS}print(steps, \" \", total);");
    assert_faster(&source, "1438 1988");
}

/// A wait can't pass the print of its result, but a loop that only calculates can.
#[test]
fn a_loop_runs_before_what_prints_a_result() {
    let source = format!(
        "{COLLATZ}let s = seed; print(collatz(s + 1, s + 60), \" \");\n{DIGITS}print(total);"
    );
    assert_faster(&source, "1438 1988");
}

#[test]
fn only_loops_that_calculate_become_functions() {
    let start = "expose seed: number; let s = seed; ";
    for (rest, expected) in [
        (format!("{DIGITS}print(total);"), &["main.loop1"][..]),
        // One that is left early, with values of both kinds used after it.
        (
            "let mut k = s; let mut big = false;
             while k < s + 100 { if k * k > s + 50 { big = true; break; } k += 1; }
             print(k, big);"
                .to_owned(),
            &["main.loop1"],
        ),
        (
            format!("{STEPS}print(steps); {DIGITS}print(total);"),
            &["main.loop1", "main.loop2"],
        ),
        ("for k in 0..(s + 9) { print(k); }".to_owned(), &[]),
        (
            "let mut t = 0; for k in 0..(s + 9) { t += k * @thisx; } print(t);".to_owned(),
            &[],
        ),
        (
            "let mut a = [0; 9]; let mut t = 0; for k in 0..9 { a[(k * s) % 9] += k; }
             for k in 0..(s + 9) { t += a[k % 9]; } print(t);"
                .to_owned(),
            &[],
        ),
    ] {
        let mut program = optimized(&format!("{start}{rest}"));
        let before = mist_vm::check::reference(&program, None);
        let made = mist::calls::extract_loops(&mut program);
        assert_eq!(
            made,
            expected.iter().map(|x| Name::new(*x)).collect::<Vec<_>>(),
            "{rest}"
        );
        mist::ir::verify::verify(&program).unwrap();
        assert_eq!(mist_vm::check::reference(&program, None), before, "{rest}");
        assert!(made.iter().all(|name| offloadable(&program).contains(name)));
    }
}

/// A function may be called `main`, as the program's own code is in the compiler.
#[test]
fn loops_of_a_function_called_main_have_their_own_names() {
    let digits = |total: &str, from: &str, times: usize, base: usize| {
        format!(
            "for k in 0..({from}) {{
                 let mut x = k * {times};
                 while x > 0 {{ {total} += x % {base}; x = div_floor(x, {base}); }}
             }}\n"
        )
    };
    let source = format!(
        "expose seed: number;
         func main(n: number) {{
             let mut t = 0; {} print(t, \" \");
             let mut u = 0; {} print(u, \" \");
         }}
         let s = seed; main(s);
         let mut v = 0; {} let mut w = 1; {}
         main(s + 2); print(v, \" \", w);",
        digits("t", "n + 40", 31, 10),
        digits("u", "n + 43", 31, 7),
        digits("v", "s + 80", 7919, 10),
        digits("w", "s + 70", 7919, 11),
    );
    let names = mist::calls::extract_loops(&mut optimized(&source));
    let distinct: std::collections::BTreeSet<&str> = names.iter().map(|n| &**n).collect();
    assert_eq!(distinct.len(), 4, "{names:?}");
    let output = compiled(&format!("processors {{ logic: 3 }}\n{source}"));
    let (_, outcome) = right(&source, &output);
    assert_eq!(outcome.printed.concat(), "519 447 537 480 1988 1836");
}

/// What a call gives is known while compiling once the loop around it is unrolled
/// (OPTIMIZE.md O12, O24): on a helper, it would take time.
#[test]
fn a_call_that_unrolling_decides_stays() {
    let source = format!(
        "{COLLATZ}let s = seed;
         for j in 0..3 {{ let a = collatz(j + 1, j + 100); {} print(a, \" \", total, \" \"); }}",
        digits_here()
    );
    let program = optimized(&source);
    let name = "processor1".into();
    let helpers = [Helper {
        name,
        kind: Kind::Logic,
    }];
    let estimator = Estimator::new(&program, &helpers, Kind::Logic);
    let placed = estimator.fastest(&[Name::new("collatz")], &[]);
    assert!(placed.is_empty(), "{placed:?}");
    // One that takes what isn't known goes.
    let source = source.replace("j + 100", "j + s + 100");
    let program = optimized(&source);
    let estimator = Estimator::new(&program, &helpers, Kind::Logic);
    let placed = estimator.fastest(&[Name::new("collatz")], &[]);
    assert_eq!(placed.len(), 1);
}

/// Unrolled, the outer loop gives each inner one constants, and the compiler runs them
/// itself (OPTIMIZE.md O12, O24): on a helper, they would take time.
#[test]
fn a_loop_that_unrolling_decides_stays() {
    let source = "expose seed: number; let s = seed;
        for j in 0..3 {
            let mut t = 0;
            for k in 0..(j % 9 + 24) {
                let mut x = k * 877;
                while x > 0 { t += x % 10; x = div_floor(x, 10); }
            }
            print(t, s, \" \");
        }";
    let mut program = optimized(source);
    assert!(mist::calls::extract_loops(&mut program).is_empty());
}

/// How long a loop takes is a guess: on a slower helper, a wrong one costs a lot.
#[test]
fn a_loop_moves_to_a_slower_helper_only_if_a_longer_one_would() {
    // The program calculates and prints meanwhile. How often the first loop halves `x`
    // isn't known.
    let steps = |v: &str, n: usize| format!("{v} = ({v} * 7 + 3) % 1009; ").repeat(n);
    let source = format!(
        "expose seed: number; let s = seed; let mut a = s; let mut t = s; let mut x = s * s + 9;
         while x != 0 {{ {} x = div_floor(x, 2); }}
         for j in 0..(s + 10) {{ {} print(a); }} print(t);",
        steps("t", 20),
        steps("a", 60),
    );
    let place = |kinds: &str| compiled(&format!("processors {{ {kinds} }}\n{source}"));
    let slower = place("main: hyper, processor1: logic");
    assert!(slower.helpers.is_empty(), "{:?}", slower.helpers.len());
    let faster = place("main: micro, processor1: logic");
    assert_eq!(faster.helpers.len(), 1);
}

/// The next loop starts with values that this one passes on: they don't come from it, or
/// the next one would have to wait for them.
#[test]
fn a_loop_gives_only_what_it_calculates() {
    let source = format!(
        "expose seed: number; let s = seed; let mut a = s;\n{DIGITS}
         for j in 0..s {{ a = (a * 7 + 3) % 1009; print(a); }} print(total);"
    );
    let mut program = optimized(&source);
    let before = mist_vm::check::reference(&program, None);
    let made = mist::calls::extract_loops(&mut program);
    assert_eq!(program.functions[&made[0]].results.len(), 1);
    mist::ir::verify::verify(&program).unwrap();
    assert_eq!(mist_vm::check::reference(&program, None), before);
}

/// The compiler runs it itself (OPTIMIZE.md O24).
#[test]
fn a_loop_done_while_compiling_uses_no_helper() {
    let source = "let mut t = 0; for k in 0..50 { t += k * k; } print(t);";
    let output = compiled(&format!("{LOGIC2}{source}"));
    assert!(output.helpers.is_empty());
    assert_eq!(output.text, compiled(source).text);
    assert_eq!(right(source, &output).1.printed.concat(), "40425");
}

// The connection map (C8).

/// Two functions that are worth a helper each.
const HEAVY: &str = "func primes(n: number) -> number {
    let mut count = 0;
    for k in 2..n {
        let mut is_prime = true;
        let mut d = 2;
        while is_prime and d * d <= k {
            if k % d == 0 { is_prime = false; }
            d += 1;
        }
        if is_prime { count += 1; }
    }
    count
}
func chain(limit: number) -> number {
    let mut best = 0;
    for start in 1..limit {
        let mut n = start;
        let mut steps = 0;
        while n != 1 {
            n = if n % 2 == 0 { n / 2 } else { 3 * n + 1 };
            steps += 1;
        }
        best = max(best, steps);
    }
    best
}
let a = primes(1000 + @links);
let b = chain(300 + @links);
print(a, b);
";

#[track_caller]
fn assert_connections(source: &str, options: &Options, expected: &str) {
    let output = compile(source, options).unwrap_or_else(|e| panic!("{source}: {e}"));
    let map = output.connections.expect("a map");
    assert_eq!(map.shown(|_| None), expected);
}

#[test]
fn the_map_shows_helpers_then_blocks() {
    let source = format!(
        "processors {{ main: logic, processor1: logic, processor2: micro }}
         link late = message10; link early = message2; link lamp = illuminator1;
         {HEAVY} early.print_flush(); late.print_flush(); lamp.set_enabled(true);"
    );
    let expected = "\
Connections:
  main (logic)
  ├─ processor1 (logic)   runs primes
  ├─ illuminator1
  ├─ message2
  └─ message10
Link from main only: helpers need no link back.
Not needed: processor2
";
    assert_connections(&source, &Options::default(), expected);
    let output = compiled(&source);
    let file = |helper: Option<&str>| Some(format!("{}.mlog", helper.unwrap_or("out")));
    let shown = output.connections.unwrap().shown(file);
    assert!(
        shown.contains("\n  main (logic)            out.mlog\n"),
        "{shown}"
    );
    let row = "\n  ├─ processor1 (logic)   processor1.mlog, runs primes\n";
    assert!(shown.contains(row), "{shown}");
}

/// The game gives a linked processor the lowest free number (MINDUSTRY.md W1).
#[test]
fn the_map_keeps_the_numbers_of_processors() {
    let idle = format!(
        "processors {{ main: logic, processor1: micro, processor2: logic, processor3: micro }}
         {HEAVY}"
    );
    let expected = "\
Connections (link processors in this order):
  main (logic)
  ├─ processor1 (micro)   no program; link it to keep the numbering
  └─ processor2 (logic)   runs primes
Link from main only: helpers need no link back.
Not needed: processor3
";
    assert_connections(&idle, &Options::default(), expected);
    let gaps = format!(
        "processors {{ main: logic, processor2: logic }}
         remote far = processor500 {{ job: number }}
         {HEAVY} far.job = 1;"
    );
    let expected = "\
Connections (link processors in this order):
  main (logic)
  ├─ processor1                   any processor; link it to keep the numbering
  ├─ processor2 (logic)           runs primes
  ├─ processor3 to processor499   any processors; link them to keep the numbering
  └─ processor500
Link from main only: helpers need no link back.
";
    assert_connections(&gaps, &Options::default(), expected);
}

#[test]
fn the_map_says_when_no_helper_is_used() {
    let source = "processors { logic: 3 } link out = message1; print(1); out.print_flush();";
    let expected = "\
Connections:
  main (logic)
  └─ message1
No helper is used: none would make this program faster.
Not needed: processor1, processor2
";
    assert_connections(source, &Options::default(), expected);
    for alone in ["print(1);", "processors { main: logic } print(1);"] {
        assert!(compiled(alone).connections.is_none(), "{alone}");
    }
}

/// Only the memory that holds something.
#[test]
fn the_map_shows_memory() {
    let source = "processors { logic: 2 }
         func f(n: number) -> number { if n < 1 { return 0; } f(n - 1) + f(n - 2) + n }
         let mut a = [0; 200];
         for i in 0..200 { a[(i * 7 + @time) % 200] = i; }
         print(a[@tick % 200], f(@links));";
    let options = Options {
        memory: vec![Name::new("bank1"), Name::new("bank3")],
        stack: Some(Name::new("bank2")),
        ..Options::default()
    };
    let expected = "\
Connections:
  main (logic)
  ├─ bank1       memory
  └─ bank2       memory
No helper is used: none would make this program faster.
Not needed: processor1
";
    assert_connections(source, &options, expected);
}
