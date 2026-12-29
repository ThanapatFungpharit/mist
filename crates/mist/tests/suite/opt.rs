//! The optimizer (OPTIMIZE.md). `opt::simplify`, `analysis::fold` and
//! `analysis::ranges` have tests of their own rules beside them.

use mist::analysis::summary::summarize;
use mist::intern::Name;
use mist::ir::verify::verify_function;
use mist::ir::*;
use mist::opt::{Context, optimize, optimize_function};
use mist_vm::{Ending, check};

use mist::ir::printer;

use crate::testing::Random;
use crate::{assert_has, assert_lacks, behavior, count, errors, lowered, optimized, print_of, run};

/// The program optimized, verified after each pass.
fn verified(source: &str) -> Program {
    let mut program = lowered(source);
    for k in 0..=program.functions.len() {
        // A pass may ask only about signatures, which don't change.
        let before = program.clone();
        let summaries = summarize(&before.functions, &before.arrays);
        let context = Context {
            arrays: &before.arrays,
            summaries: &summaries,
        };
        let is_main = k == program.functions.len();
        let f = match program.functions.get_index_mut(k) {
            Some((_, f)) => f,
            None => &mut program.main,
        };
        optimize_function(f, &context, false, |pass, f| {
            verify_function(f, &before, is_main)
                .unwrap_or_else(|e| panic!("{source}\n{pass}: {e}"));
        });
    }
    program
}

/// A function's optimized IR.
fn function(source: &str, name: &str) -> String {
    print_of(&verified(source), name)
}

fn f(source: &str) -> String {
    function(source, "f")
}

fn main_of(source: &str) -> String {
    function(source, "main")
}

// Behavior.

#[test]
fn optimization_keeps_behavior() {
    for source in behavior::programs() {
        let before = run(&lowered(&source));
        assert_eq!(run(&verified(&source)), before, "{source}");
    }
}

/// An element of an array that a call in a loop gives is selected once, before the loop:
/// it is the same element after each call (IR.md I6).
#[test]
fn elements_of_an_array_that_a_call_gives() {
    let source = "func pair(n: number) -> Array<number, 2> { [n, n * 2] } \
                  let mut n = 0; while n < 3 { n += 1; let p = pair(n); print(p[0], p[1], \" \"); }";
    let program = verified(source);
    let main = print_of(&program, "main");
    let entry = main.split("b1").next().expect("the first block");
    assert!(entry.contains("elem p.a0[1]"), "{main}");
    assert_eq!(run(&program).printed.concat(), "12 24 36 ");
}

/// An expression on some names, for an index or a value.
fn random_expression(random: &mut Random, names: &[&str], depth: usize) -> String {
    let c = random.below(12);
    if depth >= 3 || random.share() < 0.3 {
        return match random.below(4) {
            0 => c.to_string(),
            _ => random.choose(names).to_owned(),
        };
    }
    let a = random_expression(random, names, depth + 1);
    let b = random_expression(random, names, depth + 1);
    match random.below(9) {
        0 => format!("({a} + {b})"),
        1 => format!("({a} - {b})"),
        2 => format!("({a} * {c})"),
        3 => format!("({a} % {})", c + 1),
        4 => format!("floor({a} / {})", c + 1),
        5 => format!("min({a}, {b})"),
        6 => format!("max({a}, {b})"),
        7 => format!("abs({a})"),
        _ => format!("({a} * 0.5)"),
    }
}

/// A program that accesses arrays at indices known only at run time, some of
/// them out of range.
fn random_program(seed: u64) -> String {
    let random = &mut Random::new(seed);
    let names = ["u", "v", "w"];
    let k = random.choose(&[1, 2, 3, 5, 8]);
    let size = random.choose(&[3, 6, 9]);
    let mut out = format!(
        "let mut a = [1; {size}]; let mut b = [2; 12]; let mut s = 0; \
         let mut u = floor(rand(4)) * {k}; let mut v = u - 2; let mut w = u * 0.5;"
    );
    for _ in 0..4 + random.below(5) {
        let array = random.choose(&["a", "b"]);
        let i = random_expression(random, &names, 0);
        let x = random_expression(random, &names, 2);
        let name = random.choose(&names);
        let test = format!(
            "{} {} {}",
            random_expression(random, &names, 2),
            random.choose(&["<", "<=", ">", ">="]),
            random_expression(random, &names, 2)
        );
        out += &match random.below(7) {
            0 => format!(" {array}[{i}] += {x};"),
            1 => format!(" s += {array}[{i}];"),
            2 => format!(" if {test} {{ {array}[{i}] = {x}; }}"),
            3 => format!(" if {test} {{ {name} = {x}; }}"),
            4 => format!(" for q in 0..min({x}, 6) {{ {array}[{i}] += q; s += b[q]; }}"),
            5 => format!(
                " for q in 0..{size} {{ {array}[q] = {x} + q; if {test} {{ s += a[q]; }} }}"
            ),
            _ => " print(s);".to_owned(),
        };
    }
    out + " print(s); print(a[0]); print(a[2]); print(b[1]); print(b[5]);"
}

#[test]
fn random_programs_stop_and_print_the_same() {
    let mut endings = [0; 2];
    for seed in 0..600 {
        let source = random_program(seed);
        if !errors(&source).is_empty() {
            continue; // a constant index out of range
        }
        let before = run(&lowered(&source));
        assert_eq!(run(&verified(&source)), before, "{source}");
        endings[usize::from(before.ending == Ending::Stop)] += 1;
    }
    assert!(endings.iter().all(|n| *n > 50), "{endings:?}");
}

// Constants and branches.

#[test]
fn constants_fold_through_branches() {
    assert_eq!(
        main_of("let x = 2 * 3; if x > 5 { print(1); } else { print(2); }"),
        "\
func main() -> () effects {
b0:
  mindustry print(1) writes
  end
}"
    );
}

#[test]
fn match_on_a_constant_folds() {
    let text = main_of(
        "enum E { A, B, C } let e = E::B; \
         print(match e { E::A => 1, E::B => 2, E::C => 3 });",
    );
    assert_has(&text, &["print(2)"]);
    assert_lacks(&text, &["branch"]);
}

/// Both sides assign the same constant: SCCP sees through the join.
#[test]
fn a_constant_survives_a_join() {
    let text = f("func f(c: bool) -> number { let mut x = 0; \
                  if c { x = 4; } else { x = 4; } x + 1 }");
    assert_has(&text, &["return 5"]);
}

#[test]
fn a_loop_with_a_varying_value_is_kept() {
    assert_eq!(
        f("func f() -> number { let mut i = 0; while i < 10 { i += 1; } i }"),
        "\
func f() -> (number) {
b0:
  jump b1(0)
b1(i.0: number int [0, 10]):
  branch lessThan i.0, 10 ? b2 : b3
b2:
  i.1: number int [1, 10] = add i.0, 1
  jump b1(i.1)
b3:
  return i.0
}"
    );
}

#[test]
fn null_results_are_not_folded() {
    assert_has(&main_of("print(1 / 0);"), &["div 1, 0"]);
}

#[test]
fn a_jump_only_block_is_threaded_and_merged() {
    assert_eq!(
        f("func f(c: bool) { if c { print(1); } print(2); }"),
        "\
func f(c.0: bool) -> () effects {
b0:
  branch equal c.0, true ? b1 : b2
b1:
  mindustry print(1) writes
  jump b2
b2:
  mindustry print(2) writes
  return
}"
    );
}

/// `grade` of `x`, tested against its best: whether it is below 0.25 changes
/// nothing (O9).
const GRADED: &str = "
    func grade(x: number) -> number {
        if x < 0.25 { 2 } else if x < 0.75 { 1 } else { 0 }
    }
    ";

#[test]
fn a_test_that_changes_nothing_goes() {
    let program = |x: &str| {
        format!("{GRADED} let x = {x}; if grade(x) != 0 {{ print(\"bad\"); }} print(\".\");")
    };
    let base = lowered(&program("get_link(0).sensor(@health)"));
    let mut inlined = base.clone();
    mist::calls::expand(&mut inlined, true, 100);
    let text = printer::function(&inlined.main, &inlined.arrays);
    assert_eq!(count(&text, "branch"), 1, "{text}");
    // On each side of the bounds, and `null`, which reads as 0.
    for (x, printed) in [
        ("0.1", "bad."),
        ("0.25", "bad."),
        ("0.5", "bad."),
        ("0.75", "."),
        ("2", "."),
        ("1 / 0", "bad."),
        ("get_link(99).sensor(@health)", "bad."),
    ] {
        assert_eq!(
            run(&optimized(&program(x))).printed.concat(),
            printed,
            "{x}"
        );
    }
}

/// `equal` allows a tolerance, so it settles no ordered test: 0.9999999 is equal
/// to 1 and below it.
#[test]
fn a_test_for_equality_stays() {
    let source = |x: &str| {
        format!(
            "func f(x: number) {{ if x == 1 or x >= 1 {{ print(\"in\"); }} print(\".\"); }}
            f({x});"
        )
    };
    assert_eq!(count(&f(&source("1")), "branch"), 2);
    for (x, printed) in [
        ("0.9999999", "in."),
        ("1", "in."),
        ("0.9", "."),
        ("2", "in."),
    ] {
        assert_eq!(run(&optimized(&source(x))).printed.concat(), printed, "{x}");
    }
}

#[test]
fn an_endless_loop_stays() {
    let text = main_of("while true { print(1); }");
    assert_has(&text, &["print(1)"]);
    assert_lacks(&text, &["end"]);
}

/// The snapshot of @unit is kept; @copper is a true constant.
#[test]
fn changing_builtins_are_not_propagated() {
    let text = main_of("let u = @unit; let c = @copper; print(u); print(c == @copper);");
    assert_has(
        &text,
        &["builtin(@unit) reads", "print(u.0)", "print(true)"],
    );
}

#[test]
fn forwarding_blocks_with_parameters_are_threaded() {
    assert_eq!(
        f("func f(x: number) -> number { if x < 0 { 0 } else if x > 1 { 1 } else { x } }"),
        "\
func f(x.0: number) -> (number) {
b0:
  branch lessThan x.0, 0 ? b2(0) : b1
b1:
  branch greaterThan x.0, 1 ? b2(1) : b2(x.0)
b2(v1: number):
  return v1
}"
    );
}

// Identities (O4), chains of constants (O14), quotients (O16), bits (O9).

#[test]
fn identities_that_hold_for_null() {
    let text = f("func f(x: number) -> number { let a = x - x; let b = x * 0; a + b }");
    assert_has(&text, &["return 0"]);
}

/// x may be null, but arithmetic and ordered comparisons read null as 0, so
/// `x + 0` is x to them; not to a print, an equality or what a block passes on.
#[test]
fn an_identity_holds_for_null_where_only_arithmetic_reads_it() {
    let f = |body: &str| f(&format!("func f(x: number) -> number {{ {body} }}"));
    assert_lacks(&f("(x + 0) * 3"), &["add"]);
    assert_lacks(&f("(1 * x) - 3"), &["mul"]);
    assert_lacks(&f("if x + 0 < 5 { 1 } else { 2 }"), &["add"]);
    assert_has(&f("if x + 0 == 5 { 1 } else { 2 }"), &["add x.0, 0"]);
    assert_has(&f("let y = x + 0; print(y); y * 3"), &["add x.0, 0"]);
    assert_has(
        &f("let mut y = x + 0; while y > 9 { y = y / 2; } y"),
        &["add x.0, 0"],
    );
}

/// x may be null, and `null + 0` prints 0: kept. A counter can't be.
#[test]
fn identities_that_need_a_number() {
    assert_has(&f("func f(x: number) -> number { x + 0 }"), &["add x.0, 0"]);
    let text = main_of("for i in 0..3 { print(i + 0); print(i * 1); }");
    assert_lacks(&text, &["add i.0, 0", "mul"]);
}

#[test]
fn constant_chains_merge_when_exact() {
    // An integer counter's sums and products round once either way.
    let text = main_of("for i in 0..10 { print(i + 1 + 2); print(i - 4 + 1); print(i * 2 * 3); }");
    assert_has(&text, &["add i.0, 3", "add i.0, -3", "mul i.0, 6"]);
    // Multiplying by a power of two first only scales: exact for any number.
    let text = main_of("let x = rand(10); print(x * 2 * 3);");
    assert_has(&text, &["mul x.0, 6"]);
    let text = main_of("for i in 0..3 { print(i - 1 + 1); }");
    assert_has(&text, &["print(i.0)"]);
}

#[test]
fn constant_chains_that_could_round_differently_stay() {
    // Sums of a non-integer, and a power of two applied after a non-integer
    // product, could round twice where the merged step rounds once.
    let text = main_of("let x = rand(10); print(x + 1 + 2); print(x * 3 * 0.5);");
    assert_has(&text, &["add x.0, 1", "add v1, 2", "mul x.0, 3", ", 0.5"]);
    // Without a range, the value could be null or too large.
    let text = f("func f(x: number) -> number { x + 1 + 2 }");
    assert_lacks(&text, &["add x.0, 3"]);
}

/// A counter's range is within 2^53, so every step converts back to a double
/// exactly.
#[test]
fn bitwise_chains_merge_when_exact() {
    let text = main_of(
        "for i in 0..10 { print(i | 1 | 4); print(i & 7 & 13); \
         print(i ^ 3 ^ 5); print(i | -8 | 2); }",
    );
    assert_has(
        &text,
        &["or i.0, 5", "and i.0, 5", "xor i.0, 6", "or i.0, -6"],
    );
}

#[test]
fn bitwise_chains_that_could_round_differently_stay() {
    // Without a range, or past 2^53, a step's result may round.
    let text = f("func f(x: number) -> number { x | 1 | 2 }");
    assert_lacks(&text, &["or x.0, 3"]);
    let text = main_of("let x = rand(10); print(x | 1 | 9007199254740992);");
    assert_lacks(&text, &["9007199254740993"]);
    let text = main_of("let x = rand(10) * 9007199254740992; print(x | 1 | 2);");
    assert_has(&text, &[", 1\n", ", 2\n"]);
    // Different operators don't chain.
    let text = main_of("for i in 0..10 { print((i | 1) & 4); }");
    assert_has(&text, &["or i.0, 1", "and v"]);
}

#[test]
fn a_branch_on_one_shifted_bit_tests_a_mask() {
    let text = main_of(
        "let w = floor(rand(1000)); \
         if (w >> 5) & 1 == 1 { print(1); } else { print(2); } \
         if (w >> 6) & 1 == 0 { print(3); }",
    );
    assert_lacks(&text, &["shr"]);
    for (mask, test) in [(32, "notEqual"), (64, "equal")] {
        let (before, after) = text.split_once(&format!(", {mask}\n")).unwrap();
        let bit = before.lines().last().unwrap().trim();
        let bit = bit.split_once(':').unwrap().0;
        assert!(
            after.starts_with(&format!("  branch {test} {bit}, 0")),
            "{text}"
        );
    }
}

#[test]
fn a_shifted_bit_used_elsewhere_or_past_bit_52_stays() {
    // The bit is printed too, so it must stay 0 or 1 (CODEGEN.md G2).
    let text = main_of("let w = floor(rand(1000)); let b = (w >> 6) & 1; if b == 1 { print(b); }");
    assert_has(&text, &["shr w"]);
    // 2^53 is past the masks tested.
    let text = main_of("let w = floor(rand(1000)); if (w >> 53) & 1 == 1 { print(1); }");
    assert_has(&text, &["shr w"]);
}

#[test]
fn floor_of_a_quotient_is_idiv() {
    let text = main_of("let x = rand(100) - 50; print(floor(x / 3)); print(floor(x / -2.5));");
    assert_has(&text, &["idiv x.1, 3", "idiv x.1, -2.5"]);
    assert_lacks(&text, &["floor", " div "]);
    // A divisor below 1 is fine when the dividend's range can't overflow.
    let text = main_of("let x = rand(100); print(floor(x / 0.25));");
    assert_lacks(&text, &["floor"]);
    // A divisor ranged away from 0, at least 1 in magnitude.
    let text = main_of("for i in 1..5 { print(floor(rand(10) / i)); }");
    assert_has(&text, &["idiv"]);
    assert_lacks(&text, &["floor"]);
}

/// A zero divisor or an overflow stores null, whose floor prints 0 where idiv
/// keeps null.
#[test]
fn floor_of_a_quotient_that_may_be_null_stays() {
    for divisor in ["d", "0.5", "0"] {
        let text = f(&format!(
            "func f(x: number, d: number) -> number {{ floor(x / {divisor}) }}"
        ));
        assert_has(&text, &["floor"]);
        assert_lacks(&text, &["idiv"]);
    }
}

// Dead code.

#[test]
fn dead_code_is_removed() {
    let text = f("func f(x: number) -> number { let unused = x * 7; x }");
    assert_lacks(&text, &["mul"]);
    let text = main_of("let a = 1; print(a); print(a);");
    assert_eq!(count(&text, "print(1)"), 2);
}

/// An unused element read with an unknown index may stop the program (IR.md
/// §4.2), so its `elem` stays.
#[test]
fn only_an_elem_proven_in_range_is_removed() {
    let text = f("func f(a: Array<number, 3>, i: number) { let x = a[i]; }");
    assert_has(&text, &["elem"]);
    assert_lacks(&text, &["load"]);
    let text = f("func f(a: Array<number, 3>) { let x = a[1]; }");
    assert_lacks(&text, &["elem"]);
}

/// Each `if` of the unrolled loop only decides values that the next one takes, and nothing
/// takes the last ones: all go at once, however many laps there are.
#[test]
fn a_long_chain_of_unused_branches_is_removed() {
    for laps in [28, 60, 250] {
        let source = format!(
            "let mut a = @links; let mut b = 1;
             for k in 0..{laps} {{
                 a = (a * 9 + b + k) % 308;
                 if a % 3 == 0 {{ b += 4; if b > 40 {{ a += 1; }} }} else {{ b = (b * 3) % 44; }}
             }}
             print(\"done\");"
        );
        let output = mist::compile(&source, &mist::Options::default()).unwrap();
        assert_eq!(output.text.trim_end(), "print \"done\"", "{laps}");
    }
}

/// A branch stays where a way does something, ends the program, or may go on forever.
#[test]
fn branches_that_decide_something_stay() {
    for (body, kept) in [
        ("if x > 3 { print(1); } print(2);", "print(1)"),
        ("if x > 3 { stop(); } print(2);", "stop"),
        ("if x > 3 { return; } print(2);", "return"),
        ("let mut y = 1; if x > 3 { y = x; } print(y);", "print(y"),
        ("if x > 3 { let y = a[i]; } print(2);", "elem"),
        ("let mut y = x; while y > 3 { y = y * 2; } print(2);", "mul"),
        ("if x > 3 { while true { } } print(2);", "jump"),
    ] {
        let text = f(&format!(
            "func f(x: number, i: number, a: Array<number, 3>) {{ {body} }}"
        ));
        assert_has(&text, &["branch", kept]);
    }
    let text = f("func f(x: number) { let mut y = 1; if x > 3 { y = x; } print(2); }");
    assert_lacks(&text, &["branch"]);
}

// Logical operations (O18).

#[test]
fn and_or_of_bools_become_logical_operations() {
    assert_eq!(
        f("func f(p: bool, q: bool) { print(p and q); print(p or q); }"),
        "\
func f(p.0: bool, q.1: bool) -> () effects {
b0:
  v2: bool = land p.0, q.1
  mindustry print(v2) writes
  v3: bool = lor p.0, q.1
  mindustry print(v3) writes
  return
}"
    );
}

/// The outer diamond's middle now computes `land`: it stays a branch.
#[test]
fn the_inner_term_of_a_chain_becomes_a_logical_operation() {
    let text = f("func f(p: bool, q: bool, s: bool) { print(p and q and s); }");
    assert_has(&text, &["land q.1, s.2"]);
    assert_eq!(count(&text, "branch"), 1);
}

#[test]
fn short_circuit_diamonds_that_stay() {
    for source in [
        // A comparison would need an `op` of its own.
        "func f(p: bool, x: number) { print(p and x < 3); }",
        // So would a `not`.
        "func f(p: bool, q: bool) { print(not p and q); }",
        // A tested result is left to branch threading (O9).
        "func f(p: bool, q: bool) { let r = p or q; if r { print(1); } print(r); }",
        // A returned one may be tested where the function is inlined.
        "func f(p: bool, q: bool) -> bool { p and q }",
    ] {
        assert_lacks(&f(source), &["land", "lor"]);
    }
}

// Ranges and bounds checks (O10, O20).

#[test]
fn a_while_counter_gets_a_range_from_its_test() {
    let text = f("func f() -> number { let mut i = 0; while i < 10 { i += 1; } i + 0 }");
    // The range proves i.0 not null: `i + 0` is i.
    assert_has(&text, &["b1(i.0: number int [0, 10])", "return i.0"]);
}

/// x doubles until it overflows to null: no range, so `x + 0` stays.
#[test]
fn an_overflowing_value_gets_no_range() {
    let text = f("func f() -> number { let mut x = 1; while x > 0 { x = x * 2; } x + 0 }");
    assert_has(&text, &["b1(x.0: number):", "add x.0, 0"]);
}

#[test]
fn a_test_proves_an_index_in_bounds() {
    let sum = |test: &str| {
        f(&format!(
            "func f(a: Array<number, 4>) -> number {{ let mut s = 0; let mut i = 0; \
             while i {test} 4 {{ s += a[i]; i += 1; }} s }}"
        ))
    };
    // i.0 is [0, 4] at the header, [0, 3] in the body.
    assert_has(&sum("<"), &["elem a.a0[i.0] unchecked"]);
    assert_lacks(&sum("<="), &["unchecked"]);
}

/// i may be null, so it gets no range, but null reads as 0 in the tests and in
/// the index alike.
#[test]
fn a_tested_parameter_needs_no_bounds_check() {
    let text = f("func f(a: Array<number, 4>, i: number) -> number \
                  { if i >= 0 and i < 4 { a[i] } else { 0 } }");
    assert_has(&text, &["unchecked"]);
}

#[test]
fn optimizing_twice_keeps_the_checks_left() {
    let mut program = optimized("let mut a = [10, 20, 30]; let i = @time; print(a[i - 1] + a[i]);");
    let once = printer::program(&program);
    optimize(&mut program);
    assert_eq!(printer::program(&program), once);
}

// Common subexpressions and elements (§3, §4.3).

#[test]
fn common_subexpressions_are_merged() {
    let text = f(
        "func f(x: number, y: number) { print(x * y); print(y * x); print(x - y); \
                  print(y - x); }",
    );
    assert_eq!((count(&text, "mul"), count(&text, "sub")), (1, 2));
}

#[test]
fn an_element_is_selected_once() {
    assert_eq!(
        f("func f(a: &mut Array<number, 4>, i: number) -> number { a[i] += 1; a[i] }"),
        "\
func f(a.a0: [number; 4], i.0: number) -> (number) {
b0:
  v1 = elem a.a0[i.0]
  v2: number = load v1
  v3: number = add v2, 1
  store v1, v3
  return v3
}"
    );
}

#[test]
fn reads_of_changing_builtins_are_not_merged() {
    let text = main_of("let u = @unit; let v = @unit; print(u); print(v);");
    assert_eq!(count(&text, "builtin(@unit)"), 2);
}

#[test]
fn only_dominating_twins_are_merged() {
    let text = f("func f(c: bool, x: number) { if c { print(x + 1); } print(x + 1); }");
    assert_eq!(count(&text, "add"), 2);
}

// Load and store elimination (O5) and call summaries (O6).

#[test]
fn a_call_forgets_only_what_it_may_write() {
    let text = f("func peek(a: &Array<number, 2>) -> number { a[0] } \
                  func f(a: &mut Array<number, 2>) -> number \
                  { a[0] = 5; let p = peek(a); a[0] + p }");
    assert_lacks(&text, &["load"]);
    assert_has(&text, &["add 5, "]);
    let text = f("func poke(a: &mut Array<number, 2>) { a[0] = 9; } \
                  func f(a: &mut Array<number, 2>) -> number { a[0] = 5; poke(a); a[0] }");
    assert_has(&text, &["load"]);
}

#[test]
fn a_store_forgets_only_what_it_may_alias() {
    let text = f(
        "func f(a: &mut Array<number, 3>, i: number, j: number) -> number \
                  { a[i] = 1; a[j] = 2; a[i] }",
    );
    assert_has(&text, &["load"]);
    // Different constant indices never alias.
    let text = f("func f(a: &mut Array<number, 3>) -> number { a[0] = 1; a[1] = 2; a[0] }");
    assert_lacks(&text, &["load"]);
    assert_has(&text, &["return 1"]);
}

#[test]
fn an_overwritten_store_is_removed() {
    let text = f("func f(a: &mut Array<number, 3>, i: number) { a[i] = 1; a[i] = 2; }");
    assert_lacks(&text, &["store v1, 1"]);
    assert_has(&text, &["store v1, 2"]);
}

#[test]
fn only_an_array_nobody_reads_is_removed() {
    let text = main_of("let mut a = [0; 3]; a[1] = 5; print(1);");
    assert_lacks(&text, &["store", "elem"]);
    let text = f("func f(a: &mut Array<number, 3>) { a[1] = 5; }");
    assert_has(&text, &["store"]);
}

#[test]
fn calls_that_change_nothing_are_removed() {
    let text = main_of("func sq(x: number) -> number { x * x } let y = sq(3); print(1);");
    assert_lacks(&text, &["call"]);
}

#[test]
fn calls_that_might_not_come_back_are_kept() {
    for source in [
        // Might stop: the index isn't proven in range.
        "func g(a: &Array<number, 2>, i: number) -> number { a[i] } \
         let a = [1, 2]; let y = g(&a, 5); print(1);",
        // Might never return: a loop, or recursion.
        "func spin(n: number) -> number { let mut i = 0; while i < 1 { i += n; } i } \
         let y = spin(0); print(1);",
        "func down(n: number) -> number { if n > 0 { down(n + 1) } else { 0 } } \
         let y = down(1); print(1);",
        // World effects.
        "func say(x: number) -> number { print(x); x } let y = say(3); print(1);",
    ] {
        assert_has(&main_of(source), &["call"]);
    }
}

#[test]
fn summaries() {
    let program = lowered(
        "func peek(a: &Array<number, 2>) -> number { a[0] } \
         func poke(a: &mut Array<number, 2>, b: &mut Array<number, 2>) { b[0] = 1; } \
         func via(a: &mut Array<number, 2>, b: &mut Array<number, 2>) { poke(b, a); } \
         func spin(n: number) { while n > 0 { } } \
         func rec(n: number) -> number { rec(n) } ",
    );
    let found = summarize(&program.functions, &program.arrays);
    let of = |name| {
        let summary = &found[&Name::new(name)];
        (summary.writes.iter().collect::<Vec<_>>(), summary.may_stop)
    };
    assert_eq!(of("peek"), (vec![], false));
    assert_eq!(of("poke"), (vec![1], false));
    assert_eq!(of("via"), (vec![0], false));
    assert!(of("spin").1 && of("rec").1);
}

// Loops (O7, O8).

#[test]
fn invariant_code_leaves_the_loop() {
    assert_eq!(
        f(
            "func f(a: Array<number, 4>, n: number) -> number { let mut s = 0; \
           for i in 0..4 { s += a[1] + n * n; } s }"
        ),
        "\
func f(a.a0: [number; 4], n.0: number) -> (number) {
b0:
  v1 = elem a.a0[1] unchecked
  v2: number = load v1
  v3: number = mul n.0, n.0
  v4: number = add v2, v3
  jump b1(0, 0)
b1(i.5: number int [0, 4], s.6: number):
  branch lessThan i.5, 4 ? b2 : b3
b2:
  s.7: number = add s.6, v4
  i.8: number int [1, 4] = add i.5, 1
  jump b1(i.8, s.7)
b3:
  return s.6
}"
    );
}

#[test]
fn what_may_stop_or_change_stays_in_the_loop() {
    let body = |source: &str| f(source).split_once("b2:").unwrap().1.to_owned();
    // a[k] might stop; the loop might run zero times.
    let text = body(
        "func f(a: Array<number, 4>, n: number, k: number) -> number { let mut s = 0; \
         for i in 0..n { s += a[k]; } s }",
    );
    assert_has(&text, &["elem a.a0[k.1]"]);
    let text = body(
        "func f(a: &mut Array<number, 3>) -> number { let mut s = 0; \
         for i in 0..3 { s += a[1]; a[i] = 7; } s }",
    );
    assert_has(&text, &["load"]);
}

#[test]
fn a_multiply_by_the_counter_is_strength_reduced() {
    assert_eq!(
        main_of("for i in 0..10 { print(i * 3); }"),
        "\
func main() -> () effects {
b0:
  jump b1(0)
b1(i*3.0: number int [0, 32]):
  branch lessThan i*3.0, 30 ? b2 : b3
b2:
  mindustry print(i*3.0) writes
  i*3.1: number int [3, 32] = add i*3.0, 3
  jump b1(i*3.1)
b3:
  end
}"
    );
    // A negative factor flips the test.
    let text = main_of("for i in 2..7 { print(i * -2); }");
    assert_has(&text, &["branch greaterThan i*-2.0, -14"]);
    assert_lacks(&text, &["mul"]);
}

#[test]
fn a_counter_used_elsewhere_is_not_reduced() {
    for source in [
        "func f() { for i in 0..4 { print(i * 3); print(i); } }",
        "func f() -> number { let mut i = 0; while i < 10 { print(i * 3); i += 1; } i }",
        "func f(c: bool) -> number { let mut i = 0; while i < 10 \
         { print(i * 3); i += 1; if c { return i; } } 0 }",
    ] {
        assert_has(&f(source), &["mul"]);
    }
}

// Dead stores to whole arrays (O5): unread elements, overwritten arrays.

fn stores(program: &Program, name: &str) -> usize {
    let f = program.each_function().find(|f| f.name == name).unwrap();
    f.instrs()
        .filter(|i| matches!(i, Instr::Store { .. }))
        .count()
}

/// Checks that an optimized program prints what it should, and returns the
/// stores left in its entry function.
#[track_caller]
fn assert_prints(source: &str, printed: &[&str]) -> usize {
    assert_eq!(run(&lowered(source)).printed, printed, "{source}");
    let program = verified(source);
    let after = run(&program);
    assert_eq!(
        (&after.printed[..], after.ending),
        (
            &printed.iter().map(|s| (*s).into()).collect::<Vec<_>>()[..],
            Ending::End
        ),
        "{source}"
    );
    stores(&program, "main")
}

/// `T` is 0, unknown to the compiler.
fn with_t(source: &str) -> String {
    source.replace('T', "floor(rand(3) * 0)")
}

#[test]
fn dead_array_stores_are_removed() {
    let cases: &[(&str, &[&str], usize)] = &[
        // Only a[2] and a[5] are read: the other initial stores go.
        (
            "let mut a = [7; 9]; a[2] += T; print(a[2] + a[5]);",
            &["14"],
            2,
        ),
        // Written by a loop over every index before any read.
        (
            "let mut a = [7; 9]; for i in 0..9 { a[i] = i * i; } print(a[T] + a[8]);",
            &["64"],
            1,
        ),
        // ...also when the covering loop is inside another loop.
        (
            "let mut a = [7; 9]; let mut s = 0; for r in 0..3 { \
             for i in 0..9 { a[i] = i + r; } s += a[T + r]; } print(s);",
            &["6"],
            1,
        ),
        // One loop may cover several arrays.
        (
            "let mut a = [7; 9]; let mut b = [8; 9]; \
             for i in 0..9 { a[i] = i; b[i] = i * i; } print(a[T + 3] + b[T + 4]);",
            &["19"],
            2,
        ),
        // A store nothing reads before the program ends.
        ("let mut a = [7; 9]; print(a[T]); a[T] = 1;", &["7"], 9),
    ];
    for (source, printed, most) in cases {
        assert!(assert_prints(&with_t(source), printed) <= *most, "{source}");
    }
}

#[test]
fn array_stores_that_may_be_read_stay() {
    let cases: &[(&str, &[&str])] = &[
        // Read at a run-time index: every element may be read.
        ("let mut a = [7; 9]; a[2] += 1; print(a[T]);", &["7"]),
        // The loop reads before it writes.
        (
            "let mut a = [7; 9]; for i in 0..9 { a[i] = a[i] + i; } print(a[T + 1]);",
            &["8"],
        ),
        // The loop may leave early.
        (
            "let mut a = [7; 9]; for i in 0..9 { if i == T + 4 { break; } a[i] = i; } \
             print(a[8]);",
            &["7"],
        ),
        // Not every iteration stores.
        (
            "let mut a = [7; 9]; for i in 0..9 { if i != T { a[i] = i; } } \
             print(a[0] + a[1] + a[2]);",
            &["10"],
        ),
        // Doesn't start at 0, stops short, or skips some.
        (
            "let mut a = [7; 9]; for i in 1..9 { a[i] = i; } print(a[T]);",
            &["7"],
        ),
        (
            "let mut a = [7; 9]; for i in 0..8 { a[i] = i; } print(a[T + 8]);",
            &["7"],
        ),
        (
            "let mut a = [7; 4]; a[2] = T + 5; let mut i = 0; \
             while i < 4 { a[i] = 1; i += 1.5; } print(a[T + 2]);",
            &["5"],
        ),
        // Read between the stores and the loop.
        (
            "let mut a = [7; 9]; print(a[T]); for i in 0..9 { a[i] = i; } print(a[T]);",
            &["7", "0"],
        ),
        // Read on one path to the loop.
        (
            "let mut a = [7; 9]; if T == 0 { print(a[T]); } \
             for i in 0..9 { a[i] = i; } print(a[T]);",
            &["7", "0"],
        ),
        // Stored to an element other than a[i].
        (
            "let mut a = [7; 9]; for i in 0..9 { a[8 - i] = i; } print(a[T]);",
            &["8"],
        ),
        // Passed to a function that reads it.
        (
            "func f(a: &Array<number, 9>) -> number { a[4] } let mut a = [7; 9]; print(f(&a)); \
             for i in 0..9 { a[i] = i; } print(a[T]);",
            &["7", "0"],
        ),
    ];
    for (source, printed) in cases {
        assert_prints(&with_t(source), printed);
    }
}

/// An index loaded from an array whose value is known is that value: a store
/// at it isn't overwritten on the next iteration, where it is another number.
#[test]
fn a_forwarded_index_changes_around_a_loop() {
    assert_prints(
        "func at(n: number) -> number { if n == 0 { 2 } else { (n + 2) % 4 } } \
         let mut a = [0; 4]; let mut t = [0; 2]; let mut n = 0; \
         while true { \
             t[0] = at(n); let x = t[0]; a[x] = 1; if n >= 3 { break; } \
             print(a[2]); a[x] = 2; n += 1; \
         }",
        &["1", "2", "2"],
    );
}

// Dead stores across blocks: a store is removed when, on every path from it,
// its element is written again, or the function's own array is gone, before
// anything could read it. Only load and store elimination runs, so the
// functions keep their parameters and branches.

/// How many of `f`'s stores the pass alone removes from a program that prints
/// `printed` when `f` is called with 0 to 3.
#[track_caller]
fn removed_stores(source: &str, printed: &[&str]) -> usize {
    let source = format!("{source} for k in 0..4 {{ print(f(k)); }}");
    let mut program = lowered(&source);
    assert_eq!(run(&program).printed, printed, "{source}");
    let before = stores(&program, "f");
    let (_, lse) = mist::opt::passes(false)
        .find(|(name, _)| *name == "lse")
        .unwrap();
    let arrays = program.arrays.clone();
    let context = Context {
        arrays: &arrays,
        summaries: &Default::default(),
    };
    for f in program.each_function_mut() {
        lse(f, &context);
    }
    verify(&program).unwrap();
    assert_eq!(run(&program).printed, printed, "{source}");
    before - stores(&program, "f")
}

#[test]
fn dead_stores_across_blocks_are_removed() {
    let cases: &[(&str, &[&str])] = &[
        // Both arms of the branch store a[0] again: the initial 0 and the 1
        // go.
        (
            "func f(t: number) -> number { let mut a = [0; 3]; a[0] = 1; \
             if t > 1 { a[0] = t; } else { a[0] = 2 * t; } \
             return a[0] + a[floor(t % 3)]; }",
            &["0", "2", "2", "6"],
        ),
        // Overwritten after the join, past a block that doesn't touch it.
        (
            "func f(t: number) -> number { let mut a = [0; 3]; let mut s = 0; \
             a[1] = t; if t > 1 { s = 10; } a[1] = s + t; \
             return a[1] + a[floor(t % 3)]; }",
            &["0", "2", "12", "13"],
        ),
        // Overwritten on one path; on the other the function returns, and its
        // own array is gone.
        (
            "func f(t: number) -> number { let mut a = [0; 3]; a[0] = 1; \
             if t > 1 { a[0] = t; return a[0] + a[floor(t % 3)]; } return t; }",
            &["0", "1", "2", "6"],
        ),
    ];
    for (source, printed) in cases {
        assert_eq!(removed_stores(source, printed), 2, "{source}");
    }
}

#[test]
fn stores_that_may_be_read_across_blocks_stay() {
    let cases: &[(&str, &[&str], usize)] = &[
        // Only one arm stores a[0] again: the 1 is read on the other path.
        (
            "func f(t: number) -> number { let mut a = [0; 3]; a[0] = 1; \
             if t > 1 { a[0] = t; } return a[0] + a[floor(t % 3)]; }",
            &["2", "1", "2", "6"],
            1,
        ),
        // Read in between, on one path (at a run-time index, so that the load
        // isn't forwarded).
        (
            "func f(t: number) -> number { let mut a = [0; 3]; let mut s = 0; \
             a[0] = t; if t > 1 { s = a[floor(t % 2)]; } a[0] = 5; \
             return s + a[floor(t % 3)]; }",
            &["5", "0", "2", "5"],
            1,
        ),
        // A parameter: the caller sees the last store, copied out.
        (
            "func g(a: &mut Array<number, 3>, t: number) { a[0] = t; \
             if t > 1 { a[0] = 2 * t; } } \
             func f(t: number) -> number { let mut a = [0; 3]; g(&mut a, t); return a[0]; }",
            &["0", "1", "4", "6"],
            0,
        ),
        // Returned: the caller reads it.
        (
            "func h(t: number) -> Array<number, 3> { let mut a = [0; 3]; \
             a[1] = t; if t > 1 { a[2] = t; } return a; } \
             func f(t: number) -> number { let a = h(t); return a[1] + a[2]; }",
            &["0", "1", "4", "6"],
            0,
        ),
        // Stored on every iteration, but the last one's is read after the
        // loop; a store of the same index on the next iteration is another
        // element, a[i] holding the next number. No load reads a[4]'s initial
        // 0.
        (
            "func f(t: number) -> number { let mut a = [0; 5]; \
             for i in 0..t { a[i] = i + 1; a[0] = i; } \
             return a[0] + a[1] + a[2] + a[3]; }",
            &["0", "0", "3", "7"],
            1,
        ),
    ];
    for (source, printed, most) in cases {
        assert!(removed_stores(source, printed) <= *most, "{source}");
    }
}

// Copying loops and joins (O12, O13, O19).

/// Loops whose names trade places (O19), and what they print. `n` is 1,
/// unknown to the compiler.
const SHIFTING: &[(&str, &str)] = &[
    (
        "let mut a = n * 3600; let mut b = n * 96; \
         while b != 0 { let t = a % b; a = b; b = t; } print(a);",
        "48",
    ),
    // Three in turn; the loop may end in any of the copies.
    (
        "let mut a = 0; let mut b = 0; let mut c = 1; \
         for i in 0..n + 10 { let t = a + b + c; a = b; b = c; c = t; } \
         print(a); print(\" \"); print(b); print(\" \"); print(c);",
        "149 274 504",
    ),
    // A swap, with a way out in the middle.
    (
        "let mut a = n * 7; let mut b = a + 1; let mut s = 0; \
         while true { s = s * 2 + a; if s > 500 { break; } \
         let t = a; a = b; b = t; } print(s); print(\" \"); print(a);",
        "931 7",
    ),
];

#[test]
fn a_shifting_loop_is_repeated() {
    for (source, printed) in SHIFTING {
        let mut program = optimized(&format!("let n = floor(rand(1)) + 1; {source}"));
        assert_eq!(run(&program).printed.concat(), *printed, "{source}");
        assert!(
            mist::opt::repeat_shifting(&mut program.main, 400, false) > 0,
            "{source}"
        );
        verify(&program).unwrap();
        assert_eq!(run(&program).printed.concat(), *printed, "{source}");
        optimize(&mut program);
        assert_eq!(run(&program).printed.concat(), *printed, "{source}");
    }
}

/// Copies keep behavior, whatever the budget, and the IR valid.
#[test]
fn copying_loops_and_joins_keeps_behavior() {
    use mist::opt::{duplicate_joins, repeat_shifting, unroll};
    let mut added = [0; 2];
    for source in behavior::programs() {
        let mut program = optimized(&source);
        let before = run(&program);
        for budget in [40, 400] {
            for f in program.each_function_mut() {
                added[0] += unroll(f, budget);
                added[1] += duplicate_joins(f, budget);
                repeat_shifting(f, budget, true);
            }
            verify(&program).unwrap_or_else(|e| panic!("{source}: {e}"));
            assert_eq!(run(&program), before, "{source}");
            optimize(&mut program);
            assert_eq!(run(&program), before, "{source}");
        }
    }
    assert!(added.iter().all(|n| *n > 0), "{added:?}");
}

#[test]
fn an_unrolled_loop_is_gone() {
    let mut program = optimized("for i in 0..4 { print(i * @time); }");
    assert!(mist::opt::unroll(&mut program.main, 5) == 0); // no room
    assert!(mist::opt::unroll(&mut program.main, 100) > 0);
    optimize(&mut program);
    let text = print_of(&program, "main");
    assert_lacks(&text, &["branch", "jump"]);
    assert_eq!(count(&text, "print("), 4);
}

// What constants decide, run while compiling (O24).

/// Checks what the compiled program prints, and gives its MLOG.
#[track_caller]
fn folded(source: &str, printed: &str) -> String {
    assert_eq!(run(&lowered(source)).printed.concat(), printed, "{source}");
    let compiled = mist::compile_program(source, &mist::Options::default()).unwrap();
    let text = compiled.output.text.clone();
    let ran = mist_vm::emulate(&text, check::options(&compiled.program, &compiled.output));
    let ran = ran.unwrap();
    // A bool is a number in MLOG.
    assert_eq!(ran.printed.concat(), printed, "{text}");
    text
}

const FIB: &str = "func fib(n: number) -> number \
                   { if n < 2 { n } else { fib(n - 1) + fib(n - 2) } } ";

/// A sieve is worked out while compiling, though the loop that prints after it isn't.
#[test]
fn a_table_is_filled_before_a_loop_that_cannot_run() {
    let source = "let mut a = [false; 600]; \
         for i in 2..sqrt(600) { if a[i] { continue; } \
         let mut j = i * i; while j < 600 { a[j] = true; j += i; } } \
         for i in 2..600 { if not a[i] { print(i); print(\" \"); } }";
    let is_prime = |n: &u32| (2..*n).all(|d| !n.is_multiple_of(d));
    let primes: String = (2..600).filter(is_prime).map(|n| format!("{n} ")).collect();
    let text = folded(source, &primes);
    assert!(!text.contains("op or"), "{text}");
}

/// The loop after the call isn't known, and what the call gave is kept.
#[test]
fn a_call_on_constants_runs_before_a_loop_that_cannot() {
    let source = format!(
        "expose seed: number; {FIB}let s = seed; let a = fib(15);
         for k in 0..(s + 3) {{ print(k); }} print(a);"
    );
    let mut program = lowered(&source);
    mist::opt::optimize(&mut program);
    assert!(
        !program
            .main
            .instrs()
            .any(|i| matches!(i, Instr::Call { .. }))
    );
    assert_eq!(run(&program).printed.concat(), "012610");
}

#[test]
fn calls_on_constants_run_while_compiling() {
    let cases = [
        (format!("{FIB}print(fib(15));"), "610"),
        (
            "func even(n: number) -> number { if n == 0 { 1 } else { odd(n - 1) } } \
             func odd(n: number) -> number { if n == 0 { 0 } else { even(n - 1) } } \
             print(even(30) + 1);"
                .into(),
            "2",
        ),
        (
            "let mut c = [true; 1000]; let mut n = 0; for i in 2..1000 { if c[i] { n += 1; \
             let mut j = i * i; while j < 1000 { c[j] = false; j += i; } } } print(n);"
                .into(),
            "168",
        ),
    ];
    for (source, printed) in cases {
        assert_eq!(folded(&source, printed), format!("print {printed}\n"));
    }
}

/// The array is constant once sorted: only the element read is chosen in the game.
#[test]
fn an_array_that_constants_fill_is_a_table() {
    let sorted = folded(
        "func sort(a: &mut Array<number, 7>, lo: number, hi: number) { \
         if hi - lo < 2 { return; } let mid = floor((lo + hi) / 2); \
         sort(a, lo, mid); sort(a, mid, hi); let b = copy(a); \
         let mut i = lo; let mut j = mid; for k in lo..hi { \
         if j >= hi or i < mid and b[i] <= b[j] { a[k] = b[i]; i += 1; } \
         else { a[k] = b[j]; j += 1; } } } \
         let mut x = [5, 2, 9, 1, 7, 3, 8]; sort(&mut x, 0, 7); print(x[(@links + 2) % 7]);",
        "5",
    );
    assert!(sorted.lines().count() <= 6, "{sorted}");
    let squares = folded(
        "let mut a = [0; 300]; for i in 0..300 { a[i] = i * i % 1000; } print(a[@links + 200]);",
        "401",
    );
    assert!(squares.lines().count() <= 20, "{squares}");
}

/// A call that does more than compute stays, and so does the order of what the world sees.
#[test]
fn what_a_call_prints_stays() {
    let source = "func down(n: number) -> number { print(n); \
                  if n == 0 { 0 } else { n + down(n - 1) } } print(\"a\", down(3));";
    assert_has(&print_of(&optimized(source), "main"), &["call down(3)"]);
    folded(source, "3210a6");
    let between = format!("{FIB}print(fib(9)); print(\" \"); print(fib(@links)); print(fib(8));");
    folded(&between, "34 121");
}

/// Recursion that never ends isn't followed forever: the call stays, and stops where the
/// stack is full.
#[test]
fn endless_recursion_on_constants_still_compiles() {
    let source = "func down(n: number) -> number { if n == 0.5 { 1 } else { down(n - 1) + down(n - 1) } } \
                  print(\"a\"); print(down(3));";
    let program = optimized(source);
    assert_has(&print_of(&program, "main"), &["call down(3)"]);
    let compiled = mist::compile_program(source, &mist::Options::default()).unwrap();
    let options = check::options(&compiled.program, &compiled.output);
    let ran = mist_vm::emulate(&compiled.output.text, options).unwrap();
    assert_eq!(
        (ran.printed.concat().as_str(), ran.ending),
        ("a", Ending::Stop)
    );
}

/// An index out of range stops the program where it did, after what it printed.
#[test]
fn an_index_out_of_range_in_a_constant_call_still_stops() {
    let source = "func pick(a: &Array<number, 3>, n: number) -> number \
                  { if n > 5 { a[n] } else { pick(a, n + 1) } } \
                  print(\"a\"); let t = [1, 2, 3]; print(pick(&t, 1)); print(\"b\");";
    let before = run(&lowered(source));
    assert_eq!(
        (before.printed.concat().as_str(), before.ending),
        ("a", Ending::Stop)
    );
    assert_eq!(run(&optimized(source)), before);
    let compiled = mist::compile_program(source, &mist::Options::default()).unwrap();
    let options = check::options(&compiled.program, &compiled.output);
    let ran = mist_vm::emulate(&compiled.output.text, options).unwrap();
    assert_eq!(
        (ran.printed.concat().as_str(), ran.ending),
        ("a", Ending::Stop)
    );
}
