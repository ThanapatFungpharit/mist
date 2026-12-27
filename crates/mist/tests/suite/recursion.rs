//! Recursion: what is undone after a call or runs as two loops instead of using the stack
//! (CALLS.md C10, C11), and arrays that recursive functions take, keep and return (CALLS.md
//! §6, STORAGE.md §3).

use mist::Options;
use mist::calls::room_for_calls;
use mist::driver::{Compiled, compile_program};
use mist::intern::Name;
use mist::ir::*;
use mist_vm::{Ending, Outcome, check, emulate};

use rayon::prelude::*;

use crate::testing::Random;
use crate::{layout_of, lowered, print_of, run};

/// Programs, and what each prints.
pub const PRINTED: &[(&str, &str)] = &[
    // What it returns is saved while it still needs it.
    (
        "func f(n: number) -> Array<number, 3> { let mut a = [n; 3]; if n > 0 { let b = f(n - 1); a[0] += b[0]; } a } print(f(3)[0]);",
        "6",
    ),
    // A local array lent to a function that enters this one again.
    (
        "func f(n: number) { let mut b = [n; 3]; b[1] = floor(rand(0)); g(&b, n); } func g(a: &Array<number, 3>, n: number) { if n > 0 { f(n - 1); } print(a[0]); } f(3);",
        "0123",
    ),
    (
        "func f(a: &mut Array<number, 3>, n: number) { a[n] += 1; if n > 0 { f(a, n - 1); } a[n] *= 2; } let mut x = [1, 2, 3]; f(&mut x, 2); print(x[0], x[1], x[2]);",
        "468",
    ),
    // A local array in the place of the parameter, which is used after.
    (
        "func f(a: &Array<number, 3>, n: number) -> number { let b = [a[1], a[2], a[0] + n]; if n > 0 { f(&b, n - 1) + a[0] } else { a[1] } } print(f(&[1, 2, 3], 2));",
        "6",
    ),
    // Several results, one of them made in the return.
    (
        "func f(n: number) -> Array<number, 3> { let mut a = [n; 3]; if n > 0 { let b = f(n - 1); a[0] += b[floor(rand(0))]; a[floor(rand(0)) + 1] += b[2]; } if n == 2 { return [9, 8, a[0]]; } a } let x = f(3); print(x[0], \" \", x[1], \" \", x[2]);",
        "12 6 3",
    ),
    (
        "func sort<const N>(a: &mut Array<number, N>, lo: number, hi: number) { if hi - lo < 2 { return; } let mid = floor((lo + hi) / 2); sort(a, lo, mid); sort(a, mid, hi); let b = copy(a); let mut i = lo; let mut j = mid; for k in lo..hi { if j >= hi or i < mid and b[i] <= b[j] { a[k] = b[i]; i += 1; } else { a[k] = b[j]; j += 1; } } } let mut x = [5, 2, 9, 1, 7, 3, 8]; sort(&mut x, 0, 7); for v in x { print(v); }",
        "1235789",
    ),
    // Two parameters that change places, both written.
    (
        "func f(a: &mut Array<number, 2>, b: &mut Array<number, 2>, n: number) -> number { a[n % 2] += 1; b[0] += a[1]; if n > 0 { let r = f(b, a, n - 1); a[1] += r; r + b[0] } else { a[0] } } let mut x = [1, 2]; let mut y = [3, 4]; print(f(&mut x, &mut y, 3), \" \", x[0], \" \", x[1], \" \", y[0], \" \", y[1]);",
        "45 9 49 12 28",
    ),
    // Two functions that change the arrays of each other.
    (
        "func even(a: &mut Array<number, 3>, n: number) -> number { if n == 0 { return a[0]; } let mut b = [n, a[1], 1]; let r = odd(&mut b, n - 1); a[2] += b[2]; r * 10 + b[1] + a[2] } func odd(a: &mut Array<number, 3>, n: number) -> number { if n == 0 { return a[1]; } let mut c = copy(a); c[1] += n; let r = even(&mut c, n - 1); a[2] = c[2] + a[0]; a[1] += c[1]; r + a[1] } let mut x = [1, 2, 3]; print(even(&mut x, 5), \" \", x[0], x[1], x[2]);",
        "10702 1214",
    ),
    // Copies of what each call was given.
    (
        "func go(used: &Array<bool, 3>, order: &Array<number, 3>, n: number) -> number { if n == 3 { print(order[0], order[1], order[2], \" \"); return 1; } let mut count = 0; for i in 0..3 { if used[i] { continue; } let mut u = copy(used); let mut o = copy(order); u[i] = true; o[n] = i; count += go(&u, &o, n + 1); } count } print(go(&[false, false, false], &[0, 0, 0], 0));",
        "012 021 102 120 201 210 6",
    ),
    // Two calls that each give an array.
    (
        "func tree(n: number) -> Array<number, 3> { if n < 1 { return [1, 0, 0]; } let a = tree(n - 1); let b = tree(n - 2); [a[0] + b[0], a[1] + 1, b[2] + n] } let t = tree(5); print(t[0], \" \", t[1], \" \", t[2]);",
        "13 5 9",
    ),
    // In a struct.
    (
        "struct Node { at: Array<number, 2>, n: number } func walk(p: Node) -> number { if p.n == 0 { return p.at[0] * 10 + p.at[1]; } let q = Node { at: [p.at[1], p.at[0] + p.n], n: p.n - 1 }; walk(q) + p.at[floor(rand(0))] } print(walk(Node { at: [1, 2], n: 4 }));",
        "89",
    ),
    // A map that every call shares, and a list of its own.
    (
        "func f(m: &mut Map<number, number, 6>, n: number) -> number { if n < 2 { return n; } if m.has(n) { return m.get_or(n, 0); } let mut own: Vec<number, 4> = Vec::new(); own.push(f(m, n - 1)); own.push(f(m, n - 2)); let r = own[0] + own[1]; m.set(n, r); r } let mut m: Map<number, number, 6> = Map::new(); print(f(&mut m, 7), \" \", m.len);",
        "13 6",
    ),
];

/// Recursion on numbers known only at run time, and what each prints: with effects before,
/// between and after the calls, steps up and down, fractions, and calls in a loop.
const NUMBERS: &[(&str, &str)] = &[
    // An element whose index is another call's by the time it is used again.
    (
        "func f(a: &mut Array<number, 3>, n: number) { a[n] += @links; if n > 0 { f(a, n - 1); } a[n] *= 2; } let mut x = [@links, 2, 3]; f(&mut x, 2 * @links); print(x[0], x[1], x[2]);",
        "468",
    ),
    (
        "func show(n: number) { print(n); if n > 0 { show(n - 1); print(n * 2); } print(\",\"); } show(5 * @links);",
        "543210,2,4,6,8,10,",
    ),
    (
        "func fact(n: number) -> number { if n <= 1 { 1 } else { n * fact(n - 1) } } print(fact(9 * @links)); print(\" \"); print(fact(floor(rand(1)) + 12));",
        "362880 479001600",
    ),
    (
        "func sum(n: number) -> number { if n == 0 { 0 } else { n + sum(n - 1) } } let k = @links * 3 + 40; print(sum(k) - k * (k + 1) / 2);",
        "0",
    ),
    (
        "func sum(a: &Array<number, 6>, i: number) -> number { if i >= 6 { 0 } else { a[i] * 2 + sum(a, i + 1) } } let mut a = [1, 2, 3, 4, 5, 6]; a[2] = @links; print(sum(&a, 0)); a[1] = @links; print(sum(&a, @links * 0));",
        "3836",
    ),
    (
        "func depth(n: number) -> number { if n <= 0 { 0 } else { 1 + depth(n - 1) } } print(depth(2.5 * @links)); print(\" \"); print(depth(30 * @links));",
        "3 30",
    ),
    (
        "func f(n: number, limit: number) -> number { if n >= limit { return n; } print(n); let r = f(n + 2, limit); print(\"<\", n); r + n } print(\"=\", f(@links, 9));",
        "1357<7<5<3<1=25",
    ),
    (
        "func f(n: number) -> number { if n < -3 { 0 } else { f(n - 1) * 3 + n } } print(floor(f(0.1 * @links) * 10000 + 0.5)); print(\" \"); print(floor(f(0.7 * @links) * 10000 + 0.5));",
        "-980000 -740000",
    ),
    (
        "func f(n: number) -> number { if n < -2 { n } else { f(n - 1) + f(n - 1) * 0.5 + n } } print(floor(f(0.1 * @links) * 10000 + 0.5), \" \", floor(f(0.7 * @links) * 10000 + 0.5));",
        "-153125 -104375",
    ),
    (
        "func f(n: number) -> number { if n < 1 { n } else { f(n / 2) + f(n - 1) * 0.5 + n } } print(f(6.3 * @links), \" \", f(7 * @links));",
        "23.534375 27.3828125",
    ),
    (
        "func t(n: number, k: number) -> number { if n <= 0 { return k; } let a = t(n - 1, k + 1); let b = t(n - 1, k + 2); let c = t(n - 1, k); (a * 3 + b * 5 + c + n) % 1009 } print(t(5 * @links, 1));",
        "416",
    ),
    (
        "func show(n: number, d: number) { if n <= 0 { print(\".\"); return; } show(n - 1, d + 1); print(n, \":\", d, \" \"); show(n - 1, d + 1); print(\"/\"); } show(4 * @links, 0);",
        ".1:3 ./2:2 .1:3 .//3:1 .1:3 ./2:2 .1:3 .///4:0 .1:3 ./2:2 .1:3 .//3:1 .1:3 ./2:2 .1:3 .////",
    ),
    (
        "func hanoi(n: number, from: number, to: number, via: number) -> number { if n == 0 { 0 } else { hanoi(n - 1, from, via, to) + (from * 3 + to) % 5 + hanoi(n - 1, via, to, from) } } print(hanoi(8 * @links, 1, 3, 2));",
        "344",
    ),
    (
        "func choose(n: number, k: number) -> number { if k == 0 or k == n { 1 } else { choose(n - 1, k - 1) + choose(n - 1, k) } } print(choose(10 * @links, 4));",
        "210",
    ),
    (
        "func g(n: number, k: number) -> number { if n <= 0 { return k; } let x = n * k + 1; if n % 2 == 0 { let a = g(n - 1, k + 1); let y = x + a; let b = g(n - 2, k); a + b * 2 + y } else { let a = g(n - 1, k); let b = g(n - 2, k + 2); a - b + x } } print(g(9 * @links, 2));",
        "1031",
    ),
    (
        "func perms(d: number, used: number) -> number { if d == 0 { return 1; } let mut s = 0; for i in 0..4 { if (used >> i) & 1 == 0 { s += perms(d - 1, used | (1 << i)); } } s } print(perms(4 * @links, 0));",
        "24",
    ),
    (
        "func inner(n: number) -> number { if n <= 1 { 1 } else { (inner(n - 1) + inner(n - 2) + n) % 1000 } } func outer(n: number, m: number) -> number { if n <= 0 { m } else { let a = inner(n + 3) + n; let b = outer(n - 1, m); let c = inner(n + 2); (a * b + c + outer(n - 2, m + 1)) % 997 } } print(outer(7 * @links, 3));",
        "542",
    ),
    (
        "func walk(n: number, depth: number) -> number { if depth == 0 { return n % 7; } let l = walk(n * 2, depth - 1); let r = walk(n * 2 + 1, depth - 1); max(l, r) + n % 3 } print(walk(@links, 7));",
        "18",
    ),
    (
        "func digits(n: number, base: number) { if n >= base { digits(div_floor(n, base), base); } print(n % base); } digits(1234 * @links, 10); print(\" \"); digits(255 * @links, 2);",
        "1234 11111111",
    ),
    (
        "func pow(b: number, e: number) -> number { if e == 0 { return 1; } let h = pow(b, floor(e / 2)); if e % 2 == 0 { h * h } else { h * h * b } } print(pow(3, 13 * @links));",
        "1594323",
    ),
];

/// Before storage selection, and in the MLOG: by itself, and with the stack and the
/// arrays in memory.
#[test]
fn recursion_prints_the_same() {
    let in_memory = Options {
        stack: Some(Name::new("bank1")),
        memory: vec![Name::new("bank2")],
        ..Options::default()
    };
    let small = Options {
        prefer_size: true,
        ..Options::default()
    };
    for (source, printed) in PRINTED.iter().chain(NUMBERS) {
        let program = lowered(source);
        assert_eq!(run(&program).printed.concat(), *printed, "{source}");
        for options in [&Options::default(), &in_memory, &small] {
            let made = compile_program(source, options).unwrap_or_else(|e| panic!("{source}: {e}"));
            let done = emulate(
                &made.output.text,
                check::options(&made.program, &made.output),
            )
            .unwrap();
            let said = done.printed.concat();
            assert_eq!(
                said, *printed,
                "{source}\n{options:?}\n{}",
                made.output.text
            );
        }
    }
}

/// Where arrays could be keyed in every content category, one is left for the stack
/// (CALLS.md C6).
#[test]
fn the_stack_gets_a_category() {
    let source = "func f(n: number, i: number) -> number { if n < 1 { return i; } \
         let r = f(n - 1, i); r + f(n - 2, i) } \
         let i = floor(rand(0)) + 1; let mut a = [0; 11]; let mut b = [0; 11]; let mut c = [0; 11]; \
         let mut d = [0; 11]; for k in 0..90 { a[(k * i) % 11] += k; b[(k * i * 2) % 11] += k; \
         c[(k * i * 3) % 11] += k; d[(k * i * 4) % 11] += k; } \
         print(a[i], \" \", b[i], \" \", c[i], \" \", d[i], \" \", f(4, i));";
    let program = lowered(source);
    let made = compile_program(source, &Options::default()).unwrap_or_else(|e| panic!("{e}"));
    let done = emulate(
        &made.output.text,
        check::options(&made.program, &made.output),
    )
    .unwrap();
    assert_eq!(done.printed, run(&program).printed);
}

/// Permutations: each call keeps two arrays that are indexed at run time.
const PERMUTATIONS: &str = "\
func perm(used: Array<bool, 4>, order: Array<number, 4>, n: number, k: number) -> number {
    if n == 4 { print(order[0], order[1], order[2], order[3], \" \"); return 1; }
    let mut count = 0;
    for i in 0..4 {
        if used[(i + k) % 4] { continue; }
        let mut u = copy(&used);
        let mut o = copy(&order);
        u[(i + k) % 4] = true;
        o[(n + k) % 4] = i;
        count += perm(u, o, n + 1, k);
    }
    count
}
print(perm([false; 4], [0; 4], 0, @links - 1));
";

/// A recursion of unknown depth beside arrays of three lengths, indexed at run time.
fn beside_arrays(sizes: [u32; 3], call: &str) -> String {
    let [a, b, c] = sizes;
    format!(
        "func f(n: number, by: number) -> number {{ if n < 1 {{ return 1; }} \
         let r = f(n - by, by); r + f(n - by * 2, by) * n }} \
         let i = @tick % 7; let mut a = [0; {a}]; let mut b = [0; {b}]; let mut c = [0; {c}]; \
         for k in 0..40 {{ a[(k * i) % {a}] += k; b[(k * i) % {b}] += k; c[(k * i) % {c}] += k; }} \
         print(a[i], \" \", b[i], \" \", c[i], \" \", {call});"
    )
}

/// The program as compiled with the default options, and what it does.
#[track_caller]
fn made_keyed(source: &str) -> (Compiled, Outcome) {
    let made = compile_program(source, &Options::default()).unwrap_or_else(|e| panic!("{e}"));
    let options = check::options(&made.program, &made.output);
    let done = emulate(&made.output.text, options).unwrap();
    (made, done)
}

/// The category and the slots of a keyed stack.
#[track_caller]
fn keyed_stack(program: &Program) -> (Name, u64) {
    match program.stack.as_ref().expect("a stack") {
        Stack {
            layout: Layout::Keyed { category, .. },
            capacity,
        } => (*category, *capacity),
        stack => panic!("{stack:?}"),
    }
}

/// Arrays take the smallest categories that hold them, and the stack the largest
/// (CALLS.md C6): with the least one, this program stopped at its first call.
#[test]
fn arrays_leave_the_stack_the_largest_category() {
    let (made, done) = made_keyed(PERMUTATIONS);
    assert_eq!(keyed_stack(&made.program), (Name::new("block"), 262));
    assert_eq!(done.ending, Ending::End);
    assert_eq!(
        done.printed.concat(),
        "0123 0132 0213 0231 0312 0321 1023 1032 1203 1230 1302 1320 \
         2013 2031 2103 2130 2301 2310 3012 3021 3102 3120 3201 3210 24"
    );
    assert!(
        made.output.warnings.is_empty(),
        "{:?}",
        made.output.warnings
    );
}

/// Where a large array takes the largest category and others the next ones, two of them
/// share one, for a stack that holds more than a few calls.
#[test]
fn a_small_stack_takes_a_category_from_arrays() {
    let source = beside_arrays([100, 15, 15], "f(9, @links)");
    let (program, _, in_memory) = made(&source);
    assert!(program.stack.is_some());
    let (made, done) = made_keyed(&source);
    let (category, slots) = keyed_stack(&made.program);
    assert!(slots > 11, "{category}, {slots}");
    assert_eq!(done, in_memory);
    assert_eq!(done.ending, Ending::End);
}

/// The compiler says so where the stack holds only a few calls all the same.
#[test]
fn a_stack_for_few_calls_is_warned_about() {
    let source = "func f(n: number, by: number) -> Array<number, 40> { \
         let mut a = [n; 40]; if n > 0 { let b = f(n - by, by); a[(n * by) % 40] += b[n]; } a } \
         print(f(2, @links)[@links]);";
    let (made, done) = made_keyed(source);
    // Its two arrays only fit `block` together. A call saves one of them, `n` and its
    // return address.
    assert_eq!(keyed_stack(&made.program), (Name::new("unit"), 56));
    assert_eq!(room_for_calls(&made.program), Some(56 / 42));
    assert_eq!(done.ending, Ending::Stop);
    assert_eq!(
        made.output.warnings,
        [
            "the stack holds only 1 call(s) inside each other, and the program stops where it \
          needs more: give it a memory block with --stack (CALLS.md C6)"
        ]
    );
    for source in [
        crate::codegen::FIB,
        &beside_arrays([3, 3, 3], "f(4, @links)"),
    ] {
        let (made, _) = made_keyed(source);
        assert!(
            made.output.warnings.is_empty(),
            "{:?}",
            made.output.warnings
        );
    }
}

/// With a memory block for the stack, or none at all, arrays are keyed as in any program.
#[test]
fn arrays_make_room_only_for_a_keyed_stack() {
    let category = |program: &Program, hint| match layout_of(program, hint) {
        Layout::Keyed { category, .. } => category,
        layout => panic!("{layout:?}"),
    };
    let (program, ..) = made(&beside_arrays([10, 9, 8], "f(9, @links)"));
    assert_eq!(category(&program, "a"), "block");
    let (made, _) = made_keyed(&beside_arrays([10, 9, 8], "1"));
    assert_eq!(category(&made.program, "a"), "block");
    let (made, _) = made_keyed(&beside_arrays([10, 9, 8], "f(9, @links)"));
    assert_eq!(category(&made.program, "a"), "liquid");
    assert_eq!(keyed_stack(&made.program), (Name::new("block"), 262));
}

/// The program as compiled, with its stack in memory, and what it does.
fn made(source: &str) -> (Program, String, Outcome) {
    let options = Options {
        stack: Some(Name::new("bank1")),
        ..Options::default()
    };
    let made = compile_program(source, &options).unwrap_or_else(|e| panic!("{source}: {e}"));
    let options = check::options(&made.program, &made.output);
    let done = emulate(&made.output.text, options).unwrap();
    (made.program, made.output.text, done)
}

/// What each `save` of the program keeps: its values, and the steps undone.
fn saves(program: &Program) -> Vec<(usize, Vec<i64>)> {
    let instrs = program.each_function().flat_map(Function::instrs);
    let saved = instrs.filter_map(|i| match i {
        Instr::Save { saved, .. } => Some(saved),
        _ => None,
    });
    let steps = |saved: &Saved| saved.undone.iter().map(|(_, by)| *by).collect();
    saved.map(|s| (s.values.len(), steps(s))).collect()
}

/// One call that isn't a tail call needs no stack where what follows it can be computed
/// again (C11), so nothing limits how deep it goes.
#[test]
fn one_call_becomes_two_loops() {
    for (source, printed) in [
        (
            "func fact(n: number) -> number { if n <= 1 { 1 } else { n * fact(n - 1) } } \
             print(fact(10 * @links));",
            "3628800",
        ),
        (
            "func sum(n: number) -> number { if n <= 0 { 0 } else { n + sum(n - 1) } } \
             print(sum(5000 * @links));",
            "12502500",
        ),
        // Nothing is needed after the call: only how deep it was is counted, for any `n`.
        (
            "func depth(n: number) -> number { if n <= 0 { 0 } else { 1 + depth(n - 1) } } \
             print(depth(2.5 * @links));",
            "3",
        ),
        (
            "func show(n: number) { print(n); if n > 0 { show(n - 1); print(n * 2); } } \
             show(3 * @links);",
            "3210246",
        ),
    ] {
        assert_eq!(run(&lowered(source)).printed.concat(), printed, "{source}");
        let (program, text, done) = made(source);
        assert!(program.stack.is_none(), "{source}\n{text}");
        assert_eq!(
            (done.printed.concat().as_str(), done.ending),
            (printed, Ending::End)
        );
    }
}

/// As with a tail call (C3), a recursion that never ends goes on without a stack to fill.
#[test]
fn two_loops_that_never_end_go_on() {
    let (program, _, done) = made(
        "func down(n: number) -> number { if n == 0.5 { 1 } else { 1 + down(n - 1) } } \
         print(\"a\"); print(down(3 * @links));",
    );
    assert!(program.stack.is_none());
    assert_eq!(
        (done.printed.concat().as_str(), done.ending),
        ("a", Ending::Timeout)
    );
}

/// A local array or a value from the world can't be computed again: the stack keeps it.
#[test]
fn what_two_loops_cant_compute_again_is_saved() {
    for source in [
        "func f(n: number) -> number { if n <= 0 { return 0; } let x = rand(1); f(n - 1) + x } \
         print(f(4 * @links) >= 0);",
        "func f(n: number) -> number { if n <= 0 { return 0; } let mut a = [n, 1, 2]; \
         a[floor(rand(1))] += 1; f(n - 1) + a[floor(rand(1))] } print(f(4 * @links));",
        // A half can't be told from what it is the half of.
        "func f(n: number) -> number { if n < 1 { 0 } else { n + f(n / 3) } } \
         print(f(10 * @links));",
    ] {
        let (program, _, done) = made(source);
        assert!(program.stack.is_some(), "{source}");
        assert_eq!(done.printed.concat(), checked(source), "{source}");
    }
}

/// What the interpreter prints before any optimization, a `bool` as MLOG shows it.
fn checked(source: &str) -> String {
    let printed = run(&lowered(source)).printed.concat();
    printed.replace("true", "1").replace("false", "0")
}

const FIB: &str =
    "func fib(n: number) -> number { if n < 2 { n } else { fib(n - 1) + fib(n - 2) } }";

/// `n` comes back from `n - 1`, and only the first result is saved (C10).
#[test]
fn a_parameter_is_undone() {
    let (program, text, done) = made(&format!("{FIB} print(fib(15 * @links));"));
    assert_eq!(saves(&program), [(0, vec![-1]), (1, vec![-2])], "{text}");
    assert_eq!(done.printed.concat(), "610");
}

/// Between two calls the undoing and the next step are one instruction, or none.
#[test]
fn undoing_and_the_next_step_are_one() {
    let (program, text, done) = made(
        "func t(n: number) -> number { if n <= 0 { return 1; } \
         let a = t(n - 1); let b = t(n - 1); (a * 3 + b) % 1009 } print(t(6 * @links));",
    );
    assert_eq!(saves(&program), [(0, vec![-1]), (1, vec![-1])], "{text}");
    assert_eq!(done.printed.concat(), "60");
}

/// Undoing needs whole numbers: `0.1 - 1 + 1` isn't `0.1`. One call that may give another
/// number, from outside or from the function itself, is enough to save `n`.
#[test]
fn what_may_not_be_whole_is_saved() {
    for call in [
        "fib(0.1 * @links)",
        "fib(rand(1)) * 0",
        "fib(9 * @links) + fib(@links / 3)",
    ] {
        let source = format!("{FIB} print({call});");
        let (program, text, done) = made(&source);
        assert!(
            saves(&program).iter().all(|(_, steps)| steps.is_empty()),
            "{text}"
        );
        assert_eq!(done.printed.concat(), checked(&source), "{source}");
    }
    let source = "func f(n: number) -> number { if n < 1 { n } else { f(n / 2) + f(n - 1) + n } } \
                  print(f(7 * @links));";
    let (program, text, done) = made(source);
    assert!(
        saves(&program).iter().all(|(_, steps)| steps.is_empty()),
        "{text}"
    );
    assert_eq!(done.printed.concat(), checked(source));
}

/// A full stack still stops the program.
#[test]
fn undoing_still_stops_on_a_full_stack() {
    let (_, _, done) = made(
        "func f(n: number) -> number { if n <= 0 { 1 } else { f(n - 1) + f(n - 1) } } \
         print(f(2 * @links)); print(f(4000 * @links));",
    );
    assert_eq!(
        (done.printed.concat().as_str(), done.ending),
        ("4", Ending::Stop)
    );
}

// Slots of the stack (C12).

/// The `save`s and `restore`s of a function, as printed: what is in parentheses stays.
fn moves(program: &Program, name: &'static str) -> Vec<String> {
    let text = print_of(program, name);
    let lines = text.lines().map(str::trim);
    let lines = lines.filter(|l| l.starts_with("save") || l.starts_with("restore"));
    lines.map(str::to_owned).collect()
}

/// `x` is needed after both calls: it is written before the first and read after the
/// second, as is the return address with a keyed stack.
#[test]
fn a_value_is_written_once_and_read_once() {
    let source = "func f(n: number, x: number) -> number { if n <= 0 { return x; } \
         let y = x * n % 7; let a = f(n - 1, y); let b = f(n - 2, a); \
         (a * 3 + b + y) % 1009 } print(f(9 * @links, 2));";
    let made = compile_program(
        source,
        &Options {
            prefer_size: true,
            ..Options::default()
        },
    )
    .unwrap();
    let moves = moves(&made.program, "f");
    let [first, after, second, last] = &moves[..] else {
        panic!("{moves:?}");
    };
    assert!(!first.contains('('), "{moves:?}");
    assert!(
        after.starts_with("restore (y") && after.contains("(@ret)"),
        "{moves:?}"
    );
    assert!(
        second.starts_with("save (y") && second.contains("(@ret)"),
        "{moves:?}"
    );
    assert!(!last.contains('('), "{moves:?}");
    let done = emulate(
        &made.output.text,
        check::options(&made.program, &made.output),
    )
    .unwrap();
    assert_eq!(done.printed.concat(), checked(source));
}

/// A value used after the second call on one way and before it on another is read where it
/// is used, and a function that calls another recursive one leaves nothing in its way.
#[test]
fn slots_on_different_ways() {
    for source in [
        "func f(n: number, k: number) -> number { if n <= 0 { return k; } \
         let x = n * k + 1; let a = f(n - 1, k + 1); let mut r = a; \
         if a % 2 == 0 { r = f(n - 2, a % 5) + x; } else { r = x - f(n - 2, x % 3); } \
         (r + a + x) % 1009 } print(f(9 * @links, 2));",
        "func f(n: number, k: number) -> number { if n <= 0 { return k; } \
         let mut s = k; for i in 0..3 { let t = s + i; s = (f(n - 1, t % 7) + t) % 1009; } \
         s + n } print(f(4 * @links, 2));",
        "func g(n: number) -> number { if n < 2 { n } else { g(n - 1) + g(n - 2) } } \
         func f(n: number, k: number) -> number { if n <= 0 { return k; } \
         let x = n * k + 1; let a = f(n - 1, k + 1); let y = g(n) + a; \
         let b = f(n - 2, k); let z = g(n + 1); (a + b * 2 + x * 3 + y * 5 + z * 7) % 1009 } \
         print(f(7 * @links, 2));",
        "func f(n: number, k: number) -> number { if n <= 0 { return k; } let x = n * k + 1; \
         let a = g(n - 1, x); let b = g(n - 1, k); a + b * 2 + x } \
         func g(n: number, k: number) -> number { if n <= 0 { return k + 1; } let y = k % 5; \
         let a = f(n - 1, y); if a % 2 == 0 { return a + y; } (f(n - 2, a % 3) + a * y) % 1009 } \
         print(f(8 * @links, 2));",
    ] {
        assert_eq!(agrees(source), 2, "{source}");
    }
}

/// Checks that the compiled program prints what the interpreter does, with every kind of
/// stack, and that the plan holds in static frames. Gives how many of the two programs with
/// a keyed stack had room for all of it.
#[track_caller]
fn agrees(source: &str) -> usize {
    let expected = checked(source);
    let mut finished = 0;
    for prefer_size in [false, true] {
        for stack in [None, Some(Name::new("bank1"))] {
            let options = Options {
                stack,
                prefer_size,
                ..Options::default()
            };
            let made =
                compile_program(source, &options).unwrap_or_else(|e| panic!("{source}: {e}"));
            let done = emulate(
                &made.output.text,
                check::options(&made.program, &made.output),
            );
            let done = done.unwrap();
            // A bank has room for all of it; the keyed stack stops where it is full.
            let said = done.printed.concat();
            if stack.is_none() && done.ending == Ending::Stop {
                assert!(expected.starts_with(&said), "{source}");
                continue;
            }
            assert_eq!(
                said, expected,
                "{source}\n{options:?}\n{}",
                made.output.text
            );
            let planned = check::reference(&made.program, None);
            assert_eq!(planned.printed.concat(), expected, "{source}");
            finished += usize::from(stack.is_none());
        }
    }
    finished
}

/// A recursive function `f` or `g` of random statements: calls of itself and of the other
/// functions given, on fewer numbers, whose results and other values later ones use.
fn random_function(random: &mut Random, name: &str, others: &[&str]) -> String {
    let mut names: Vec<String> = ["n", "a", "b"].map(str::to_owned).into();
    let mut body = String::new();
    let count = 4 + random.below(5);
    let mut calls = 0;
    for k in 0..count {
        let pick = |random: &mut Random, names: &[String]| names[random.below(names.len())].clone();
        let mut value = |random: &mut Random, names: &[String]| {
            let (x, y) = (pick(random, names), pick(random, names));
            match random.below(if calls < 3 { 8 } else { 4 }) {
                0 => format!("({x} * 3 + {y}) % 101"),
                1 => format!("{x} - {y}"),
                2 => format!("max({x}, {y}) + {k}"),
                3 => format!("own[floor(abs({x})) % 2] + {y}"),
                other => {
                    calls += 1;
                    let called = if other < 6 || others.is_empty() {
                        name
                    } else {
                        others[random.below(others.len())]
                    };
                    let less =
                        random.choose(&["n - 1", "n - 2", "n - 1", "floor(n / 2)", "floor(n / 3)"]);
                    let first = random.choose(&["a", "a + 1", "b", "n"]);
                    format!("{called}({less}, {first}, {y}) % 101")
                }
            }
        };
        let new = format!("v{k}");
        match random.below(6) {
            0 => {
                let test = pick(random, &names);
                let (x, y) = (value(random, &names), value(random, &names));
                body += &format!(
                    "let mut {new} = 0; if {test} % 2 < 1 {{ {new} = {x}; }} else {{ {new} = {y}; }} "
                );
            }
            1 => {
                let (start, x) = (pick(random, &names), value(random, &names));
                body += &format!(
                    "let mut {new} = {start}; for i in 0..2 {{ {new} = ({new} + i + {x}) % 101; }} "
                );
            }
            2 => {
                let x = value(random, &names);
                body += &format!("let {new} = {x}; own[{}] = {new}; ", k % 2);
            }
            _ => {
                let x = value(random, &names);
                body += &format!("let {new} = {x}; ");
            }
        }
        names.push(new);
    }
    let sum = names.join(" + ");
    format!(
        "func {name}(n: number, a: number, b: number) -> number {{ if n <= 0 {{ return a - b; }} \
         let mut own = [a, n]; {body}({sum} + own[0]) % 101 }} "
    )
}

/// Random recursive functions, one of which calls the other or not.
#[test]
fn random_recursion_prints_the_same() {
    let seeds = std::env::var("MIST_SEEDS")
        .ok()
        .and_then(|n| n.parse().ok());
    (0..seeds.unwrap_or(60_u64))
        .into_par_iter()
        .for_each(|seed| {
            let random = &mut Random::new(seed + 1);
            let is_cycle = random.below(4) == 0;
            let g = random_function(random, "g", if is_cycle { &["f"] } else { &[] });
            let f = random_function(random, "f", &["g"]);
            let start = random.choose(&["3 * @links", "4 * @links", "5 * @links"]);
            agrees(&format!("{g}{f}print(f({start}, @links, 5));"));
        });
}
