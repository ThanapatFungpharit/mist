//! The library's functions for `Vec`, arrays and numbers that take a test or a key
//! (SEMANTICS.md S31, S56), and those of a program under the same names (S52).

use mist::semantics::check_files;
use mist::source::{File, Sources};
use mist::syntax::parser::{ARRAY_FUNCTIONS, NUMBER_FUNCTIONS};
use mist::{Options, compile_files};
use mist_vm::{Emulator, check, interpret, interpreter};

use crate::{errors, located_errors};

/// A list whose length and numbers only the run knows.
const LIST: &str = "let mut v: Vec<number, 8> = Vec::new(); \
     for i in 0..floor(rand(0)) + 8 { v.push((i * 5 + floor(rand(0))) % 8); } ";

/// Programs, and what each prints.
pub const PRINTED: &[(&str, &str)] = &[
    (
        "let mut v: Vec<number, 5> = Vec::from(&[5, 2, 9, 4, 7]); let limit = floor(rand(0)) + 4; \
         v.retain(|x| *x > limit); for x in v { print(x, \" \"); } print(v.len, v.index_where(|x| *x < 8), v.index_where(|x| *x < 1), v.count(|x| *x > 6)); \
         v.push(1); v.retain(|_| true); print(\" \", v.len, number(v.is_full())); v.retain(|_| false); print(v.len); v.push(3); print(v[0]);",
        "5 9 7 30-12 4003",
    ),
    // Nothing in it, and one element.
    (
        "let mut v: Vec<number, 3> = Vec::new(); v.retain(|x| *x > 0); v.sort_by(|x| *x); print(v.len, v.count(|_| true), v.index_where(|_| true)); \
         v.push(6); v.sort_by(|x| -*x); print(\" \", v[0], v.index_where(|x| *x == 6)); v.retain(|x| *x != 6); print(number(v.is_empty()));",
        "00-1 601",
    ),
    // Equal keys keep their order, and elements that move.
    (
        "struct Job { id: number, due: number } let mut jobs: Vec<Job, 6> = Vec::new(); \
         for i in 0..6 { jobs.push(Job { id: i, due: (i + floor(rand(0))) % 3 }); } \
         jobs.sort_by(|j| -j.due); for j in jobs { print(j.id); } jobs.retain(|j| j.id != 2); print(\" \", jobs.len); \
         let at = jobs.index_where(|j| j.due == 1); jobs[at].id = 9; for j in jobs { print(j.id); } print(\" \", jobs.count(|j| j.due == 0));",
        "251403 559403 2",
    ),
    // Arrays: also a constant one, one in a struct, and through a reference.
    (
        "const COSTS = [30, 10, 20]; print(COSTS.count(|c| *c > 10), COSTS.index_where(|c| *c == 20)); \
         struct S { row: Array<number, 4> } let mut s = S { row: [3, 1, 4, floor(rand(0)) + 1] }; s.row.sort_by(|x| *x); \
         for x in s.row { print(\" \", x); } func large(of: &Array<number, 4>, than: number) -> number { of.count(|x| *x > than) } print(\" \", large(&s.row, 2), s.row.index_where(|x| *x > 9)); \
         func tidy(of: &mut Array<number, 4>) { of.sort_by(|x| -*x); } tidy(&mut s.row); print(s.row[0]); let mut one = [[2, 1]]; one.sort_by(|r| r[0]); print(one[0][1]);",
        "22 1 1 3 4 2-141",
    ),
    (
        "let x = floor(rand(0)); print((x + 5).clamp(0, 3), (x - 5).clamp(0, 3), (x + 2).clamp(0, 3), \" \", number::clamp(7, 1, 5)); \
         print(\" \", (x + 5).rescale(0, 10, 0, 100), \" \", (x + 15).rescale(0, 10, 100, 0), \" \", 3.rescale(2, 4, -1, 1), \" \", (x + 5).rescale(x + 2, x + 2, 7, 9));",
        "302 5 50 -50 0 7",
    ),
    // A program's own functions outside of `impl` blocks, and those of its types.
    (
        "struct Bag { n: number } impl Bag { func count(&self) -> number { self.n } func retain(&mut self, n: number) { self.n = n; } } \
         func clamp(x: number) -> number { x + 1 } let mut b = Bag { n: 4 }; b.retain(2); print(b.count(), clamp(5), 5.clamp(1, 2));",
        "262",
    ),
    // Versions on top (S52).
    (
        "impl Vec<T, CAP> { overload func count(&self) -> number { self.len } } impl Array<T, N> { overload func count(&self) -> number { N } } \
         impl number { overload func clamp(self, high: number) -> number { self.clamp(0, high) } } \
         let v: Vec<number, 4> = Vec::from(&[1, 5]); print(v.count(), v.count(|x| *x > 2), [1, 2, 3].count(), [1, 2, 3].count(|x| *x > 2), 8.clamp(6), 8.clamp(0, 7));",
        "213167",
    ),
];

/// A program with the modules that these tests have.
fn sources(main: &str) -> Sources {
    Sources::with(File::new("main.mist", main), |module| {
        let text = match module {
            "uses" => {
                "export func low(of: &Array<number, 3>) -> number { of.count(|x| *x < 3) } \
                 export func part(x: number) -> number { x.clamp(0, 1) }"
            }
            "adds" => "impl Array<T, N> { overload func count(&self) -> number { N } }",
            "clashes" => "impl number { func clamp(self) -> number { 1 } }",
            "traits" => {
                "export trait Sized { func count(&self) -> number; } \
                 impl Sized for Array<T, N> { func count(&self) -> number { N } }"
            }
            _ => return Err(format!("no module '{module}'")),
        };
        Ok(File::new(format!("{module}.mist"), text))
    })
}

/// What a program prints, by the reference interpreter and by its MLOG, or its errors.
fn outcome(main: &str) -> Result<String, Vec<String>> {
    let (program, analysis) = check_files(&mut sources(main)).map_err(|e| vec![e.message])?;
    if !analysis.is_ok() {
        return Err(analysis.errors.into_iter().map(|e| e.message).collect());
    }
    let lowered = mist::ir::lower(&program, &analysis, false);
    let reference = interpret(&lowered, &interpreter::Options::default());
    let compiled = compile_files(&mut sources(main), &Options::default()).unwrap();
    let options = check::options(&compiled.program, &compiled.output);
    let mut emulator = Emulator::new(&compiled.output.text, options).unwrap();
    let run = emulator.run(100_000, 1).unwrap().printed.concat();
    assert_eq!(run, reference.printed.concat(), "{main}");
    Ok(run)
}

#[test]
fn programs_print() {
    for (source, expected) in PRINTED {
        assert_eq!(outcome(source).as_deref(), Ok(*expected), "{source}");
    }
}

/// The names that have the library's files read are those of their functions.
#[test]
fn the_parser_knows_their_names() {
    let names = |text: &str| -> Vec<String> {
        let after = text.split("    func ").skip(1);
        let names = after.map(|f| f.split(['(', '<']).next().unwrap().to_owned());
        names.collect()
    };
    let number = include_str!("../../src/syntax/number.mist");
    let array = include_str!("../../src/syntax/array.mist");
    assert_eq!(names(number), NUMBER_FUNCTIONS);
    assert_eq!(names(array), ARRAY_FUNCTIONS);
}

#[test]
fn every_file_has_them() {
    let cases = [
        (
            "import uses; print(uses::low(&[1, 2, 3]), uses::part(4));",
            "21",
        ),
        (
            "import adds; print([1, 2].count(), [1, 2].count(|x| *x > 1));",
            "21",
        ),
    ];
    for (source, expected) in cases {
        assert_eq!(outcome(source).as_deref(), Ok(expected), "{source}");
    }
}

/// They cost no more than the loop that a program would have, on a list whose length only
/// the run knows.
#[test]
fn they_cost_what_a_loop_does() {
    let steps = |source: &str| {
        let compiled = compile_files(&mut sources(source), &Options::default()).unwrap();
        let options = check::options(&compiled.program, &compiled.output);
        let mut emulator = Emulator::new(&compiled.output.text, options).unwrap();
        let run = emulator.run(100_000, 1).unwrap();
        (run.printed.concat(), emulator.executed)
    };
    let cases = [
        (
            "print(v.count(|x| *x > 4));",
            "let mut n = 0; for x in v { if x > 4 { n += 1; } } print(n);",
        ),
        (
            "print(v.index_where(|x| *x == 6));",
            "let mut at = -1; for i in 0..v.len { if v[i] == 6 { at = i; break; } } print(at);",
        ),
        (
            "v.retain(|x| *x % 3 != 0); for x in v { print(x); }",
            "let mut kept: Vec<number, 8> = Vec::new(); for x in v { if x % 3 != 0 { kept.push(x); } } v = kept; for x in v { print(x); }",
        ),
    ];
    for (library, by_hand) in cases {
        let (printed, steps_of_library) = steps(&format!("{LIST}{library}"));
        let (expected, steps_by_hand) = steps(&format!("{LIST}{by_hand}"));
        assert_eq!(printed, expected, "{library}");
        assert!(
            steps_of_library <= steps_by_hand,
            "{library}: {steps_of_library} > {steps_by_hand}"
        );
    }
}

#[test]
fn a_function_of_the_same_name_needs_overload() {
    let cases = [
        (
            "impl Vec<T, CAP> { func count() {} } let v: Vec<number, 3> = Vec::new(); print(v.len);",
            "'Vec' has a function 'count' already: write 'overload func' to add a version of it",
        ),
        // Also if nothing calls it.
        (
            "impl Array<T, N> { func sort_by() {} }",
            "'Array' has a function 'sort_by' already: write 'overload func' to add a version of it",
        ),
        (
            "impl number { func clamp(self) -> number { 1 } }",
            "'number' has a function 'clamp' already: write 'overload func' to add a version of it",
        ),
    ];
    for (source, expected) in cases {
        assert_eq!(errors(source), [expected], "{source}");
    }
    let own = outcome("import clashes; print(1);").unwrap_err();
    assert_eq!(own, [cases[2].1]);
}

/// The function of the trait is the one to change: it can't be an overload (S43).
#[test]
fn a_trait_with_the_name_of_a_function() {
    let sized = "trait Sized { func capacity(&self) -> number; func count(&self) -> number; }\n";
    let source = format!(
        "{sized}impl Sized for Vec<T, CAP> {{\nfunc capacity(&self) -> number {{ 1 }}\nfunc count(&self) -> number {{ 2 }} }}\n\
         let v: Vec<number, 3> = Vec::new(); print(v.len);"
    );
    let found = located_errors(&source);
    assert_eq!(
        found,
        [
            "3:1: 'Vec' has a function 'capacity' already: give the one of the trait another name",
            "4:1: 'Vec' has a function 'count' already: give the one of the trait another name",
        ]
    );
    assert_eq!(
        outcome("import traits; print([1, 2].count());").unwrap_err(),
        ["'Array' has a function 'count' already: give the one of the trait another name"]
    );
}
