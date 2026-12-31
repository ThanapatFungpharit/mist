//! Call lowering (CALLS.md), up to code generation.

use indexmap::IndexMap;
use mist::analysis::calls::CallGraph;
use mist::calls::remote::{Remote, WAIT, acting, call_remotely, helper, offloadable};
use mist::calls::{movable, plan_calls, prepare_calls, schedule};
use mist::intern::Name;
use mist::ir::*;
use mist::storage::{Options, StorageError, Strategy, select_storage};
use mist_vm::{Ending, Outcome, interpret, interpreter};

use crate::{assert_has, assert_lacks, behavior, count, lowered, optimized, print_of, run};
use mist_vm::check::variables;

/// The argument is 10 in these runs, and at most that, which is all the compiler knows.
const FIB: &str = "func fib(n: number) -> number { if n < 2 { n } else \
     { fib(n - 1) + fib(n - 2) } } print(fib(10 * min(@links, 1)));";

fn prepared(source: &str) -> Program {
    let mut program = optimized(source);
    prepare_calls(&mut program, false, 0);
    verify(&program).unwrap_or_else(|e| panic!("{source}: {e}"));
    program
}

/// Through every stage up to code generation.
fn try_planned(
    source: &str,
    options: &Options,
    stack: Option<&'static str>,
) -> Result<Program, StorageError> {
    let mut program = prepared(source);
    select_storage(&mut program, options)?;
    plan_calls(&mut program, stack.map(Name::new))?;
    verify(&program).unwrap_or_else(|e| panic!("{source}: {e}"));
    Ok(program)
}

#[track_caller]
fn planned(source: &str, stack: Option<&'static str>) -> Program {
    try_planned(source, &Options::default(), stack).unwrap_or_else(|e| panic!("{source}: {e}"))
}

/// What the program does with static frames, as in MLOG (§7).
fn run_static(program: &Program) -> Outcome {
    let names = variables(program);
    let options = interpreter::Options {
        names: Some(&names),
        static_frames: true,
        ..Default::default()
    };
    interpret(program, &options)
}

fn function<'a>(program: &'a Program, name: &'static str) -> &'a Function {
    &program.functions[&Name::new(name)]
}

fn is_kept(program: &Program, name: &'static str) -> bool {
    program.functions.contains_key(&Name::new(name))
}

/// Every instruction of the program.
fn instrs(program: &Program) -> impl Iterator<Item = &Instr> {
    program.each_function().flat_map(Function::instrs)
}

/// Whether each `save` checks for room.
fn saves_checked(program: &Program) -> Vec<bool> {
    let checked = instrs(program).filter_map(|i| match i {
        Instr::Save { checked, .. } => Some(*checked),
        _ => None,
    });
    checked.collect()
}

#[test]
fn static_frames_keep_behavior() {
    let options = Options {
        memory: vec![Name::new("cell1")],
        ..Options::default()
    };
    for source in behavior::programs() {
        let before = run(&lowered(&source));
        let program = try_planned(&source, &options, Some("bank1")).unwrap();
        assert_eq!(run_static(&program), before, "{source}");
        // A keyed stack has few slots: deep recursion stops.
        let after = run_static(&planned(&source, None));
        if after != before {
            assert!(after.overflow && after.ending == Ending::Stop, "{source}");
            assert!(before.printed.starts_with(&after.printed), "{source}");
        }
    }
}

#[test]
fn missing_saves_are_caught() {
    let mut program = planned(FIB, Some("bank1"));
    assert_eq!(run_static(&program).printed, ["55"]);
    for f in program.functions.values_mut() {
        for b in f.order.clone() {
            let is_saving = |i: &Instr| matches!(i, Instr::Save { .. } | Instr::Restore(_));
            f[b].instrs.retain(|i| !is_saving(i));
        }
    }
    assert_ne!(run_static(&program).printed, ["55"]);
}

// The call graph (§2).

#[test]
fn the_call_graph_finds_cycles() {
    let program = lowered(
        "func a(n: number) -> number { if n > 0 { b(n - 1) } else { 0 } } \
         func b(n: number) -> number { a(n) + c() } func c() -> number { 1 } \
         func d(n: number) -> number { d(n) } print(a(3) + d(1));",
    );
    let [a, b, c, d] = ["a", "b", "c", "d"].map(Name::new);
    let graph = CallGraph::new(&program);
    assert_eq!(graph.recursive.len(), 3);
    assert!([a, b, d].iter().all(|f| graph.recursive.contains(f)));
    assert!(graph.is_same_cycle(a, b));
    assert!(!graph.is_same_cycle(b, c));
    let place = |f| graph.postorder.iter().position(|g| *g == f);
    assert!(place(c) < place(b));
}

// Inlining (§3, C2).

/// A function of ten prints, called four times.
fn large() -> String {
    let body: String = (0..10).map(|k| format!("print(x + {k}); ")).collect();
    format!("func big(x: number) {{ {body} }} big(1); big(2); big(3); big(4);")
}

#[test]
fn what_is_inlined() {
    let program = prepared("func sq(x: number) -> number { x * x } print(sq(3));");
    assert!(program.functions.is_empty());
    assert_has(&print_of(&program, "main"), &["print(9)"]);

    assert!(is_kept(&prepared(&large()), "big"));
    // A loop that became a function for a while (C14).
    let mut program = optimized(&large());
    program.functions[&Name::new("big")].inline = true;
    prepare_calls(&mut program, false, 0);
    assert!(program.functions.is_empty());
    let mut program = optimized(&large());
    prepare_calls(&mut program, true, 0);
    assert!(program.functions.is_empty());

    assert!(is_kept(&prepared(FIB), "fib"));
}

#[test]
fn local_arrays_are_not_inlined_into_recursion() {
    let program = planned(
        "func get(i: number) -> number { let a = [10, 20, 30]; a[i] } \
         func rec(n: number) -> number { if n <= 0 { 0 } else \
         { get(n % 3) + rec(n - 1) } } print(rec(5 * @links));",
        None,
    );
    assert!(is_kept(&program, "get"));
    assert_eq!(run_static(&program).printed, ["110"]);
}

#[test]
fn inlined_arrays_are_the_callers() {
    let program = planned(
        "func bump(a: &mut Array<number, 2>, i: number) { a[i] += 1; } \
         func f(i: number) -> number { i } let mut x = [1, 2]; \
         bump(&mut x, f(1)); print(x[1]);",
        None,
    );
    assert!(program.functions.is_empty());
    assert_eq!(run(&program).printed, ["3"]);
}

// Recursive tail calls (§4, C3).

#[test]
fn a_tail_self_call_becomes_a_loop() {
    let program = prepared(
        "func gcd(a: number, b: number) -> number \
         { if b == 0 { a } else { gcd(b, a % b) } } print(gcd(48, 18));",
    );
    assert!(CallGraph::new(&program).recursive.is_empty());
    assert_lacks(&printer::program(&program), &["call"]);
    assert_eq!(run(&program).printed, ["6"]);
}

#[test]
fn a_tail_call_with_a_mut_reference() {
    let program = prepared(
        "func count(n: number, acc: &mut number) { if n > 0 { *acc += n; \
         count(n - 1, acc); } } let mut t = 0; count(4, &mut t); print(t);",
    );
    assert!(CallGraph::new(&program).recursive.is_empty());
    assert_eq!(run(&program).printed, ["10"]);
}

#[test]
fn swapped_array_arguments_stay_a_call() {
    let program = prepared(
        "func f(a: &Array<number, 2>, b: &Array<number, 2>, n: number) -> number \
         { if n > 0 { f(b, a, n - 1) } else { a[0] } } \
         let x = [1, 2]; let y = [3, 4]; print(f(&x, &y, 3 * @links));",
    );
    assert!(CallGraph::new(&program).recursive.contains(&Name::new("f")));
}

// Planning (§5, §6).

#[test]
fn only_live_values_are_saved() {
    let program = planned(FIB, Some("bank1"));
    let text = print_of(&program, "fib");
    // `n` is undone (C10), and the return address stays in its slot until the second
    // call is over (C12).
    assert_has(&text, &["[stack]", "save @ret", "save v2, (@ret)"]);
    assert_has(
        &text,
        &["restore (@ret), n.0 back from -1", "restore v2, @ret,"],
    );
    assert_eq!(count(&text, "save"), 2);
    let expected = Layout::Memory {
        block: Name::new("bank1"),
        base: 0,
    };
    assert_eq!(program.stack.unwrap().layout, expected);
}

#[test]
fn mutual_recursion_saves_across_functions() {
    let program = planned(
        "func a(n: number) -> number { if n > 0 { 1 + b(n - 1) } else { 0 } } \
         func b(n: number) -> number { 2 + a(n) } print(a(4 * @links));",
        Some("bank1"),
    );
    assert!(!saves_checked(&program).is_empty());
    assert_eq!(run_static(&program).printed, ["12"]);
}

#[test]
fn local_arrays_of_recursive_functions_are_saved() {
    let source = "func walk(n: number) -> number { let mut a = [n, n * 2, n * 3]; \
         if n <= 0 { 0 } else { let r = walk(n - 1); a[n % 3] += r; \
         a[0] + a[1] + a[2] } } print(walk(4 * @links));";
    let options = Options {
        memory: vec![Name::new("cell1")],
        ..Options::default()
    };
    let mut program = try_planned(source, &options, Some("bank1")).unwrap();
    let saves: Vec<(usize, u64)> = instrs(&program)
        .filter_map(|i| match i {
            Instr::Save { saved, .. } => Some((saved.arrays.len(), saved.slots(&program.arrays))),
            _ => None,
        })
        .collect();
    assert_eq!(saves, [(1, 3 + 1)]); // the array and the return address: n is undone
    assert_eq!(run_static(&program).printed, ["60"]);
    for f in program.functions.values_mut() {
        for b in f.order.clone() {
            for i in &mut f[b].instrs {
                if let Instr::Save { saved, .. } | Instr::Restore(saved) = i {
                    saved.arrays.clear();
                }
            }
        }
    }
    assert_ne!(run_static(&program).printed, ["60"]);
}

/// The parameters of a function that keep their variables, by name.
fn unchanged(program: &Program, name: &'static str) -> Vec<Name> {
    let f = function(program, name);
    f.kept_params.iter().map(|p| f[*p].hint).collect()
}

#[test]
fn parameters_passed_on_unchanged_are_not_saved() {
    // `m` is live after the call, but every call passes it on as it came (C9).
    let program = planned(
        "func walk(n: number, m: number, limit: number) -> number { if n >= limit \
         { 0 } else if n % 2 == 0 { (walk(n + 1, m, limit) * 3 + n) % m } \
         else { (walk(n + 1, m, limit) * 2 + n) % m } } \
         print(walk(0, 1000, 8 * @links));",
        Some("bank1"),
    );
    // `n` is undone (C10). Two calls, as one would be two loops (C11).
    assert_eq!(
        unchanged(&program, "walk"),
        ["n", "m", "limit"].map(Name::new)
    );
    let text = print_of(&program, "walk");
    assert_has(&text, &["save @ret"]);
    assert_eq!(count(&text, "save"), 2);
    assert_eq!(run_static(&program).printed, ["585"]);
}

#[test]
fn unchanged_parameters_follow_their_position_through_a_cycle() {
    // `m` is f's second parameter and g's first; `k` changes on the way.
    let program = planned(
        "func f(k: number, m: number) -> number { if k <= 0 { 1 } else \
         { (g(m, k) * 2 + k) % m } } \
         func g(m: number, k: number) -> number { (f(k - 1, m) + m) % 97 } \
         print(f(6 * @links, 1000));",
        Some("bank1"),
    );
    assert_eq!(unchanged(&program, "f"), [Name::new("m")]);
    assert_eq!(unchanged(&program, "g"), [Name::new("m")]);
    assert_has(&print_of(&program, "f"), &["save k.0, @ret"]);
    assert_has(&print_of(&program, "g"), &["save @ret"]);
    // g's `m` is dead after its last use, where naming would give its slot to
    // another value: it must keep it, or the caller's `m` is overwritten.
    assert_eq!(run_static(&program).printed, ["84"]);
}

#[test]
fn swapped_parameters_are_still_saved() {
    let program = planned(
        "func h(a: number, b: number, n: number) -> number { if n <= 0 \
         { a * 10 + b } else { h(b, a, n - 1) * 100 + a * 10 + b } } print(h(1, 2, 3 * @links));",
        Some("bank1"),
    );
    assert!(unchanged(&program, "h").is_empty());
    assert_has(&print_of(&program, "h"), &["save a.0, b.1, @ret"]);
    assert_eq!(run_static(&program).printed, ["21122112"]);
}

#[test]
fn calls_that_dont_recurse_save_nothing() {
    let program = planned(&large(), None);
    let strategy = function(&program, "big").strategy;
    assert_eq!(strategy.unwrap().to_string(), "address");
    assert!(program.stack.is_none());

    let program = planned(
        "func even(n: number) -> bool { if n == 0 { true } else { odd(n - 1) } } \
         func odd(n: number) -> bool { if n == 0 { false } else { even(n - 1) } } \
         print(even(10 * @links)); print(even(7 * @links));",
        None,
    );
    assert!(instrs(&program).any(|i| matches!(i, Instr::Call { tail: true, .. })));
    assert!(saves_checked(&program).is_empty());
    assert_eq!(run_static(&program).printed, ["true", "false"]);
}

#[test]
fn bounded_recursion_needs_no_overflow_check() {
    // Each frame saves only the return address; with one call it would be two loops
    // (C11). The bound counts depth(n) as n + 1
    // frames, one more than it is.
    let cases = [
        ("261", None, false), // 262 slots fit the 262 of `block`
        ("262", None, true),
        // In memory, returns live on the stack: the outermost call pushes one more
        // (C5).
        ("62", Some("cell1"), false), // 63 + 1 fit the 64 of cell1
        ("63", Some("cell1"), true),
        ("@tick", Some("cell1"), true), // no bound on the argument
    ];
    for (depth, stack, checked) in cases {
        let source = format!(
            "func depth(n: number) -> number {{ if n <= 0 {{ 0 }} else \
             if n % 2 == 0 {{ 1 + depth(n - 1) }} else {{ 2 + depth(n - 1) }} }} \
             print(depth({depth} * min(@links, 1)));"
        );
        let program = planned(&source, stack);
        let saves = saves_checked(&program);
        assert!(
            !saves.is_empty() && saves.iter().all(|c| *c == checked),
            "{depth}"
        );
        // An unchecked save asserts it fits.
        assert_eq!(run_static(&program), run(&lowered(&source)), "{depth}");
    }
}

#[test]
fn a_proved_keyed_stack_declares_only_what_it_needs() {
    let program = planned(FIB, None);
    assert_eq!(saves_checked(&program), [false, false]);
    assert_eq!(run_static(&program).printed, ["55"]);
    let (stack, storage) = (program.stack.unwrap(), program.storage.unwrap());
    let Layout::Keyed { category, .. } = stack.layout else {
        panic!("{stack:?}");
    };
    assert!(stack.capacity < storage.content[&category].len() as u64);
    assert_eq!(storage.declared.len() as u64, stack.capacity);
}

#[test]
fn no_bound_when_the_argument_can_grow() {
    let program = planned(
        "func up(n: number) -> number { if n >= 5 { 0 } else \
         if n % 2 == 0 { 1 + up(n + 1) } else { 2 + up(n + 1) } } print(up(3 * @links));",
        Some("bank1"),
    );
    assert_eq!(saves_checked(&program), [true, true]);
}

#[test]
fn deep_recursion_overflows_and_stops() {
    let source = "func depth(n: number) -> number { if n <= 0 { 0 } else \
         if n % 2 == 0 { 1 + depth(n - 1) } else { 2 + depth(n - 1) } } \
         print(depth(3)); print(depth(300 * @links));";
    assert_eq!(run(&lowered(source)).printed, ["5", "450"]);
    let after = run_static(&planned(source, None));
    assert_eq!(after.printed, ["5"]);
    assert_eq!((after.ending, after.overflow), (Ending::Stop, true));
}

#[test]
fn what_has_no_stack() {
    // One keyed array in each of the four categories.
    let full = format!(
        "let i = @tick; let mut a = [0; 3]; let mut b = [0; 3]; \
         let mut c = [0; 3]; let mut d = [0; 3]; a[i] = 1; b[i] = 2; c[i] = 3; d[i] = 4; \
         print(a[i - 1] + b[i + 1] + c[i + 2] + d[i + 3]); {FIB}"
    );
    let options = Options {
        prefer: Some(Strategy::Keyed),
        ..Options::default()
    };
    let error = try_planned(&full, &options, None).unwrap_err();
    assert_has(&error.0, &["recursive functions fib need a stack"]);

    let source = format!("let i = @tick; let mut a = [0; 3]; a[i] = 1; print(a[i + 1]); {FIB}");
    let options = Options {
        memory: vec![Name::new("cell1")],
        ..Options::default()
    };
    let error = try_planned(&source, &options, Some("cell1")).unwrap_err();
    assert_has(&error.0, &["also used for arrays"]);
}

/// A recursive call takes an array of its caller's own through the parameter's storage,
/// and only what is needed later is saved (STORAGE.md M11).
#[test]
fn a_recursive_call_takes_a_local_array() {
    let source = "func f(a: &mut Array<number, 2>, n: number) { if n > 0 { \
         let mut b = [n, n]; f(&mut b, n - 1); a[0] = b[0] + b[1]; } } \
         let mut x = [0, 0]; f(&mut x, 3 * @links); print(x[0]);";
    let program = try_planned(source, &Options::default(), None).unwrap();
    assert_eq!(run_static(&program).printed, ["7"]);
    let saved = instrs(&program).filter_map(|i| match i {
        Instr::Save { saved, .. } => Some(saved.arrays.len()),
        _ => None,
    });
    // The array of its own for `a`, and not `b`, which the call gives back.
    assert_eq!(saved.collect::<Vec<_>>(), [1]);
}

// Helper processors (C7).

#[test]
fn a_function_that_touches_the_world_stays() {
    let program = optimized(
        "link msg = message1;
         func shown(x: number) -> number { print(x); x }
         func here(x: number) -> number { x + @thisx }
         func flushed(x: number) -> number { msg.print_flush(); x }
         func pure(x: number) -> number { x * 2 }
         func outer(x: number) -> number { shown(x) }
         func takes(a: Array<number, 2>) -> number { a[0] }
         let a = [1, 2];
         print(shown(1) + here(2) + flushed(3) + pure(4 * @links) + outer(5) + takes(a));",
    );
    assert_eq!(offloadable(&program), [Name::new("pure")]);
}

/// What acts on the unit it is given may move, unless it needs what is its own
/// processor's: the text buffer, a linked block, `@unit`, the time that `wait` takes.
#[test]
fn a_function_that_acts_on_its_unit_may_move() {
    let program = optimized(
        "link msg = message1; link cell = cell1;
         func moves(u: Unit, x: number) -> number { u.move(x, x); x + u.sensor(@x) }
         func through(x: number, u: Unit) -> number { moves(u, x) + moves(u, x + 1) }
         func senses(b: Building) -> number { b.sensor(@health) + @tick }
         func prints(u: Unit) { u.stop(); print(1); }
         func flushes(u: Unit) { u.stop(); msg.print_flush(); }
         func reads(u: Unit) -> number { u.stop(); cell.read(0) }
         func waits(u: Unit) { u.stop(); wait(1); }
         func random(u: Unit) -> number { u.stop(); rand(4) }
         func here(u: Unit) -> number { u.stop(); @thisx + @links }
         func binds() { ubind @mono as m { m.stop(); } }
         func pure(x: number) -> number { x * 2 }
         ubind @flare as u {
             print(moves(u, 1), through(2, u), senses(get_link(0)), pure(@links));
             prints(u); flushes(u); print(reads(u)); waits(u); print(random(u), here(u));
         }
         binds();",
    );
    assert_eq!(offloadable(&program), [Name::new("pure")]);
    let mut found = acting(&program);
    found.sort_unstable();
    assert_eq!(found, ["moves", "senses", "through"].map(Name::new));
}

/// Three functions of 30 steps each, called in turn on `seed`, read once: every
/// argument is known at the start.
fn chain() -> String {
    let steps = |k| -> String {
        (0..30)
            .map(|j| format!("a = (a * {} + {k}) % 1009; ", 3 + j))
            .collect()
    };
    let functions: String = (0..3)
        .map(|k| {
            format!(
                "func f{k}(x: number) -> number {{ let mut a = x; {}a }}\n",
                steps(k)
            )
        })
        .collect();
    format!(
        "expose seed: number; link msg = message1;\n{functions}\
         let s = seed; print(f0(s)); print(f1(s + 1)); print(f2(s + 2));"
    )
}

fn on_helper(source: &str) -> Program {
    let mut program = optimized(source);
    let remote = Remote {
        processor: Name::new("processor1"),
        number: 1,
    };
    call_remotely(&mut program, &IndexMap::from([(Name::new("f0"), remote)]));
    verify(&program).unwrap();
    program
}

/// The calls and operations of the main program, in order, after `f0` moves to a
/// helper and the main program is scheduled before inlining.
fn scheduled_main(source: &str) -> Vec<Name> {
    let mut program = on_helper(source);
    let free = movable(&program);
    schedule(&mut program, &free);
    verify(&program).unwrap();
    let names = program.main.instrs().filter_map(|i| match i {
        Instr::Call { function, .. } => Some(*function),
        Instr::Mindustry { name, .. } => Some(*name),
        _ => None,
    });
    names.collect()
}

/// Before inlining, a call to a function that can't stop moves past a wait and the
/// prints of its result, which only fill the text buffer, but not past
/// `print_flush`: if it ran forever, what was flushed would show.
#[test]
fn a_pure_call_passes_waits_and_prints_but_not_the_world() {
    let place = |order: &[Name], name: &str| order.iter().position(|n| *n == name).unwrap();
    let source = chain();
    let order = scheduled_main(&source);
    let wait = place(&order, WAIT);
    assert!(place(&order, "f1") < wait && place(&order, "f2") < wait);

    let order = scheduled_main(&source.replace("print(f1", "msg.print_flush(); print(f1"));
    let flush = place(&order, "Building.print_flush");
    assert!(place(&order, WAIT) < place(&order, "print"));
    assert!(place(&order, "print") < flush);
    assert!(flush < place(&order, "f1") && flush < place(&order, "f2"));
}

#[test]
fn a_helper_runs_only_what_it_is_given() {
    let source = chain();
    let program = on_helper(&source);
    assert!(!is_kept(&program, "f0") && is_kept(&program, "f1"));
    assert!(program.links.contains(&Name::new("processor1")));
    assert!(!program.helper);

    let helper = helper(optimized(&source), &["f2", "f0"].map(Name::new));
    verify(&helper).unwrap();
    assert!(helper.helper && helper.links.is_empty());
    assert!(is_kept(&helper, "f0") && !is_kept(&helper, "f1") && is_kept(&helper, "f2"));
    let main = print_of(&helper, "main");
    // Its test for each number but the last, after the one for none.
    assert_eq!(count(&main, "\"mistcall\""), 3, "{main}");
    assert_has(&main, &["call f2(", "call f0(", "\"mista0\"", "\"mistr0\""]);
}
