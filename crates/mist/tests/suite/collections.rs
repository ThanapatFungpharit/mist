//! Content and enums as indices (SEMANTICS.md S49).

use mist::{Options, compile};

use crate::{errors, lowered, run};

/// Programs, and what each prints.
pub const PRINTED: &[(&str, &str)] = &[
    (
        "let mut stock: Array<number, Item> = [0; Item]; stock[@copper] = 5; stock[@lead] += 2; print(stock[@copper], stock[1], stock.len, \" \"); \
         for i in 0..4 { let item = lookup_item(i); stock[item] += i * 10; } for i in 0..5 { print(stock[i], \" \"); } \
         func best(of: &Array<number, Item>) -> Item { let mut best = @copper; for i in 0..of.len { let item = lookup_item(i); if of[item] > of[best] { best = item; } } best } \
         print(best(&stock) == @graphite); let mut flow = [0; Liquid]; flow[lookup_liquid(floor(rand(0)) + 2)] = 7; print(\" \", flow[@oil], flow.len);",
        "5220 5 12 20 30 0 true 711",
    ),
    // Enums, with numbers of their own, in structs, a `Vec` and constants.
    (
        "enum Mode { Slow, Fast = 3, Stop } const COST: Array<number, Mode> = [4; Mode]; const FAST = [1, 2, 3, 9, 5][Mode::Fast]; \
         let mut n: Array<number, Mode> = [0; Mode]; let mode = if rand(0) < 1 { Mode::Stop } else { Mode::Slow }; n[mode] += 2; n[Mode::Fast] = 1; \
         print(n[4], n[3], n[0], n.len, \" \", COST.len, COST[mode], FAST, \" \"); \
         struct S { each: Array<Array<number, 2>, Mode> } let mut s = S { each: [[0, 0]; Mode] }; s.each[mode][1] = 8; print(s.each[4][1]); \
         let mut v: Vec<number, Mode> = Vec::new(); v.push(3); v.push(6); v.push(7); v.push(2); print(v[Mode::Fast], v.capacity()); \
         func size<T, const N>(a: &Array<T, N>) -> number { N } print(\" \", size(&n)); let teams = [1; Team]; print(\" \", teams[@crux] + teams.len);",
        "2105 549 825 5 257",
    ),
    // `null` stops the program, as an index out of range does.
    (
        "let a = [0; Item]; print(a[@lead]); let item = lookup_item(floor(rand(0)) + 90); print(a[item]); print(\"!\");",
        "0",
    ),
];

#[test]
fn indices_of_all_kinds() {
    for (source, printed) in PRINTED {
        assert_eq!(run(&lowered(source)).printed.concat(), *printed, "{source}");
    }
}

#[test]
fn wrong_indices_are_one_error() {
    const ERRORS: &[(&str, &str)] = &[
        (
            "let a = [1, 2]; print(a[\"x\"]);",
            "an index must be a number, content or a variant, found a str",
        ),
        (
            "let a = [1, 2]; print(a[@titanium]);",
            "index 6 is out of range for Array<number, 2>",
        ),
        ("let a = [1; Block]; print(a[@air]);", "'@air' has no id"),
        (
            "enum E { A = -1, B } let a: Array<number, E> = [1, 2];",
            "'E' has a variant below 0",
        ),
        (
            "enum E { A(number), B } let a: Array<number, E> = [1, 2];",
            "'E' isn't a constant",
        ),
        (
            "let a: Array<number, str> = [1, 2];",
            "'str' isn't a constant",
        ),
        (
            "enum E { A, B = 5 } let a: Array<number, 3> = [0; 3]; print(a[E::B]);",
            "index 5 is out of range",
        ),
        (
            "let a: Array<number, Item> = [0; 3];",
            "expected an Array<number, 20>, found an Array<number, 3>",
        ),
        ("let x = Item;", "unknown name 'Item'"),
    ];
    for (source, message) in ERRORS {
        let found = errors(source);
        assert_eq!(found.len(), 1, "{source}\n{found:#?}");
        assert!(found[0].contains(message), "{source}\n{found:#?}");
    }
}

/// An array by items keeps each element in the variable of that item, which the index
/// names itself (STORAGE.md §5.3).
#[test]
fn an_item_names_its_element() {
    let source = "let mut stock: Array<number, Item> = [0; Item]; \
        for i in 0..90 { let item = @unit.sensor(@firstItem); if item != null { stock[item] += 1; } } \
        for i in 0..stock.len { print(stock[i]); }";
    let options = Options {
        prefer_size: true,
        ..Options::default()
    };
    let mlog = compile(source, &options).expect("compiles").text;
    let sensed = mlog.lines().position(|l| l.contains("@firstItem")).unwrap();
    let access: Vec<&str> = (mlog.lines().skip(sensed + 1))
        .take_while(|l| !l.starts_with("write"))
        .map(|l| l.split(' ').next().unwrap())
        .collect();
    assert_eq!(access, ["jump", "sensor", "read", "op"], "{mlog}");
}
