//! Programs of several files (GRAMMAR.md D28, SEMANTICS.md S30).

use mist::semantics::check_files;
use mist::source::{File, Sources};
use mist::{CompileError, compile_files};
use mist_vm::{Emulator, check, interpret, interpreter};

use crate::assert_each;

const SHAPES: &str = "
import units;

const SIDES = 4;
export const UNIT = SIDES / 4;

export struct Point { x: number, y: number }
export enum Kind { Dot, Line }
struct Hidden { v: number }

impl Point {
    func new(x: number, y: number) -> Point { Point { x, y } }
    func far(&self) -> number { units::scaled(dist(self)) }
}

func dist(p: &Point) -> number { hypot(p.x, p.y) }
export func area(p: &Point) -> number { p.x * p.y * UNIT }
export func kind(p: &Point) -> Kind { if p.x == 0 then { Kind::Dot } else { Kind::Line } }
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

fn sources(main: &str) -> Sources {
    Sources::with(File::new("main.mist", main), |module| {
        let text = match module {
            "shapes" => SHAPES,
            "units" => UNITS,
            "broken" => "func f( {",
            "program" => "link a = message1; print(1);",
            "wrong" => "export func f() -> number { true }",
            _ => return Err(format!("no module '{module}'")),
        };
        Ok(File::new(format!("{module}.mist"), text))
    })
}

/// What a program prints, by the reference interpreter and by its MLOG.
fn printed(main: &str) -> String {
    let (program, analysis) = check_files(&mut sources(main)).unwrap();
    assert!(analysis.is_ok(), "{main}: {:?}", analysis.errors);
    let lowered = mist::ir::lower(&program, &analysis, false);
    let reference = interpret(&lowered, &interpreter::Options::default());
    let reference = reference.printed.concat();
    let compiled = compile_files(&mut sources(main), &mist::Options::default()).unwrap();
    let options = check::options(&compiled.program, &compiled.output);
    let run = Emulator::new(&compiled.output.text, options)
        .unwrap()
        .run(100_000, 1);
    assert_eq!(run.unwrap().printed.concat(), reference, "{main}");
    reference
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
        // A constant of a module at either end of a range, or both.
        (
            "import shapes; for v in [0, 1, 2] do { print(match v { ..shapes::UNIT => \"a\", shapes::UNIT..=shapes::UNIT => \"b\", _ => \"c\" }); }",
            "abc",
        ),
    ];
    assert_each(cases, |(source, expected)| printed(source) == *expected);
}

/// The errors, with the file of each.
fn problems(main: &str) -> Vec<String> {
    let mut sources = sources(main);
    let errors = match compile_files(&mut sources, &mist::Options::default()) {
        Err(CompileError::Source(errors)) => errors,
        Err(CompileError::Syntax(e)) => vec![e],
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
            ],
        ),
        (
            "import wrong;",
            &["wrong.mist:1:29: function 'wrong::f' returns a number, but its body has type bool"],
        ),
    ];
    assert_each(cases, |(source, expected)| problems(source) == *expected);
}
