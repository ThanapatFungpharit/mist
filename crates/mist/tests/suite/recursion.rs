//! Recursive functions that take, keep and return arrays (CALLS.md §6, STORAGE.md §3).

use mist::Options;
use mist::driver::compile_program;
use mist::intern::Name;
use mist_vm::{check, emulate};

use crate::{lowered, run};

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

/// Before storage selection, and in the MLOG: by itself, and with the stack and the
/// arrays in memory.
#[test]
fn arrays_in_recursion() {
    let in_memory = Options {
        stack: Some(Name::new("bank1")),
        memory: vec![Name::new("bank2")],
        ..Options::default()
    };
    let small = Options {
        prefer_size: true,
        ..Options::default()
    };
    for (source, printed) in PRINTED {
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
