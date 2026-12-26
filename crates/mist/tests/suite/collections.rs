//! Content and enums as indices (SEMANTICS.md S49), and the library's `Map` (S50).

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
    (
        "let mut m: Map<Item, number, 4> = Map::new(); print(m.is_empty(), m.len); m.set(@copper, 5); m.set(@lead, 7); m.set(@copper, 6); m.set(@sand, 1); \
         print(\" \", m.len, m.get_or(@copper, 0), m.get_or(@lead, 0), m.get_or(@coal, -1), m.has(@sand), m.has(@coal)); \
         if let Option::Some(n) = m.remove(@copper) { print(\" \", n); } print(m.remove(@copper) == Option::None, m.len, m.key_at(0) == @sand, m.value_at(0), m.get_or(@lead, 0)); \
         m.set(@coal, 2); m.set(@scrap, 3); print(\" \", m.is_full(), m.capacity()); for i in 0..m.len { print(m.value_at(i)); } m.clear(); print(m.len, m.has(@lead)); m.set(@lead, 9); print(m.value_at(0));",
        "true0 367-1truefalse 6true2true17 true417230false9",
    ),
    // Keys and values of several parts, compared part by part, and a map in a struct,
    // through a reference, and in a function.
    (
        "struct P { x: number, y: number } enum K { At(number), No } \
         let mut seen: Map<P, Array<number, 2>, 3> = Map::new(); seen.set(P { x: 1, y: 2 }, [3, 4]); seen.set(P { x: 1, y: 3 }, [5, 6]); \
         match seen.get(P { x: 1, y: 3 }) { Option::Some(a) => print(a[0], a[1]), Option::None => print(\"none\") } print(seen.has(P { x: 2, y: 2 })); \
         let mut k: Map<K, str, 3> = Map::new(); k.set(K::No, \"n\"); k.set(K::At(4), \"f\"); print(\" \", k.get_or(K::At(4), \"?\"), k.get_or(K::At(5), \"?\"), k.get_or(K::No, \"?\")); \
         struct S { by: Map<number, number, 5> } func count(s: &mut S, of: number) { s.by.set(of, s.by.get_or(of, 0) + 1); } \
         let mut s = S { by: Map::new() }; for i in 0..12 { count(&mut s, i * i % 5); } print(\" \", s.by.len); for i in 0..s.by.len { print(s.by.key_at(i), s.by.value_at(i)); } \
         func most<K, V, const N>(m: &Map<K, V, N>) -> number { N - m.len } print(\" \", most(&s.by));",
        "56false f?n 3031544 2",
    ),
    // A full one stops at a new key, not at one that it has.
    (
        "let mut m: Map<number, number, 2> = Map::new(); m.set(1, 1); m.set(2, 2); m.set(1, 3); print(m.get_or(1, 0)); m.set(3, 3); print(\"!\");",
        "3",
    ),
    (
        "let m: Map<number, number, 2> = Map::new(); print(1); print(m.value_at(0));",
        "1",
    ),
    // Programs that have such types of their own.
    (
        "struct Map { len: number } let mut m = Map { len: 2 }; m.len = 3; print(m.len); enum Option { Map, List } print(Option::Map == Option::List);",
        "3false",
    ),
    (
        "struct Map<K, V> { keys: K, values: V } impl Map<K, V> { func new(k: K, v: V) -> Map<K, V> { Map { keys: k, values: v } } } let m = Map::new(1, true); print(m.keys, m.values);",
        "1true",
    ),
    (
        "enum Option { Map, List } print(Option::Map == Option::Map);",
        "true",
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

#[test]
fn wrong_maps_are_one_error() {
    const M: &str = "let mut m: Map<number, number, 2> = Map::new(); ";
    let errors_of: &[(&str, &str)] = &[
        ("m.keys[0] = 1;", "the entries of a Map are reached with"),
        (
            "print(m.values[0]);",
            "the entries of a Map are reached with",
        ),
        (
            "m.len = 1;",
            "the length of a Map changes with 'set', 'remove'",
        ),
        (
            "let n: Map<number, number, 2> = Map { keys: [1, 2], values: [1, 2], len: 2 };",
            "a Map is made with 'Map::new()'",
        ),
        (
            "let Map { len, .. } = m; print(len);",
            "the entries of a Map are reached with",
        ),
        ("print(m[0]);", "cannot index a Map<number, number, 2>"),
        ("print(m.size);", "has no field 'size'"),
        (
            "print(m == m);",
            "values of type Map<number, number, 2> cannot be compared",
        ),
        ("for x in m { print(x); }", "'for' iterates over"),
        ("m.set(true, 1);", "expected a number, found a bool"),
        (
            "let x = Map::new();",
            "nothing here says what 'K', 'V', 'CAP'",
        ),
        (
            "let n: Map<number, number, 0> = Map::new();",
            "an array length must be a whole number of at least 1",
        ),
        (
            "struct F { f: () } let mut n: Map<F, number, 2> = Map::new(); n.set(F { f: () }, 1);",
            "cannot be compared with '=='",
        ),
    ];
    let own = (
        "enum Option { A } let m: Map<number, number, 2> = 1;",
        "this program has an 'Option' of its own",
    );
    let cases = errors_of
        .iter()
        .map(|(rest, message)| (format!("{M}{rest}"), *message));
    for (source, message) in cases.chain([(own.0.to_owned(), own.1)]) {
        let found = errors(&source);
        assert_eq!(found.len(), 1, "{source}\n{found:#?}");
        assert!(found[0].contains(message), "{source}\n{found:#?}");
    }
}

/// The error names what the function uses, not a place in the library.
#[test]
fn collections_are_not_for_constants() {
    for made in [
        "Vec<number, 3> = Vec::new(); v.push(4); v[0]",
        "Map<number, number, 3> = Map::new(); v.set(1, 4); v.get_or(1, 0)",
    ] {
        let source = format!("func f() -> number {{ let mut v: {made} }} const A = f(); print(A);");
        let found = errors(&source);
        assert_eq!(found.len(), 1, "{source}\n{found:#?}");
        let name = &made[..3];
        let message = format!("uses the library's '{name}' needs the program to run");
        assert!(found[0].contains(&message), "{found:#?}");
    }
}
