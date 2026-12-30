//! Programs of several files (GRAMMAR.md D28, SEMANTICS.md S30).

use mist::semantics::check_files;
use mist::source::{Diagnostic, File, Sources};
use mist::{CompileError, compile_files};
use mist_vm::{Emulator, check, interpret, interpreter};

use crate::assert_each;

const SHAPES: &str = "
import units;

const SIDES = 4;
export const UNIT = SIDES / 4;

export struct Point { x: number, y: number }
impl Point { const CORNERS = [SIDES, UNIT]; const SIDE = SIDES; }
export enum Kind { Dot, Line }
struct Hidden { v: number }

impl Point {
    func new(x: number, y: number) -> Point { Point { x, y } }
    func far(&self) -> number { units::scaled(dist(self)) }
}

func dist(p: &Point) -> number { hypot(p.x, p.y) }
export func area(p: &Point) -> number { p.x * p.y * UNIT }
export func kind(p: &Point) -> Kind { if p.x == 0 { Kind::Dot } else { Kind::Line } }
export func many<const N>(x: number) -> Array<number, N> { [x * SIDES; N] }
export func same<T>(x: T) -> T { let h = Hidden { v: 1 }; x }
export func sides(xs: &Array<number, SIDES>) -> number { match xs[0] { SIDES => 1, _ => 0 } }
export struct Pair<T> { a: T, b: T }
impl Pair<T> { func swap(self) -> Pair<T> { Pair { a: self.b, b: self.a } } }
";

/// It imports `shapes`, which imports it.
const UNITS: &str = "
import shapes;
const SIDES = 10;
export func scaled(x: number) -> number { x * SIDES * shapes::UNIT }
";

/// It imports the program that imports it.
const BACK: &str = "
import main;
const x = 5;
export func take(p: &main::P) -> number { p.x * main::TWICE + p.own() }
export func made() -> main::P { main::P::new(x) }
export func kind(k: main::Kind) -> number { match k { main::Kind::A => 1, main::Kind::B => 2 } }
export func pair() -> main::Pair<number> { main::Pair { a: 1, b: main::same::<number>(2) } }
export func each(f: func(number) -> number) -> number { f(main::TWICE) + f(1) }
export func given() -> number { each(main::doubled) }
";

/// It uses names that it neither declares nor imports, one on each line.
const LEAKY: &str = "export func call() -> number { helper() }
export func literal() { let p = P { x: 1 }; }
export func typed(p: &P) {}
export func variant() -> number { number(E::A) }
export func made() { P::new(); }
export func generic() -> number { same::<number>(1) }
export func given() -> number { applied(helper) }
export func pair(p: &Pair<number>) {}
impl P { func more() -> number { 1 } }
export func arm(n: number) -> number { match n { LIMIT => 1, _ => 2 } }
func applied(f: func() -> number) -> number { f() }
";

fn sources(main: &str) -> Sources {
    Sources::with(File::new("main.mist", main), |module| {
        let text = match module {
            "shapes" => SHAPES,
            "units" => UNITS,
            "back" => BACK,
            "leaky" => LEAKY,
            "open" => "export func made<P>(x: P) -> P { let y: P = x; P::new(); y }",
            "private" => "import main; export func f() -> number { main::hidden() }",
            "nosy" => "import main; export func f() { main::block.print_flush(); }",
            "distant" => "import back; export func f() -> number { main::TWICE }",
            "names" => {
                "import shapes; import other; const SIZE = 2; type Own = number; export type Dot = shapes::Point; \
                 export type Row<T> = Array<T, SIZE>; export func sum(r: &Row<other::Whole>) -> Own { r[0] + r[1] }"
            }
            "traits" => {
                "export trait Shape { func area(&self) -> number; func twice(&self) -> number { doubled(self.area()) } } \
                 trait Own { } func doubled(x: number) -> number { x * 2 } export struct Dot { r: number } \
                 impl Shape for Dot { func area(&self) -> number { self.r } } \
                 impl number { func tripled(self) -> number { self * 3 } } \
                 export func most<T: Shape>(a: &T, b: &T) -> number { max(a.twice(), b.twice()) }"
            }
            "math" => "export const PI = 3; export func area(r: number) -> number { PI * r * r }",
            "lib/math" => "export const PI = 4;",
            "round" => "export func area(r: number) -> number { math::PI * r * r }",
            "other" => "import main; export type Whole = main::N;",
            "broken" => "func f( {",
            "typos" => "let = 1;\nexport const A = 1;\nconst B = ;\n",
            "program" => "link a = message1; print(1); processors { logic: 2 }",
            "wrong" => "export func f() -> number { true }",
            // Neither names `Option`, and one has a `Some` of its own (D51).
            "short" => {
                "export func half(n: number) -> number { match pick(n) { Some(x) => x, None => 0 } } func pick(n: number) -> Option<number> { if n > 2 { Some(n / 2) } else { None } }"
            }
            "bare" => "export func three() -> number { let o = Some(3); o.unwrap() }",
            "owned" => {
                "export func Some(x: number) -> number { x * 10 } export func five() -> number { Some(5) }"
            }
            _ => return Err(format!("no module '{module}'")),
        };
        Ok(File::new(format!("{module}.mist"), text))
    })
}

/// What a program prints, by the reference interpreter and by its MLOG, or its errors.
fn printed_by(sources: impl Fn() -> Sources) -> Result<String, Vec<Diagnostic>> {
    let (program, analysis) = check_files(&mut sources()).map_err(|e| vec![e])?;
    if !analysis.is_ok() {
        return Err(analysis.errors);
    }
    let lowered = mist::ir::lower(&program, &analysis, false);
    let reference = interpret(&lowered, &interpreter::Options::default());
    let reference = reference.printed.concat();
    let compiled = compile_files(&mut sources(), &mist::Options::default()).unwrap();
    let options = check::options(&compiled.program, &compiled.output);
    let run = Emulator::new(&compiled.output.text, options)
        .unwrap()
        .run(100_000, 1);
    assert_eq!(run.unwrap().printed.concat(), reference);
    Ok(reference)
}

fn printed(main: &str) -> String {
    printed_by(|| sources(main)).unwrap_or_else(|errors| panic!("{main}: {errors:?}"))
}

#[test]
fn a_program_uses_its_modules() {
    let cases: &[(&str, &str)] = &[
        (
            "import shapes; print(shapes::Point::new(3, 4).far());",
            "50",
        ),
        // The same name in each file.
        (
            "import shapes; const SIDES = 3; let q: shapes::Point = shapes::Point { x: 2, y: SIDES }; print(shapes::area(&q), SIDES);",
            "63",
        ),
        (
            "import shapes; func dist() -> number { 7 } let p = shapes::Point::new(1, 0); print(match shapes::kind(&p) { shapes::Kind::Dot => \"dot\", shapes::Kind::Line => \"line\" }, dist());",
            "line7",
        ),
        (
            "import shapes; let a = shapes::many::<2>(5); print(a[1], shapes::same(\"s\"), match 1 { shapes::UNIT => \"one\", _ => \"no\" });",
            "20sone",
        ),
        (
            "import shapes; print(shapes::sides(&[4, 0, 0, 0]), shapes::Pair { a: 1, b: 2 }.swap().a); let p: shapes::Pair<str> = shapes::Pair { a: \"x\", b: \"y\" }; print(p.b);",
            "12y",
        ),
        ("import units; print(units::scaled(2));", "20"),
        // A constant of a type of a module.
        (
            "import shapes; func f(i: number) -> number { shapes::Point::CORNERS[i] } const N = shapes::Point::SIDE; print(f(0), f(1), N, match 4 { shapes::Point::SIDE => 1, _ => 2 });",
            "4141",
        ),
        // A constant of a module at either end of a range, or both.
        (
            "import shapes; for v in [0, 1, 2] { print(match v { ..shapes::UNIT => \"a\", shapes::UNIT..=shapes::UNIT => \"b\", _ => \"c\" }); }",
            "abc",
        ),
        // A type parameter may have the name of a type of the program.
        (
            "import open; struct P { x: number } struct Q { y: number } impl Q { func new() -> number { 1 } } print(open::made(Q { y: 3 }).y);",
            "3",
        ),
    ];
    assert_each(cases, |(source, expected)| printed(source) == *expected);
}

/// The errors, with the file of each.
fn problems(main: &str) -> Vec<String> {
    let mut sources = sources(main);
    let errors = match compile_files(&mut sources, &mist::Options::default()) {
        Err(CompileError::Source(errors) | CompileError::Syntax(errors)) => errors,
        Err(e) => panic!("{main}: {e}"),
        Ok(_) => Vec::new(),
    };
    (errors.iter())
        .map(|e| format!("{}:{e}", sources.of(e.span).path))
        .collect()
}

#[test]
fn mistakes_with_modules() {
    let not_imported = "module 'units' isn't imported here: write 'import units;'";
    let cases: &[(&str, &[&str])] = &[
        (
            "import shapes; let h = shapes::Hidden { v: 1 };",
            &[
                "main.mist:1:24: 'Hidden' is private to module 'shapes': write 'export' before its declaration there",
            ],
        ),
        (
            "import shapes; print(shapes::SIDES, shapes::dist(&shapes::Point::new(1, 1)));",
            &[
                "main.mist:1:22: 'SIDES' is private to module 'shapes': write 'export' before its declaration there",
                "main.mist:1:37: 'dist' is private to module 'shapes': write 'export' before its declaration there",
            ],
        ),
        (
            "import shapes; shapes::nope();",
            &["main.mist:1:16: unknown function 'shapes::nope'"],
        ),
        // Every syntax error of a module.
        (
            "import typos; print(typos::A);",
            &[
                "typos.mist:1:5: expected an identifier after 'let', found '='",
                "typos.mist:3:11: expected an expression, found ';'",
            ],
        ),
        // What isn't imported is unknown, even if another file imports it.
        (
            "import shapes; units::scaled(1);",
            &[&format!("main.mist:1:16: {not_imported}")],
        ),
        (
            "let a: units::T = 1;",
            &[&format!("main.mist:1:8: {not_imported}")],
        ),
        (
            "let a = units::T { x: 1 };",
            &[&format!("main.mist:1:9: {not_imported}")],
        ),
        (
            "import shapes; import shapes;",
            &["main.mist:1:23: module 'shapes' is already imported"],
        ),
        (
            "import shapes; struct shapes { x: number }",
            &["main.mist:1:8: module 'shapes' has the name of a type of this file"],
        ),
        // One that can't be read is the only error.
        (
            "import nowhere; let a: nowhere::T = nowhere::f(nowhere::LIMIT); print(nowhere::E::A, nowhere::T::new(), nowhere::T { x: 1 });",
            &["main.mist:1:8: no module 'nowhere'"],
        ),
        (
            "import broken; broken::f();",
            &["broken.mist:1:9: expected an identifier for the parameter name, found '{'"],
        ),
        (
            "import program;",
            &[
                "program.mist:1:1: a module only declares functions, types and constants: links go in the program that imports it",
                "program.mist:1:20: a module only declares functions, types and constants: statements go in the program that imports it",
                "program.mist:1:30: a module only declares functions, types and constants: processors go in the program that imports it",
            ],
        ),
        (
            "import wrong;",
            &["wrong.mist:1:29: function 'f' returns a number, but its body has type bool"],
        ),
    ];
    assert_each(cases, |(source, expected)| problems(source) == *expected);
}

/// A module sees no more of the program that imports it than of any other file: it
/// has the same errors whether or not the program declares such names.
#[test]
fn a_module_does_not_see_the_program() {
    let expected = [
        "leaky.mist:1:32: unknown function 'helper'",
        "leaky.mist:2:33: unknown struct 'P'",
        "leaky.mist:3:23: unknown type 'P'",
        "leaky.mist:4:42: unknown enum 'E'",
        "leaky.mist:5:22: unknown type 'P'",
        "leaky.mist:6:35: unknown function 'same'",
        "leaky.mist:7:41: unknown name 'helper'",
        "leaky.mist:8:22: unknown type 'Pair'",
        "leaky.mist:9:6: unknown type 'P'",
        "leaky.mist:10:50: 'LIMIT' is not a pattern: use a literal, a constant, an enum variant such as 'LIMIT::Variant', or '_'",
    ];
    assert_eq!(problems("import leaky;"), expected);
    let main = "import leaky; const LIMIT = 1; struct P { x: number } impl P { func new() -> number { 2 } } struct Pair<T> { a: T, b: T } enum E { A } func helper() -> number { 7 } func same<T>(x: T) -> T { x }";
    assert_eq!(problems(main), expected);
    // One that is built in is still that.
    assert_eq!(
        problems("import shapes; func hypot(x: number) { }"),
        ["main.mist:1:16: 'hypot' is a built-in function"]
    );
}

const IMPORTED: &str = "import back;
export const TWICE = 2;
export struct P { x: number }
impl P { func new(x: number) -> P { P { x } } func own(&self) -> number { self.x } }
export enum Kind { A, B }
export struct Pair<T> { a: T, b: T }
export func same<T>(x: T) -> T { x }
export func doubled(x: number) -> number { x * TWICE }
func hidden() -> number { 1 }
let x = P { x: 3 };
";

/// The program is one of the files that may import each other, and read once too.
#[test]
fn a_module_imports_the_program() {
    let cases = [
        ("print(back::take(&x));", "9"),
        ("print(back::made().x, back::made().own());", "55"),
        ("print(back::kind(Kind::B));", "2"),
        ("let p: Pair<number> = back::pair(); print(p.b);", "2"),
        (
            "print(back::given(), back::each(doubled), back::each(|y| y));",
            "663",
        ),
        (
            "import main; print(main::same(TWICE), main::P::new(4).x);",
            "24",
        ),
        ("print(hidden());", "1"),
    ];
    assert_each(&cases, |(source, expected)| {
        printed(&format!("{IMPORTED}{source}")) == *expected
    });
    // What it declares keeps its short name in its own errors.
    let own =
        "match Kind::A { Kind::A => {} } back::take(&back::kind); let p: P = Kind::A; hidden(1);";
    let found = problems(&format!("{IMPORTED}{own}"));
    assert!(
        found.contains(&"main.mist:11:1: 'match' is not exhaustive: missing Kind::B".to_owned()),
        "{found:#?}"
    );
    assert!(!found.iter().any(|m| m.contains("main::")), "{found:#?}");
    let cases = [
        (
            "import private; func hidden() -> number { 1 }",
            "private.mist:1:42: 'hidden' is private to module 'main': write 'export' before its declaration there",
        ),
        (
            "import nosy; link block = message1;",
            "nosy.mist:1:32: unknown name 'main::block'",
        ),
        (
            "import distant; export const TWICE = 2; export struct P { x: number } impl P { func new(x: number) -> P { P { x } } func own(&self) -> number { 1 } } export enum Kind { A, B } export struct Pair<T> { a: T, b: T } export func same<T>(x: T) -> T { x } export func doubled(x: number) -> number { x }",
            "distant.mist:1:42: module 'main' isn't imported here: write 'import main;'",
        ),
    ];
    assert_each(&cases, |(source, expected)| {
        problems(source) == [expected.to_string()]
    });
}

/// An alias means the same in every file (GRAMMAR.md D42).
#[test]
fn aliases_of_modules() {
    let main = "import names; export type N = number; const SIZE = 3; \
                let d = names::Dot::new(3, 4); let r: names::Row<N> = [d.x, 5]; \
                let e = names::Dot { x: 0, y: 1 }; match e { names::Dot { x, y } => print(x + y) } \
                print(names::sum(&r), d.far());";
    // `far` gives 5 * 10 * 1.
    assert_eq!(printed(main), "1850");
    let secret = "import names; export type N = number; let x: names::Own = 1; print(x);";
    assert_eq!(
        problems(secret),
        [
            "main.mist:1:46: 'Own' is private to module 'names': write 'export' before its declaration there"
        ]
    );
    let wrong = "import names; export type N = number; let x: names::Row = 1; print(x);";
    assert_eq!(
        problems(wrong),
        ["main.mist:1:46: 'names::Row<T>' takes 1 type argument(s), but 0 were given"]
    );
    let endless = "import names; export type N = M; type M = N; print(1);";
    let found = problems(endless);
    assert_eq!(found, ["main.mist:1:15: type 'N' stands for itself"]);
}

/// A trait of one file for types of another (SEMANTICS.md S43).
#[test]
fn traits_of_modules() {
    let main = "import traits; struct P { x: number } impl traits::Shape for P { func area(&self) -> number { self.x } } \
                trait Named { func name(&self) -> number; } impl Named for traits::Dot { func name(&self) -> number { 7 } } \
                let d = traits::Dot { r: 4 }; print(traits::most(&P { x: 1 }, &P { x: 3 }), d.twice(), d.name(), 2.tripled());";
    assert_eq!(printed(main), "6876");
    let cases = [
        (
            "import traits; struct P { x: number } print(traits::most(&P { x: 1 }, &P { x: 3 }));",
            "main.mist:1:45: 'traits::most' needs a type with the trait 'traits::Shape' for 'T', and a P has no 'impl traits::Shape'",
        ),
        (
            "import traits; struct P { x: number } impl traits::Own for P { }",
            "main.mist:1:44: 'Own' is private to module 'traits': write 'export' before its declaration there",
        ),
    ];
    assert_each(&cases, |(source, expected)| {
        problems(source) == [expected.to_string()]
    });
}

/// Every path starts from the folder of the program, wherever the file that has it
/// is, and a module is the same however its path is written.
#[test]
fn modules_in_folders() {
    let run = |main: &str| {
        let read = |main: &str| {
            Sources::with(File::new("/games/maps/main.mist", main), |module| {
                let text = match module {
                    "lib/shapes" => {
                        "import lib/deep/units as u; import ../common/shapes as other; export struct P { x: number } export func f(p: &P) -> number { p.x * u::TEN + other::f(&other::P { y: 1 }) }"
                    }
                    "lib/deep/units" => {
                        "import ../maps/lib/shapes; export const TEN = 10; export func g(p: &shapes::P) -> number { p.x }"
                    }
                    "../common/shapes" => {
                        "import ../../games/common/shapes as me; export struct P { y: number } export func f(p: &me::P) -> number { -p.y } export func down(n: number) -> number { if n < 1 { 0 } else { n + me::down(n - 1) } }"
                    }
                    "wrong" => "import lib/shapes; export func f() -> shapes::P { 1 }",
                    _ => return Err(format!("no module '{module}'")),
                };
                Ok(File::new(format!("{module}.mist"), text))
            })
        };
        printed_by(|| read(main)).map_err(|errors| {
            let mut sources = read(main);
            let _ = check_files(&mut sources);
            let shown = errors.iter();
            let shown = shown.map(|e| format!("{}:{e}", sources.of(e.span).path));
            shown.collect::<Vec<_>>().join("\n")
        })
    };
    let right = [
        (
            "import lib/shapes; print(shapes::f(&shapes::P { x: 2 }));",
            "19",
        ),
        // Two files with the same name, and one of them under two names.
        (
            "import lib/shapes; import ../common/shapes as other; import ../maps/lib/shapes as again; let p: again::P = shapes::P { x: 3 }; let q = other::P { y: 4 }; print(again::f(&p), other::f(&q));",
            "29-4",
        ),
        (
            "import lib/deep/units; import lib/shapes as s; print(units::g(&s::P { x: 5 }) * units::TEN);",
            "50",
        ),
        (
            "import ../common/shapes as other; print(other::down(floor(rand(1)) + 3));",
            "6",
        ),
    ];
    assert_each(&right, |(source, expected)| {
        run(source).as_deref() == Ok(expected)
    });
    let wrong = [
        // A module is named as this file calls it.
        (
            "import lib/shapes as s; import ../common/shapes; let p: s::P = shapes::P { y: 1 };",
            "/games/maps/main.mist:1:64: expected a s::P, found a shapes::P",
        ),
        (
            "import lib/shapes; import ../common/shapes;",
            "/games/maps/main.mist:1:27: 'shapes' is already the name of another module: write 'import ../common/shapes as …;'",
        ),
        (
            "import lib/shapes; import ../maps/lib/shapes;",
            "/games/maps/main.mist:1:27: module 'shapes' is already imported",
        ),
        (
            "import lib/shapes as s; s::nope();",
            "/games/maps/main.mist:1:25: unknown function 's::nope'",
        ),
        (
            "import lib/shapes as s; shapes::f();",
            "/games/maps/main.mist:1:25: module 'shapes' isn't imported here: write 'import lib/shapes;'",
        ),
        (
            "import lib/shapes as s; struct s { x: number }",
            "/games/maps/main.mist:1:22: module 's' has the name of a type of this file",
        ),
        (
            "import lib/shapes as Vec;",
            "/games/maps/main.mist:1:22: 'Vec' is a type of the library",
        ),
        (
            "import lib/none as n; n::f();",
            "/games/maps/main.mist:1:8: no module 'lib/none'",
        ),
        (
            "import wrong;",
            "wrong.mist:1:51: function 'f' returns a shapes::P, but its body has type number",
        ),
    ];
    assert_each(&wrong, |(source, expected)| {
        run(source) == Err(expected.to_string())
    });
}

/// The library's `math` (SEMANTICS.md S51) is in every file, but for one that imports
/// another of that name.
/// The short names of variants are those of each file (GRAMMAR.md D51).
#[test]
fn short_names_of_variants_in_modules() {
    // The library comes with a program of which only a module needs it.
    assert_eq!(printed("import bare; print(bare::three());"), "3");
    assert_eq!(
        printed("import short; print(short::half(8), short::half(1));"),
        "40"
    );
    let source = "import owned; print(owned::Some(2), owned::five(), Some(4).unwrap());";
    assert_eq!(printed(source), "20504");
}

#[test]
fn a_module_named_math() {
    for (main, wanted) in [
        (
            "import round; print(round::area(1), \" \", floor(math::PI));",
            "3.1415927410125732 3",
        ),
        (
            "import math; print(math::PI, \" \", math::area(2));",
            "3 12",
        ),
        (
            "import lib/math; import round; print(math::PI, \" \", floor(round::area(1)));",
            "4 3",
        ),
        (
            "import math as own; print(own::PI, \" \", ceil(math::PI));",
            "3 4",
        ),
    ] {
        assert_eq!(printed(main), wanted, "{main}");
    }
}
