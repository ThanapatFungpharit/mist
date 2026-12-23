//! Storage selection (STORAGE.md).

use mist::analysis::names::{color, name_values};
use mist::calls::plan_calls;
use mist::content;
use mist::intern::Name;
use mist::ir::*;
use mist::storage::{Options, Strategy, Tables, select_storage};
use mist_vm::interpreter::VariableNames;
use mist_vm::{Outcome, interpret, interpreter};
use rustc_hash::FxHashSet;

use crate::{
    assert_has, assert_lacks, behavior, count, layout_of, lowered, optimized, print_of, run,
};

/// A function whose result nothing is known about.
const DYNAMIC: &str = "func f(i: number) -> number { i } ";

fn memory(blocks: &[&'static str]) -> Options {
    Options {
        memory: blocks.iter().map(|b| Name::new(*b)).collect(),
        ..Options::default()
    }
}

/// Memory that holds numbers only, as before build 160.
fn numbers_only(options: Options) -> Options {
    Options {
        memory_keeps_object: false,
        ..options
    }
}

fn prefer(strategy: Strategy, options: Options) -> Options {
    Options {
        prefer: Some(strategy),
        ..options
    }
}

/// The program after selection.
#[track_caller]
fn selected(source: &str, options: &Options) -> Program {
    let mut program = optimized(source);
    select_storage(&mut program, options).unwrap_or_else(|e| panic!("{source}: {e}"));
    verify(&program).unwrap_or_else(|e| panic!("{source}: {e}"));
    program
}

/// The same for a program with [`DYNAMIC`]'s `f`.
#[track_caller]
fn dynamic(source: &str, options: &Options) -> Program {
    selected(&format!("{DYNAMIC}{source}"), options)
}

fn main_of(program: &Program) -> String {
    print_of(program, "main")
}

fn at(block: &'static str, base: u64) -> Layout {
    let block = Name::new(block);
    Layout::Memory { block, base }
}

fn keyed(category: &'static str, base: u64) -> Layout {
    let category = Name::new(category);
    Layout::Keyed { category, base }
}

fn is_memory(layout: &Layout) -> bool {
    matches!(layout, Layout::Memory { .. })
}

fn is_keyed(layout: &Layout) -> bool {
    matches!(layout, Layout::Keyed { .. })
}

// Behavior is kept, whatever the strategy (M3–M5).

fn configs() -> Vec<Options> {
    let both = || memory(&["cell1", "bank1"]);
    let tables = || Options {
        tables: Some(Tables::Both),
        ..Options::default()
    };
    let packed = |options| Options {
        pack: true,
        ..options
    };
    vec![
        Options::default(),
        both(),
        prefer(Strategy::Scalar, Options::default()),
        prefer(Strategy::Memory, both()),
        prefer(Strategy::Keyed, Options::default()),
        // Every bool array packed: its words keyed, then in memory.
        packed(Options::default()),
        packed(memory(&["bank1"])),
        // Experimental tables (§5.7), wherever they are possible.
        prefer(Strategy::Table, tables()),
        prefer(Strategy::Hybrid, tables()),
        prefer(Strategy::Spanned, memory(&["cell1", "cell2", "cell3"])),
        // A jump table at each access that gains by it (§5.9).
        Options {
            split: 900,
            ..Options::default()
        },
        Options {
            split: 900,
            branches: false,
            ..both()
        },
    ]
}

/// Storage selection, then call planning: a recursive function's local arrays
/// live in storage shared by its activations, so they need the saves of call
/// planning (CALLS.md §6).
fn planned(source: &str, options: &Options) -> Program {
    let mut program = selected(source, options);
    plan_calls(&mut program, None).unwrap_or_else(|e| panic!("{source}: {e}"));
    verify(&program).unwrap_or_else(|e| panic!("{source}: {e}"));
    program
}

/// The variable of each value.
pub fn variables(program: &Program) -> VariableNames {
    let functions = [&program.main]
        .into_iter()
        .chain(program.functions.values());
    (functions.zip(name_values(program).into_values()))
        .flat_map(|(f, names)| {
            let names = names.into_iter().enumerate();
            names.filter_map(|(v, name)| Some(((f.name, ValueId::from(v)), name?)))
        })
        .collect()
}

/// What the program does with each value in its variable.
fn run_named(program: &Program, names: &VariableNames) -> Outcome {
    let options = interpreter::Options {
        names: Some(names),
        ..Default::default()
    };
    interpret(program, &options)
}

/// The same behavior, or a stop on a full stack after the same output: a keyed
/// stack has few slots (CALLS.md C6).
fn is_same_or_overflow(after: &Outcome, before: &Outcome) -> bool {
    after == before || after.overflow && before.printed.starts_with(&after.printed)
}

/// Each value also lives in its named variable: a name shared by two values that
/// are live at once would change what the program prints (M7).
#[test]
fn storage_and_names_keep_behavior() {
    let mut programs = behavior::programs();
    programs.extend(
        [
            "let mut a = [0; 3]; let i = f(1); a[i] += 5; print(a[f(1)]);",
            "let mut a = [0, 1, 2]; let i = f(1); a[i] = a[f(2)] * 2 + a[i]; print(a[f(1)]);",
        ]
        .map(|p| format!("{DYNAMIC}{p}")),
    );
    let configs = configs();
    for source in programs {
        let before = run(&lowered(&source));
        for (k, options) in configs.iter().enumerate() {
            let program = planned(&source, options);
            let after = run(&program);
            assert!(
                is_same_or_overflow(&after, &before),
                "{source}\nwith {k}: {after:?}, not {before:?}"
            );
            let after = run_named(&program, &variables(&program));
            assert!(
                is_same_or_overflow(&after, &before),
                "{source}\nnamed, with {k}: {after:?}, not {before:?}"
            );
        }
    }
}

#[test]
fn an_unknown_game_version() {
    let options = Options {
        version: "0".to_owned(),
        ..Options::default()
    };
    let error = select_storage(&mut optimized("print(1);"), &options).unwrap_err();
    assert!(
        error.0.contains("no content table for game version"),
        "{error}"
    );
}

// Moves (M1).

#[test]
fn a_whole_array_move_is_merged() {
    let program = dynamic(
        "let a = [1, 2, 3]; let mut b = a; b[f(0)] = 9; print(b[0] + b[f(1)]);",
        &Options::default(),
    );
    assert_lacks(&main_of(&program), &["copy_array"]);
    assert_eq!(run(&program).printed, ["11"]);
}

#[test]
fn a_sub_array_copy_is_written_in_place() {
    let program = dynamic(
        "let mut g = [[1, 2], [3, 4]]; let i = f(1); g[i] = [5, 6]; print(g[1][0]);",
        &memory(&["cell1"]),
    );
    assert_lacks(&main_of(&program), &["copy_array"]);
    assert_eq!(run(&program).printed, ["5"]);
}

// Choosing a strategy (M6).

#[test]
fn constant_indices_are_scalarized() {
    let program = selected(
        "func bump(a: &mut Array<number, 3>) { a[0] += 1; a[2] += 1; } \
         let mut a = [1, 2, 3]; bump(&mut a); bump(&mut a); print(a[0] + a[2]);",
        &Options::default(),
    );
    assert!(matches!(layout_of(&program, "a"), Layout::Scalar(_)));
    let main = main_of(&program);
    assert_has(&main, &["slot a.a0, 2"]);
    assert_lacks(&main, &["elem"]);
}

const TWO_ACCESSES: &str = "let mut a = [0; 3]; a[f(1)] = 5; print(a[f(2)]);";

#[test]
fn memory_is_used_when_given() {
    let program = dynamic(TWO_ACCESSES, &memory(&["cell1"]));
    assert_eq!(layout_of(&program, "a"), at("cell1", 0));
    assert_has(&main_of(&program), &["address cell1"]);
}

#[test]
fn keyed_without_memory() {
    let program = dynamic(TWO_ACCESSES, &Options::default());
    assert!(is_keyed(&layout_of(&program, "a")));
    // `block`, the largest category, holds `a[0]` in its first name.
    let parts = [
        "key \"graphite-press\"",
        "mindustry lookup(",
        "mindustry sensor(",
    ];
    assert_has(&main_of(&program), &parts);
}

#[test]
fn a_value_that_may_be_null_goes_in_memory_only_if_it_keeps_objects() {
    let source = "let mut a = [0; 3]; a[f(1)] = 1 / f(0); print(a[f(1)]);";
    let cell = memory(&["cell1"]);
    assert!(is_memory(&layout_of(&dynamic(source, &cell), "a")));
    let program = dynamic(source, &numbers_only(cell));
    assert!(is_keyed(&layout_of(&program, "a")));
}

#[test]
fn strings_go_in_memory_only_if_it_keeps_any_value() {
    let source =
        "let mut s = [\"a\", \"b\", \"c\"]; s[f(1)] = \"z\"; print(s[f(1)]); print(s[f(2)]);";
    let cell = memory(&["cell1"]);
    let kept = dynamic(source, &cell);
    assert!(is_memory(&layout_of(&kept, "s")));
    let program = dynamic(source, &numbers_only(cell));
    assert!(is_keyed(&layout_of(&program, "s")));
    for p in [kept, program] {
        assert_eq!(run(&p).printed, ["z", "c"]);
    }
}

#[test]
fn bools_and_enums_go_in_memory() {
    let program = dynamic(
        "enum E { A, B } let mut e = [E::A; 2]; let mut b = [true; 2]; \
         e[f(1)] = E::B; b[f(0)] = false; print(e[f(1)] == E::B); print(b[f(0)]);",
        &memory(&["cell1"]),
    );
    let layouts = [layout_of(&program, "e"), layout_of(&program, "b")];
    let expected = [at("cell1", 0), at("cell1", 2)];
    assert!(expected.iter().all(|x| layouts.contains(x)), "{layouts:?}");
}

#[test]
fn full_memory_overflows_to_keys() {
    let program = dynamic(
        "let mut a = [0; 40]; let mut b = [1; 20]; let mut c = [2; 10]; \
         a[f(1)] = 1; b[f(1)] = 2; c[f(1)] = 3; print(a[f(1)] + b[f(1)] + c[f(1)]);",
        &memory(&["cell1"]),
    );
    assert_eq!(layout_of(&program, "a"), at("cell1", 0));
    assert_eq!(layout_of(&program, "b"), at("cell1", 40));
    assert!(is_keyed(&layout_of(&program, "c")));
}

#[test]
fn keyed_arrays_share_a_category_when_they_run_out() {
    // Only `block` (262 names) holds 100: `a` and `b` share it.
    let program = dynamic(
        "let mut a = [1; 100]; let mut b = [2; 100]; let mut c = [3; 50]; let i = f(3); \
         a[i] = 10; b[i] = 20; c[i] = 30; print(a[f(0)] + b[f(1)] + c[f(2)]);",
        &Options::default(),
    );
    let layouts = ["a", "b", "c"].map(|a| layout_of(&program, a));
    for expected in [keyed("block", 0), keyed("block", 100), keyed("unit", 0)] {
        assert!(layouts.contains(&expected), "{layouts:?}");
    }
    assert_eq!(program.storage.unwrap().declared.len(), 250);
}

#[test]
fn the_array_used_most_has_base_0() {
    let program = selected(
        "let x = @links; let mut a = [1; 130]; let mut b = [2; 130]; \
         for i in 0..3 do { a[(x + i) % 130] += i; } \
         for i in 0..40 do { b[(x * i) % 130] += i; } \
         print(a[(x + 1) % 130]); print(\" \"); print(b[(x * 2) % 130]);",
        &Options::default(),
    );
    assert_eq!(layout_of(&program, "b"), keyed("block", 0));
    assert_eq!(layout_of(&program, "a"), keyed("block", 130));
}

#[test]
fn arrays_of_different_sizes_fill_a_category() {
    // 200 and 60 fit the 262 blocks together, though not twice 200; `unit` is
    // too small for 60.
    let program = dynamic(
        "let mut a = [1; 200]; let mut b = [2; 60]; let i = f(3); \
         a[i] = 10; b[i] = 20; print(a[f(0)] + b[f(1)]);",
        &Options::default(),
    );
    let layouts = (layout_of(&program, "a"), layout_of(&program, "b"));
    let expected = [
        (keyed("block", 0), keyed("block", 200)),
        (keyed("block", 60), keyed("block", 0)),
    ];
    assert!(expected.contains(&layouts), "{layouts:?}");
}

const TWO_OF_130: &str = "let mut a = [1; 130]; let mut b = [2; 130]; \
     a[f(1)] = 3; b[f(2)] = 4; print(a[f(3)] + b[f(4)]);";

/// The strings the program reads its indices from.
fn index_strings(program: &Program) -> Vec<Vec<u16>> {
    let instrs = program.each_function().flat_map(Function::instrs);
    let codes = instrs.filter_map(|i| match i {
        Instr::TextRead { codes, .. } => Some(codes.to_vec()),
        _ => None,
    });
    codes.collect()
}

#[test]
fn an_unproven_index_off_base_0_reads_a_string() {
    // One read gives the content index, truncated, and null past the ends.
    let program = dynamic(TWO_OF_130, &Options::default());
    let indices: Vec<u16> = (130..260).collect();
    assert_eq!(index_strings(&program), [indices.clone(), indices]);
}

#[test]
fn old_builds_add_the_base() {
    let program = dynamic(TWO_OF_130, &numbers_only(Options::default()));
    let layouts = ["a", "b"].map(|a| layout_of(&program, a));
    assert!(layouts.contains(&keyed("block", 130)), "{layouts:?}");
    assert!(index_strings(&program).is_empty());
}

#[test]
fn an_array_that_is_only_checked_needs_no_storage() {
    let program = selected(
        "func f(i: number) { let mut a = [0; 30]; a[i] = 1; print(a[i]); } f(3);",
        &Options::default(),
    );
    assert_eq!(
        print_of(&program, "f"),
        "func f(i.0: number) -> () effects {\n\
         b0:\n  \
           check i.0, 30\n  \
           mindustry print(1) writes\n  \
           return\n\
         }"
    );
}

#[test]
fn an_index_is_truncated_only_where_it_must_be() {
    let cell = memory(&["cell1"]);
    // Combined with another index, a fractional index is truncated first.
    let program = dynamic(
        "let mut a = [[0, 0, 0], [0, 0, 0]]; a[f(1)][f(0)] = 5; print(a[f(1)][f(2)]);",
        &cell,
    );
    assert_has(&main_of(&program), &["or "]);
    // Alone, it goes straight into `read`, `write` or `lookup`, which truncate it
    // the same way.
    for options in [&cell, &Options::default()] {
        assert_lacks(&main_of(&dynamic(TWO_ACCESSES, options)), &["or "]);
    }
    let program = selected(
        "let mut a = [0; 4]; for i in 0..4 do { a[i] = i; } print(a[2]);",
        &cell,
    );
    assert_lacks(&main_of(&program), &["or ", "check"]);
}

#[test]
fn what_no_storage_fits() {
    let large = "func g(i: number) -> number { let mut b = [0; 900]; b[i] = i; b[0] }";
    // 900 elements are past the table fallback's 800 (§5.7).
    let both = format!(
        "func f(i: number) {{ let mut a = [0; 300]; a[i] = 1; print(a[i]); }} f(3); {large}"
    );
    let swapped = "func f(a: &Array<number, 2>, b: &Array<number, 2>, n: number) -> number \
        { if n > 0 then { f(b, a, n - 1) } else { a[0] } } \
        let x = [1, 2]; let y = [3, 4]; print(f(&x, &y, 3));";
    let cases: [(&str, Options, &[&str]); 4] = [
        (
            &both,
            Options::default(),
            &[
                "no storage fits array 'b'",
                "more keys than a content category has",
            ],
        ),
        (
            large,
            memory(&["cell1"]),
            &["900 elements don't fit a memory block"],
        ),
        (
            swapped,
            Options::default(),
            &["'f' is recursive and is passed different arrays"],
        ),
        (
            "print(1);",
            memory(&["switch1"]),
            &["must start with 'cell'"],
        ),
    ];
    for (source, options, parts) in cases {
        let error = select_storage(&mut optimized(source), &options).unwrap_err();
        assert_has(&error.0, parts);
    }
}

// Arrays across calls (M2).

const INC: &str = "func inc(a: &mut Array<number, 2>, i: number) { a[i] += 1; } ";

#[test]
fn a_parameter_with_one_argument_shares_its_layout() {
    let program = dynamic(
        &format!("{INC}let mut x = [1, 2]; inc(&mut x, f(0)); print(x[0]);"),
        &Options::default(),
    );
    assert_eq!(layout_of(&program, "a"), layout_of(&program, "x"));
    assert_lacks(&main_of(&program), &["copy_array"]);
}

/// How often an array of `from` is copied to one of `to`, by first letter.
fn copies(text: &str, to: &[char], from: &[char]) -> usize {
    let copies = text
        .lines()
        .filter_map(|l| l.trim().strip_prefix("copy_array "));
    copies
        .filter(|l| {
            let (dest, src) = l.split_once(", ").unwrap();
            dest.starts_with(to) && src.starts_with(from)
        })
        .count()
}

#[test]
fn a_parameter_with_several_arguments_copies_in_and_out() {
    let program = dynamic(
        &format!(
            "{INC}let mut x = [1, 2]; let mut y = [3, 4]; inc(&mut x, f(0)); inc(&mut y, f(1)); \
             print(x[0] + y[1]);"
        ),
        &Options::default(),
    );
    let main = main_of(&program);
    assert_eq!(copies(&main, &['a'], &['x', 'y']), 2, "{main}");
    assert_eq!(copies(&main, &['x', 'y'], &['a']), 2, "{main}");
}

#[test]
fn a_read_only_parameter_isnt_copied_out() {
    let program = selected(
        "func sum(a: &Array<number, 2>) -> number { a[0] + a[1] } \
         let x = [1, 2]; let y = [5, 6]; print(sum(&x) + sum(&y));",
        &Options::default(),
    );
    let main = main_of(&program);
    assert_eq!(copies(&main, &['a'], &['x', 'y']), 2, "{main}");
    assert_eq!(copies(&main, &['x', 'y'], &['a']), 0, "{main}");
}

#[test]
fn an_array_passed_on_through_a_parameter_shares_its_layout() {
    // `get` receives `x` directly and `b`, which is `x` passed on by `twice`:
    // both are the same array, so nothing is copied (M2).
    let program = dynamic(
        "func get(a: &Array<number, 4>, i: number) -> number { a[i] * 2 + a[3 - i] } \
         func twice(b: &Array<number, 4>, i: number) -> number \
         { get(b, i) + get(b, i + 1) + b[i] } \
         let x = [1, 2, 3, 4]; print(get(&x, f(0)) + twice(&x, f(1)));",
        &Options::default(),
    );
    let layouts = ["a", "b", "x"].map(|a| layout_of(&program, a));
    assert!(layouts.iter().all(|l| *l == layouts[0]), "{layouts:?}");
    assert_lacks(&printer::program(&program), &["copy_array"]);
}

// The IR after selection (M3).

#[test]
fn a_dominated_bounds_check_is_dropped() {
    // One check of `p` against 5 covers both of its arrays, and `q`'s check
    // against 4 (for `c`) covers its later one against 5 (for `b`).
    let program = dynamic(
        "let mut a = [0; 5]; let mut b = [1, 2, 3, 4, 5]; let c = [7, 8, 9, 1]; \
         let p = f(1); let q = f(2); a[p] = b[p] + c[q]; b[q] = a[p]; print(a[0] + b[1]);",
        &Options::default(),
    );
    let main = main_of(&program);
    let checks = main.lines().filter_map(|l| l.trim().strip_prefix("check "));
    let mut checks: Vec<(char, &str)> = checks
        .map(|l| (l.chars().next().unwrap(), l.split_once(", ").unwrap().1))
        .collect();
    checks.sort_unstable();
    assert_eq!(checks, [('p', "5"), ('q', "4")]);
}

#[test]
fn an_elem_after_selection_is_rejected() {
    let mut program = dynamic(TWO_ACCESSES, &Options::default());
    let hint = |a: ArrayId| program.arrays[a].hint == "a";
    let array = (0..program.arrays.len())
        .map(ArrayId::from)
        .find(|a| hint(*a));
    let main = &mut program.main;
    let elem = Instr::Elem {
        dest: main.new_value(Scalar::ElemRef),
        array: array.unwrap(),
        indices: vec![Operand::number(0)],
        checked: true,
        is_unsafe: false,
    };
    let entry = main.entry();
    main[entry].instrs.insert(0, elem);
    let error = verify(&program).unwrap_err();
    assert_has(&error.to_string(), &["elem after storage selection"]);
}

#[test]
#[should_panic(expected = "already selected")]
fn selection_runs_once() {
    let mut program = selected("print(1);", &Options::default());
    let _ = select_storage(&mut program, &Options::default());
}

#[test]
fn a_write_to_an_undeclared_key_is_lost() {
    // As in MLOG (DOCS §5.5).
    let mut program = selected("print(1);", &Options::default());
    let main = &mut program.main;
    let elem = main.new_value(Scalar::ElemRef);
    let x = main.new_value(Scalar::Number);
    let instrs = [
        Instr::Key {
            dest: elem,
            name: Const::Str(Name::new("sand")).into(),
            array: None,
        },
        Instr::Store {
            elem,
            value: Operand::number(7),
        },
        Instr::Load { dest: x, elem },
        Instr::Mindustry {
            dests: vec![],
            name: Name::new("print"),
            args: vec![x.into()],
            effect: Effect::Writes,
        },
    ];
    let entry = main.entry();
    main[entry].instrs.splice(0..0, instrs);
    assert_eq!(run(&program).printed, ["null", "1"]);
}

#[test]
fn arrays_are_numbered_in_program_order() {
    let program = selected(
        "let mut a = [0; 4]; let mut b = [0; 4]; let mut c = [0; 4]; let i = @tick % 4; \
         c[i] = 1; a[i] = 2; b[i] = 3; let j = @tick % 4; print(a[j] + b[j] + c[j]);",
        &memory(&["cell1"]),
    );
    let layouts = ["a", "b", "c"].map(|a| layout_of(&program, a));
    assert_eq!(layouts, [at("cell1", 0), at("cell1", 4), at("cell1", 8)]);
}

// Names (M7).

#[test]
fn a_run_with_names_catches_a_bad_allocation() {
    let source = "func f(x: number, y: number) -> number { x - y } print(f(5, 2));";
    let program = planned(source, &Options::default());
    let mut names = variables(&program);
    assert_eq!(run_named(&program, &names).printed, ["3"]);
    names.values_mut().for_each(|n| *n = Name::new("_same"));
    assert_ne!(run_named(&program, &names).printed, ["3"]);
}

/// How many slots the values of `f` take.
fn slot_count(f: &Function) -> usize {
    let slots: FxHashSet<usize> = color(f).into_iter().flatten().collect();
    slots.len()
}

#[test]
fn names_are_generated_and_reused() {
    let program = planned(
        "func f(a: number) -> number { let b = a * 2; let c = b + 1; let d = c * c; d - 1 }",
        &Options::default(),
    );
    let content = content::load(content::DEFAULT_VERSION).unwrap();
    for name in name_values(&program).values().flatten().flatten() {
        assert!(name.starts_with("_v"), "{name}");
        assert!(
            !content
                .categories
                .values()
                .any(|names| names.contains(name))
        );
    }
    // a, b, c, d and the result: never more than two live at once.
    assert!(slot_count(&program.functions[&Name::new("f")]) <= 2);
}

#[test]
fn functions_that_cant_be_active_together_share_names() {
    let program = selected(
        "func a(x: number) { print(x * @tick); print(x); } \
         func b(y: number) { print(y * @tick); print(y); } \
         func c(z: number) { a(z); b(z + 1); a(z * @tick); b(z * 3); print(z * @tick); } \
         c(1); c(@tick); a(4); b(@tick); a(5); b(6);",
        &Options::default(),
    );
    let names = name_values(&program);
    let used = |f: &'static str| -> FxHashSet<Name> {
        names[&Name::new(f)].iter().flatten().copied().collect()
    };
    let [a, b, c] = ["a", "b", "c"].map(used);
    assert!(!a.is_disjoint(&b)); // siblings share
    assert!(c.is_disjoint(&a) && c.is_disjoint(&b)); // `c` is active during both
}

#[test]
fn loop_variables_share_their_parameters_names() {
    let program = planned(
        "func f(n: number) -> number { let mut s = 0; let mut i = 0; \
         while i < n do { s += i; i += 1; } s }",
        &Options::default(),
    );
    let f = &program.functions[&Name::new("f")];
    let slots = color(f);
    // The values passed around the loop take their parameters' slots: no copy is
    // needed on the back edge.
    let mut passed = 0;
    for (b, block) in f.each_block().filter(|(b, _)| *b != f.entry()) {
        for edge in block.terminator.edges() {
            for (p, x) in f[edge.target].params.iter().zip(&edge.args) {
                let x = x.value().unwrap();
                assert_eq!(slots[p.index()], slots[x.index()], "from {b:?}");
                passed += 1;
            }
        }
    }
    assert_eq!(passed, 2);
    assert_eq!(count(&print_of(&program, "f"), "jump"), 2);
}
