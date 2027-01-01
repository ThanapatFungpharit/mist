//! What the language server's features answer (LSP.md).

use std::path::Path;

use mist::Options;
use mist::driver::compile_program;
use mist::semantics::analysis::BUILTIN_FUNCTIONS;
use mist::semantics::catalog::{BUILTIN_ENUMS, BUILTIN_STRUCTS, CONSTANTS, OPERATIONS, PROPERTIES};
use mist::semantics::types::BUILTIN_TYPES;
use mist::source::File;
use mist::syntax::ast::{ExprKind, ItemKind, ProcessorValue};
use mist::syntax::parse;
use mist::syntax::parser::DECLARING;
use mist::syntax::tokens::{KEYWORDS, TokenKind};
use mist::syntax::walk::{Node, walk};
use mist_lsp::descriptions::{self, EXAMPLES, FUNCTIONS, MEMBERS, SNIPPETS, TYPES, VARIABLES};
use mist_lsp::{
    Completion, CompletionKind, Document, Encoding, Files, Lines, OutlineKind, modifiers,
};
use mist_vm::{check, emulate};

const SHAPES: &str = "\
struct P { x: number, y: number }
enum S { Idle, Run }
func twice(p: &P) -> number { p.x * 2 }
let p = P { x: 1, y: 2 };
let s = S::Idle;
print(twice(&p));
";

/// The offset of `text`, in a source of plain ASCII.
fn at(source: &str, text: &str) -> usize {
    source.find(text).unwrap_or_else(|| panic!("no {text:?}"))
}

/// What can be written at the `|` in the source.
fn completions(source: &str) -> Vec<Completion> {
    let offset = at(source, "|");
    Document::new(&source.replacen('|', "", 1)).completions(offset)
}

fn labels(source: &str) -> Vec<String> {
    completions(source).into_iter().map(|c| c.label).collect()
}

/// The code and the description shown where `text` is.
fn hover(document: &Document, source: &str, text: &str) -> (String, String) {
    let found = document.hover(at(source, text));
    let found = found.unwrap_or_else(|| panic!("nothing on {text:?}"));
    (found.code, found.doc)
}

fn problems(source: &str) -> Vec<(usize, usize, String)> {
    let problems = Document::new(source).problems;
    problems
        .into_iter()
        .map(|p| (p.start, p.end, p.message))
        .collect()
}

/// A type that isn't written yet is one problem, and what is right is still described.
#[test]
fn an_impl_of_an_unknown_type_leaves_the_rest() {
    let source = "impl Stack<T> { func size(n: T) -> number { 1 } }\n\
                  let count = 2;\nprint(Stack::size(count));\n";
    assert_eq!(
        problems(source),
        [(5, 10, "unknown type 'Stack'".to_owned())]
    );
    let document = Document::new(source);
    assert_eq!(hover(&document, source, "count").0, "let count: number");
}

#[test]
fn errors_are_the_checkers() {
    assert_eq!(
        problems("let x: number = true;\nprint(y);\n"),
        [
            (16, 20, "expected a number, found a bool".to_owned()),
            (28, 29, "unknown name 'y'".to_owned()),
        ]
    );
    assert_eq!(problems(SHAPES), []);
    // A syntax error is the only one.
    assert_eq!(
        problems("let x = ;\nprint(y);"),
        [(8, 9, "expected an expression, found ';'".to_owned())]
    );
}

#[test]
fn positions_count_the_clients_units() {
    let source = "print(\"a\");\r\nprint(\"😀\"); z\n";
    let lines = Lines::new(source);
    let size = source.chars().count();
    let z = size - 2;
    for (name, character) in [("utf-32", 12), ("utf-16", 13), ("utf-8", 15)] {
        let encoding = Encoding::named(name).unwrap();
        assert_eq!(lines.position(z, encoding), (1, character));
        assert_eq!(lines.offset(1, character, encoding), z);
        // Past the end of a line stays on it, before its "\r\n".
        assert_eq!(lines.offset(0, 99, encoding), at(source, "\r"));
        assert_eq!(lines.offset(9, 0, encoding), size);
    }
}

#[test]
fn hovering_shows_the_declaration() {
    let document = Document::new(SHAPES);
    for (text, code) in [
        ("P", "struct P {\n    x: number,\n    y: number\n}"),
        ("x * 2", "(field) P.x: number"),
        ("twice(&p)", "func twice(p: &P) -> number"),
        ("p));", "let p: P"),
        ("p.x", "(parameter) p: &P"),
        ("Idle;", "S::Idle"),
        ("print", "func print(value, ...)"),
    ] {
        assert_eq!(hover(&document, SHAPES, text).0, code);
    }
}

#[test]
fn hovering_over_the_world() {
    let source = "ubind @poly as u { u.move(1, 2); }";
    let document = Document::new(source);
    for (text, code) in [
        ("@poly", "@poly: UnitType"),
        ("u.move", "(bound unit) u: Unit"),
        ("move", "Unit.move(\n    x: number,\n    y: number\n)"),
    ] {
        assert_eq!(hover(&document, source, text).0, code);
    }
}

#[test]
fn definition_and_references() {
    let document = Document::new(SHAPES);
    let places = ["x: number", "x * 2", "x: 1"].map(|text| {
        let start = at(SHAPES, text);
        (start, start + 1)
    });
    assert_eq!(document.definition(places[1].0), Some(places[0]));
    assert_eq!(document.references(places[0].0, true), places);
    assert_eq!(document.references(places[0].0, false), places[1..]);
    assert_eq!(document.definition(at(SHAPES, "print")), None);
}

#[test]
fn two_bindings_of_a_name_are_apart() {
    let source = "let a = 1;\nlet a = a + 1;\nprint(a);\n";
    let document = Document::new(source);
    assert_eq!(document.references(4, true), [(4, 5), (19, 20)]);
    assert_eq!(
        document.references(at(source, "a)"), true),
        [(15, 16), (32, 33)]
    );
}

#[test]
fn renaming() {
    let document = Document::new(SHAPES);
    let (declared, used) = (at(SHAPES, "p = P"), at(SHAPES, "p));"));
    assert_eq!(
        document.rename(declared, "origin").unwrap(),
        [
            (declared, declared + 1, "origin".to_owned()),
            (used, used + 1, "origin".to_owned())
        ]
    );
}

#[test]
fn a_constant_is_renamed_in_array_types_too() {
    let source =
        "const N = 2;\nfunc f(a: &Array<number, N>) -> number { a[N - 1] }\nlet a = [0; N];";
    let document = Document::new(source);
    assert_eq!(document.problems, []);
    let uses = (source.match_indices('N')).map(|(k, _)| (k, k + 1, "SIZE".to_owned()));
    assert_eq!(
        document.rename(at(source, "N"), "SIZE").unwrap(),
        uses.collect::<Vec<_>>()
    );
    let hover = document.hover(at(source, "N>")).unwrap();
    assert_eq!(hover.code, "const N: number = 2");
}

/// An enum stands for how many variants it has (SEMANTICS.md S49).
#[test]
fn an_enum_is_renamed_as_a_length_too() {
    let source = "enum Mode { A, B }\nlet mut n: Array<number, Mode> = [0; Mode];\n\
        let v: Vec<number, Mode> = Vec::new();\nn[Mode::B] = v.len;\nprint(n[1]);";
    let document = Document::new(source);
    assert_eq!(document.problems, []);
    let mut renamed = source.to_owned();
    let edits = document.rename(at(source, "Mode"), "State").unwrap();
    for (start, end, new) in edits.into_iter().rev() {
        renamed.replace_range(start..end, &new);
    }
    assert_eq!(renamed, source.replace("Mode", "State"));
}

/// `P { x }` names a field and a variable (GRAMMAR.md D21).
#[test]
fn a_field_shorthand_is_spelled_out() {
    let source = "struct P { x: number }\nlet x = 1;\nlet p = P { x };\nprint(p.x + x);";
    let renamed = |offset: usize| {
        let edits = Document::new(source).rename(offset, "a").unwrap();
        let mut text = source.to_owned();
        for (start, end, new) in edits.into_iter().rev() {
            text.replace_range(start..end, &new);
        }
        text
    };
    assert_eq!(
        renamed(at(source, "x = 1")),
        "struct P { x: number }\nlet a = 1;\nlet p = P { x: a };\nprint(p.x + a);"
    );
    assert_eq!(
        renamed(at(source, "x: number")),
        "struct P { a: number }\nlet x = 1;\nlet p = P { a: x };\nprint(p.a + x);"
    );
}

#[test]
fn the_length_of_an_array() {
    let source = "let a = [1, 2];\nprint(a.len);";
    let hover = Document::new(source).hover(at(source, "len")).unwrap();
    assert_eq!(hover.code, "(field) Array.len: number");
    assert_eq!(
        labels("let a = [1, 2];\nprint(a.|"),
        ["len", "index_where", "count", "sort_by"]
    );
}

#[test]
fn loops() {
    let source = "let a = [1];\nouter: for i, x in a {\n  while x > i { break outer; }\n  continue outer;\n}";
    let document = Document::new(source);
    assert_eq!(document.problems, []);
    let uses = source.match_indices("outer").map(|(k, _)| (k, k + 5));
    assert_eq!(
        document.references(at(source, "outer;"), true),
        uses.collect::<Vec<_>>()
    );
    let hover = |name| document.hover(at(source, name)).unwrap().code;
    assert_eq!(hover("outer"), "(label) outer");
    assert_eq!(hover("i {"), "(loop variable) i: number");
    let inside = labels("let a = [1];\nfor i, x in a {\n  |\n}");
    assert!(["i", "x"].iter().all(|n| inside.iter().any(|l| l == n)));
}

const REFUSED: &[(&str, &str, &str, &str)] = &[
    (
        "let a = 1;\nlet b = 2;\nprint(a + b);",
        "a",
        "b",
        "change what",
    ),
    ("let a = 1;\nprint(a);", "a", "if", "isn't a name"),
    ("let a = 1;\nprint(a);", "a", "a b", "isn't a name"),
    ("print(1);", "print", "show", "declared in this file"),
    (
        "expose job: number;\njob = 1;",
        "job",
        "work",
        "another processor",
    ),
];

#[test]
fn a_rename_that_changes_the_meaning_is_refused() {
    for (source, name, new, why) in REFUSED {
        let error = Document::new(source)
            .rename(at(source, name), new)
            .unwrap_err();
        assert!(error.0.contains(why), "{source}: {error}");
    }
    // It says which name, whatever it stands for.
    let source = "struct P { x: number, y: number }";
    let error = Document::new(source)
        .rename(at(source, "x"), "y")
        .unwrap_err();
    assert!(error.0.starts_with("renaming 'x' to 'y' would"), "{error}");
}

#[test]
fn the_outline() {
    let outline = Document::new(SHAPES).outline();
    let found: Vec<(&str, OutlineKind, Vec<&str>)> = outline
        .iter()
        .map(|o| {
            let children = o.children.iter().map(|c| &*c.name).collect();
            (&*o.name, o.kind, children)
        })
        .collect();
    assert_eq!(
        found,
        [
            ("P", OutlineKind::Struct, vec!["x", "y"]),
            ("S", OutlineKind::Enum, vec!["Idle", "Run"]),
            ("twice", OutlineKind::Function, vec![]),
            ("p", OutlineKind::Variable, vec![]),
            ("s", OutlineKind::Variable, vec![]),
        ]
    );
}

// The functions of a type (SEMANTICS.md S26).

const METHODS: &str = "\
struct P { x: number }
enum E { A }
impl P {
    // One from its position.
    func new(x: number) -> P { P { x } }
    // How far it is.
    func far(&self, from: number, twice: bool) -> number { self.x - from }
    func add(&mut self, n: number) { self.x += n; }
}
impl E { func next(self) -> E { self } }
let mut p = P::new(1);
p.add(2);
print(p.far(1, true), E::A.next() == E::A);
";

#[test]
fn methods_are_found_and_renamed() {
    let document = Document::new(METHODS);
    assert_eq!(document.problems, []);
    let far = "func P::far(&self, from: number, twice: bool) -> number";
    let hover = document.hover(at(METHODS, "far(1")).unwrap();
    assert_eq!(names_on_a_line(&hover.code), far);
    assert_eq!(hover.doc, "How far it is.");
    assert_eq!(
        document.definition(at(METHODS, "new(1")),
        Some((at(METHODS, "new(x"), at(METHODS, "new(x") + 3))
    );
    let edits = document.rename(at(METHODS, "far(1"), "away").unwrap();
    let starts: Vec<usize> = edits.iter().map(|(start, ..)| *start).collect();
    assert_eq!(starts, [at(METHODS, "far(&"), at(METHODS, "far(1")]);
    // The type is renamed where its functions are declared and called too.
    let edits = document.rename(at(METHODS, "P {"), "Q").unwrap();
    let uses = METHODS.matches('P').count();
    assert_eq!(edits.len(), uses);
    // `self` can't be, nor can a method take another's name.
    assert!(document.rename(at(METHODS, "self.x - "), "me").is_err());
    assert!(document.rename(at(METHODS, "add(2"), "far").is_err());
}

/// A declaration shown over several lines, on one.
fn names_on_a_line(code: &str) -> String {
    let words: Vec<&str> = code.split_whitespace().collect();
    words.join(" ").replace("( ", "(").replace(" )", ")")
}

// Generics (SEMANTICS.md S29).

const GENERIC: &str = "\
// Things in order.
struct Stack<T, const N> { items: Array<T, N>, len: number }
impl Stack<T, N> {
    // Adds one.
    func push(&mut self, item: T) { self.items[self.len % N] = item; self.len += 1; }
}
// The first.
func first<T>(a: T, b: T) -> T { let c = a; c }
let mut s: Stack<number, 4> = Stack { items: [0; 4], len: 0 };
s.push(first(1, 2));
let t: Stack<bool, 1> = Stack { items: [true], len: 1 };
print(first::<bool>(true, t.items[0]));
";

/// Where the `|` in `text` is, in the source above.
fn in_generic(text: &str) -> usize {
    at(GENERIC, &text.replace('|', "")) + at(text, "|")
}

#[test]
fn generic_declarations_are_described_as_written() {
    let document = Document::new(GENERIC);
    let shown = |text: &str| {
        let found = document.hover(in_generic(text));
        let found = found.unwrap_or_else(|| panic!("nothing on {text:?}"));
        (
            found
                .code
                .replace("(\n    ", "(")
                .replace(",\n    ", ", ")
                .replace("\n)", ")"),
            found.doc,
        )
    };
    let first = "func first<T>(a: T, b: T) -> T";
    assert_eq!(shown("|first(1"), (first.into(), "The first.".into()));
    assert_eq!(shown("|first::<"), (first.into(), "The first.".into()));
    let push = "func Stack<T, N>::push(&mut self, item: T)";
    assert_eq!(shown("s.|push"), (push.into(), "Adds one.".into()));
    let (code, doc) = shown(": |Stack<number");
    let stack = "struct Stack<T, const N> { items: Array<T, N>, len: number }";
    assert_eq!(code.split_whitespace().collect::<Vec<_>>().join(" "), stack);
    assert_eq!(doc, "Things in order.");
    assert_eq!(shown("a: |T").0, "(type parameter) T");
    // What a body is about comes from the first call.
    assert_eq!(shown("let |c").0, "let c: number");
    assert_eq!(shown("|t.items").0, "let t: Stack<bool, 1>");
}

#[test]
fn generic_names_are_told_apart() {
    let document = Document::new(GENERIC);
    let uses = |text: &str| document.references(in_generic(text), true).len();
    assert_eq!(uses("|first<T>"), 3);
    assert_eq!(uses("struct |Stack"), 6);
    assert_eq!(uses("func |push"), 2);
    assert_eq!(uses("{ |items: Array"), 5);
    assert_eq!(uses("func first<|T>"), 4);
    // An `impl` block names them anew.
    assert_eq!(uses("impl Stack<|T"), 2);
    assert_eq!(uses("impl Stack<T, |N"), 2);
    assert_eq!(uses("struct Stack<T, const |N"), 2);
}

#[test]
fn generic_functions_complete() {
    let found = labels(&format!("{GENERIC}|"));
    assert!(found.contains(&"first".to_owned()), "{found:?}");
    assert!(found.contains(&"Stack".to_owned()), "{found:?}");
    assert!(!found.iter().any(|name| name.contains('<')), "{found:?}");
    let methods = labels(&format!("{GENERIC}s.|"));
    assert_eq!(methods, ["items", "len", "push"]);
}

// `Vec` (SEMANTICS.md S31).

#[test]
fn the_library_is_described() {
    let source = "let mut v: Vec<number, 4> = Vec::new();\nv.push(1);\nprint(v[0], v.len);\n";
    let document = Document::new(source);
    assert_eq!(document.problems, []);
    let hover = document.hover(at(source, "push")).unwrap();
    assert!(hover.code.contains("push(\n    &mut self"), "{hover:?}");
    assert!(hover.doc.starts_with("Adds an element at the end."));
    assert!(
        document
            .hover(at(source, "Vec<"))
            .unwrap()
            .doc
            .contains("CAP")
    );
    // Its file is not on the disk.
    for name in ["push", "Vec<", "new", "len"] {
        assert!(document.foreign_definition(at(source, name)).is_none());
        assert_eq!(document.definition(at(source, name)), None);
        assert!(document.rename(at(source, name), "other").is_err());
    }
    let found = labels("|");
    assert!(found.contains(&"Vec".to_owned()), "{found:?}");
    let methods = labels(&format!("{source}v.|"));
    assert_eq!(methods[..2], ["len", "push"]);
    let functions = labels(&format!("{source}Vec::|"));
    assert!(functions.contains(&"from".to_owned()), "{functions:?}");
    let signature = labels(&format!("{source}for x in v {{ x| }}"));
    assert!(signature.contains(&"x".to_owned()), "{signature:?}");
}

/// The library's functions of `Vec`, arrays and numbers (SEMANTICS.md S56), also before the
/// program has the name of one.
#[test]
fn functions_with_a_test_are_offered() {
    let source = "let mut v: Vec<number, 4> = Vec::new();\nlet mut a = [3, 1];\nlet n = 5;\n";
    for (of, names) in [
        ("v", &["retain", "index_where", "count", "sort_by"][..]),
        ("a", &["index_where", "count", "sort_by"]),
        ("n", &["clamp", "rescale"]),
    ] {
        let found = labels(&format!("{source}{of}.|"));
        for name in names {
            assert!(found.iter().any(|l| l == name), "{of}.{name}: {found:?}");
        }
    }
    let source = format!("{source}a.sort_by(|x| *x);\nprint(n.clamp(0, 3));\n");
    let document = Document::new(&source);
    assert_eq!(document.problems, []);
    let (_, doc) = hover(&document, &source, "sort_by");
    assert!(doc.starts_with("Sorts by a number"), "{doc}");
    let (_, doc) = hover(&document, &source, "clamp");
    assert!(doc.starts_with("The number, but at least"), "{doc}");
    assert!(document.rename(at(&source, "clamp"), "other").is_err());
}

/// `Map` (SEMANTICS.md S50), but not one of the program's own.
#[test]
fn a_map_is_described() {
    let source = "let mut m: Map<number, number, 4> = Map::new();\nm.set(1, 2);\n";
    let document = Document::new(source);
    assert_eq!(document.problems, []);
    let hover = document.hover(at(source, "Map<")).unwrap();
    assert!(
        hover.code.starts_with("struct Map<K, V, const CAP>"),
        "{hover:?}"
    );
    let hover = document.hover(at(source, "set")).unwrap();
    assert!(hover.doc.starts_with("Gives `key` a value"), "{hover:?}");
    assert!(document.rename(at(source, "set"), "other").is_err());
    assert!(labels("|").contains(&"Map".to_owned()));
    let members = labels(&format!("{source}m.|"));
    assert_eq!(members[..2], ["len", "index_of"]);
    assert!(!members.contains(&"keys".to_owned()));
    let own = "struct Map { keys: number }\nlet m = Map { keys: 1 };\n";
    assert_eq!(labels(&format!("{own}m.|")), ["keys"]);
}

// Modules (GRAMMAR.md D28).

const AREAS: &str = "\
import shapes;
let p = shapes::Point { x: 1, y: 2 };
print(shapes::area(&p), shapes::SIDES, shapes::Kind::Dot == shapes::Kind::Line);
print(p.far());
";

const MODULE: &str = "\
// How many there are.
export const SIDES = 4;
// A place.
export struct Point { x: number, y: number }
export enum Kind { Dot, Line }
impl Point { func far(&self) -> number { hidden(self.x) } }
func hidden(x: number) -> number { x }
// Its size.
export func area(p: &Point) -> number { p.x * p.y }
";

fn with_module(source: &str) -> Document {
    let load = |module: &str| match module {
        "shapes" => Ok(File::new("/maps/shapes.mist", MODULE)),
        "broken" => Ok(File::new("/maps/broken.mist", "\nfunc")),
        _ => Err("there is none".to_owned()),
    };
    Document::open(source, Files::new("/maps/main.mist", load))
}

#[test]
fn names_of_modules_are_found_there() {
    let document = with_module(AREAS);
    assert_eq!(document.problems, []);
    let here = |text: &str| at(AREAS, &text.replace('|', "")) + at(text, "|");
    let shown = |text: &str| {
        let found = document
            .hover(here(text))
            .unwrap_or_else(|| panic!("{text}"));
        (found.code, found.doc)
    };
    let area = "func shapes::area(p: &shapes::Point) -> number";
    assert_eq!(
        shown("|area(").0.replace("\n", "").replace("    ", ""),
        area
    );
    assert_eq!(shown("|area(").1, "Its size.");
    assert_eq!(
        shown("|SIDES"),
        (
            "const SIDES: number = 4".into(),
            "How many there are.".into()
        )
    );
    assert_eq!(shown("|Point").1, "A place.");
    let declared = |text: &str| {
        let (module, (start, end)) = document.foreign_definition(here(text)).unwrap();
        assert_eq!(module.path, "/maps/shapes.mist");
        module.document.text(start, end)
    };
    for name in ["|area", "|SIDES", "|Point", "|Kind", "|Dot", "|far"] {
        assert_eq!(declared(name), name[1..], "{name}");
    }
    assert_eq!(declared("print(|shapes"), "");
    let refused = document.rename(here("|area"), "size").unwrap_err();
    assert_eq!(refused.0, "only names declared in this file can be renamed");
    let module = Document::new(MODULE);
    for name in ["SIDES", "Point {", "x: number, y", "Dot", "far", "area"] {
        let refused = module.rename(at(MODULE, name), "other").unwrap_err();
        assert!(refused.0.contains("is exported"), "{name}: {refused}");
    }
    assert!(module.rename(at(MODULE, "hidden(x"), "other").is_ok());
}

#[test]
fn modules_complete() {
    let labels = |source: &str| -> Vec<String> {
        let document = with_module(&source.replacen('|', "", 1));
        let found = document.completions(at(source, "|"));
        found.into_iter().map(|c| c.label).collect()
    };
    let exported = labels(&format!("{AREAS}shapes::|"));
    assert_eq!(exported, ["SIDES", "Point", "Kind", "area"]);
    assert_eq!(labels(&format!("{AREAS}shapes::Kind::|")), ["Dot", "Line"]);
    assert_eq!(labels(&format!("{AREAS}p.|")), ["x", "y", "far"]);
    let visible = labels(&format!("{AREAS}|"));
    assert!(visible.contains(&"shapes".to_owned()), "{visible:?}");
    assert!(
        !visible.iter().any(|name| name.contains(':')),
        "{visible:?}"
    );
    let source = format!("{AREAS}shapes::area(");
    let signature = with_module(&source).signature(source.len()).unwrap();
    assert_eq!(signature.doc, "Its size.");
}

/// What a module declares is shown and completed by the name the file gives it.
#[test]
fn a_module_with_another_name() {
    let read = |source: &str| {
        let load = |module: &str| match module {
            "lib/shapes" => Ok(File::new("/maps/lib/shapes.mist", MODULE)),
            _ => Err("there is none".to_owned()),
        };
        Document::open(source, Files::new("/maps/main.mist", load))
    };
    let source = "import lib/shapes as s;\nlet p = s::Point { x: 1, y: 2 };\nlet k = p;\nprint(s::area(&k), s::Kind::Dot == s::Kind::Line);\n";
    let document = read(source);
    assert_eq!(document.problems, []);
    let hover = document.hover(at(source, "area")).unwrap();
    let code = hover.code.replace('\n', "").replace("    ", "");
    assert_eq!(code, "func s::area(p: &s::Point) -> number");
    let hints = document.hints(0, source.len());
    assert!(hints.iter().any(|h| h.label == ": s::Point"), "{hints:?}");
    for name in ["shapes as", "s;", "s::area"] {
        let (module, place) = document.foreign_definition(at(source, name)).unwrap();
        assert_eq!((&*module.path, place), ("/maps/lib/shapes.mist", (0, 0)));
    }
    let labels = |end: &str| -> Vec<String> {
        let text = format!("{source}{end}");
        let found = read(&text).completions(text.len());
        found.into_iter().map(|c| c.label).collect()
    };
    assert_eq!(labels("s::"), ["SIDES", "Point", "Kind", "area"]);
    assert_eq!(labels("s::Kind::"), ["Dot", "Line"]);
    let visible = labels("");
    assert!(visible.contains(&"s".to_owned()), "{visible:?}");
    assert!(!visible.iter().any(|name| name.contains("shapes")));
    let call = format!("{source}s::area(");
    assert_eq!(read(&call).signature(call.len()).unwrap().doc, "Its size.");
    // A name that is taken isn't imported again.
    let unknown = "import lib/shapes as s;\nprint(shapes::SIDES);";
    assert_eq!(read(unknown).fixes(0, unknown.len()), []);
}

/// A file that one of its modules imports is no other than one that none does.
#[test]
fn a_file_that_its_module_imports() {
    let body = "\
// A place.
export struct P { x: number }
impl P { func far(&self, by: number) -> number { self.x * by } func new() -> P { P { x: 1 } } }
export enum Kind { A, B }
// Doubles.
export func twice(p: &P, times: number) -> number { p.x * 2 * times }
export const LIMIT = 3;
let p = P::new();
print(twice(&p, LIMIT), p.far(2), Kind::A == Kind::B);
";
    let read = |text: &str| {
        let load = |module: &str| match module {
            "back" => Ok(File::new(
                "/maps/back.mist",
                "import main; export func f(p: &main::P) -> number { p.x + main::LIMIT }",
            )),
            _ => Err("there is none".to_owned()),
        };
        Document::open(text, Files::new("/maps/main.mist", load))
    };
    // The names of both are as long, so that the offsets are the same.
    let import = "import back;\nback::f(&P { x: 1 });\n";
    let blank = " ".repeat(import.len());
    let (alone, imported) = (format!("{blank}{body}"), format!("{import}{body}"));
    let (one, two) = (read(&alone), read(&imported));
    assert_eq!((&one.problems, &two.problems), (&Vec::new(), &Vec::new()));
    for offset in import.len()..alone.len() {
        assert_eq!(one.hover(offset), two.hover(offset), "{offset}");
        assert_eq!(one.definition(offset), two.definition(offset), "{offset}");
        let signatures = (one.signature(offset), two.signature(offset));
        assert_eq!(signatures.0, signatures.1, "{offset}");
    }
    let all = |d: &Document| d.hints(import.len(), alone.len());
    assert_eq!(all(&one), all(&two));
    assert_eq!(one.outline(), two.outline());
    for end in [
        "P::",
        "Kind::",
        "p.",
        "twice(&p, ",
        "p.far(",
        "P { x: 1 }.",
        "",
    ] {
        let texts = [format!("{alone}{end}"), format!("{imported}{end}")];
        let [mut one, mut two] = texts.each_ref().map(|t| read(t).completions(t.len()));
        one.retain(|c| c.label != "back");
        two.retain(|c| c.label != "back");
        assert!(!one.is_empty(), "{end}");
        assert_eq!(one, two, "{end}");
        let [one, two] = texts.each_ref().map(|t| read(t).signature(t.len()));
        assert_eq!(one, two, "{end}");
    }
    let ends = [
        "match Kind::A { Kind::A => {} }",
        "P {};",
        "let q: Kind = p;",
    ];
    for end in ends {
        let texts = [format!("{alone}{end}"), format!("{imported}{end}")];
        let [one, two] = texts.each_ref().map(|t| read(t));
        assert!(!one.problems.is_empty(), "{end}");
        assert_eq!(one.problems, two.problems, "{end}");
        let fixes = |d: &Document| d.fixes(alone.len(), alone.len() + end.len());
        assert_eq!(fixes(&one), fixes(&two), "{end}");
    }
}

#[test]
fn a_mistake_in_a_module_shows_at_its_import() {
    let problems = with_module("import shapes;\nimport broken;").problems;
    assert_eq!(problems.len(), 1);
    let message =
        "in broken.mist:2:5: expected an identifier for the function name, found end of file";
    assert_eq!((problems[0].start, &*problems[0].message), (22, message));
}

#[test]
fn methods_in_the_outline() {
    let outline = Document::new(METHODS).outline();
    let block = outline.iter().find(|o| o.kind == OutlineKind::Impl);
    let block = block.unwrap();
    let functions: Vec<&str> = block.children.iter().map(|c| &*c.name).collect();
    assert_eq!((&*block.name, functions), ("P", vec!["new", "far", "add"]));
}

#[test]
fn methods_complete() {
    let at_the_end = |line: &str| labels(&format!("{METHODS}{line}"));
    assert_eq!(at_the_end("p.|"), ["x", "far", "add"]);
    assert_eq!(at_the_end("let q = P::|"), ["new"]);
    assert_eq!(at_the_end("let e = E::|"), ["A"]);
    assert_eq!(at_the_end("let e = E::A.|"), ["next"]);
    assert!(!at_the_end("|").iter().any(|l| l.contains("far")));
    let inside = "struct P { x: number } impl P { func f(&self) { self.| } }";
    assert_eq!(labels(inside), ["x", "f"]);
}

#[test]
fn methods_have_signatures_hints_and_tokens() {
    let signature = |line: &str| {
        let source = format!("{METHODS}{line}");
        Document::new(&source)
            .signature(source.chars().count())
            .unwrap()
    };
    let far = signature("print(p.far(1, ");
    assert_eq!(far.parameters, ["from: number", "twice: bool"]);
    assert_eq!((far.active, &*far.doc), (1, "How far it is."));
    let new = signature("let q = P::new(");
    assert_eq!(new.label, "func P::new(x: number) -> P");
    assert_eq!(new.doc, "One from its position.");
    let hinted = hinted(METHODS);
    assert!(hinted.contains("P::new(‹x:›1)"), "{hinted}");
    assert!(hinted.contains("p.far(‹from:›1, ‹twice:›true)"), "{hinted}");
    let tokens = tokens(METHODS);
    for line in [
        "new function declaration",
        "far method declaration",
        "self parameter readonly",
        "add method",
        "new function",
    ] {
        assert!(tokens.lines().any(|l| l == line), "{line} in {tokens}");
    }
}

// Completion.

/// What only a world processor can do is offered in its file only (MINDUSTRY.md
/// W10).
#[test]
fn world_operations_complete_in_a_world_file() {
    let offered = |source: &str| labels(source).contains(&"explode".to_owned());
    assert!(offered("processors { main: world } let x = |"));
    assert!(!offered("let x = |"));
}

#[test]
fn fields_complete_in_unfinished_code() {
    for line in [
        "a.|",
        "let q = a.|",
        "print(a.|",
        "if a.| ",
        "while a.|",
        "a.| = 3;",
    ] {
        let source =
            format!("struct A {{ x: number, y: bool }}\nlet a = A {{ x: 1, y: true }};\n{line}");
        assert_eq!(labels(&source), ["x", "y"], "{line}");
    }
}

#[test]
fn methods_variants_and_constants() {
    let has = |source: &str, label: &str| labels(source).iter().any(|l| l == label);
    assert!(has("ubind @poly as u { u.| }", "set_flag"));
    assert_eq!(labels("let p = Pick::Nea|")[..2], ["Nearest", "Farthest"]);
    assert_eq!(
        labels("enum S { Idle, Run }\nlet s = S::|"),
        ["Idle", "Run"]
    );
    assert!(has("let x = @cop|", "@copper"));
}

#[test]
fn names_in_scope() {
    let found = labels(
        "\
let top = 1;
func f(arg: number) {
    let before = 2;
    for i in 0..arg { print(i); }
    |
    let after = 3;
}
",
    );
    for (name, visible) in [
        ("f", true),
        ("arg", true),
        ("before", true),
        ("while", true),
        ("print", true),
        ("top", false),
        ("i", false),
        ("after", false),
    ] {
        assert_eq!(found.iter().any(|l| l == name), visible, "{name}");
    }
}

#[test]
fn no_completion_in_a_comment_or_a_string() {
    assert_eq!(labels("let a = 1; // a.|"), [""; 0]);
    assert_eq!(labels("print(\"a.|"), [""; 0]);
}

#[test]
fn the_likeliest_completions_come_first() {
    let found = labels("let gap = 1;\nfunc f() {}\n|");
    let order: Vec<_> = ["gap", "f", "Spot", "number", "while"]
        .iter()
        .map(|name| found.iter().position(|l| l == name).unwrap())
        .collect();
    assert!(order.is_sorted(), "{order:?}");
    assert_eq!(labels("print(@|")[0], "@this");
    assert_eq!(labels("print(@this.sensor(@|")[0], "@totalItems");
}

#[test]
fn a_keyword_brings_its_construct() {
    for (source, offered) in [("wh|", true), ("wh| x {}", false)] {
        let found = completions(source);
        let keyword = found.iter().find(|c| c.label == "while").unwrap();
        assert_eq!(!keyword.snippet.is_empty(), offered, "{source}");
    }
}

#[test]
fn a_completion_names_its_type() {
    let found = completions("let count = 1;\nprint(cou|);");
    let count = found.iter().find(|c| c.label == "count").unwrap();
    assert_eq!(count.detail, "number");
}

#[test]
fn signatures() {
    let signature = |source: &str| {
        let offset = at(source, "|");
        Document::new(&source.replacen('|', "", 1))
            .signature(offset)
            .unwrap()
    };
    let own = signature("func f(a: number, b: bool) {}\nf(max(1, 2), |");
    assert_eq!(own.label, "func f(a: number, b: bool)");
    assert_eq!(own.parameters, ["a: number", "b: bool"]);
    assert_eq!((own.active, &*own.doc), (1, ""));
    let method = signature("ubind @poly as u { u.move(1, |");
    assert_eq!(method.label, "Unit.move(x: number, y: number)");
    assert_eq!(method.active, 1);
    assert_eq!(method.doc, descriptions::of(FUNCTIONS, "Unit.move"));
    // A default is shown, and a call may stop before it (S27).
    let source = "func f(a: number, b: bool = true, c: str = \"x\") {}\nf(1, |";
    assert_eq!(
        signature(source).label,
        "func f(a: number, b: bool = true, c: str = \"x\")"
    );
    // Any number of values.
    let print = signature("print(1, 2, 3, |");
    assert_eq!(print.parameters, ["value", "..."]);
    assert_eq!(print.active, 1);
}

// Descriptions (L7).

const DOCUMENTED: &str = "\
// A header, which is about no name.

// A region of source text.
//
// Offsets count from 0.
struct Span {
    // Where it begins.
    start: number,
    end: number, // Where it ends.
    line: number,
}
enum Mode {
    Idle, // Nothing to do.
    Run,
}
let gap = 10;  // tiles between two strips
let near = 3;
// ----------
// Its length.
// ----------
func size(s: &Span) -> number { s.end - s.start }
// About the loop, not the variable.
for i in 0..2 { print(i); }
let span = Span { start: gap, end: near, line: 1 };
print(size(&span)); print(Mode::Idle == Mode::Run);
";

const COMMENTED: &[(&str, &str, &str)] = &[
    (
        "Span {",
        "struct Span {\n    start: number,\n    end: number,\n    line: number\n}",
        "A region of source text.\n\nOffsets count from 0.",
    ),
    (
        "start: gap",
        "(field) Span.start: number",
        "Where it begins.",
    ),
    ("end: near", "(field) Span.end: number", "Where it ends."),
    ("line: 1", "(field) Span.line: number", ""),
    ("Idle ==", "Mode::Idle", "Nothing to do."),
    ("Run)", "Mode::Run", ""),
    ("gap, ", "let gap: number", "tiles between two strips"),
    ("near, ", "let near: number", ""),
    ("size(&", "func size(s: &Span) -> number", "Its length."),
    ("i);", "(loop variable) i: number", ""),
];

#[test]
fn a_comment_describes_a_declaration() {
    let document = Document::new(DOCUMENTED);
    for (text, code, doc) in COMMENTED {
        let found = hover(&document, DOCUMENTED, text);
        assert_eq!((&*found.0, &*found.1), (*code, *doc), "{text}");
    }
}

#[test]
fn a_comment_above_fields_on_one_line_is_not_theirs() {
    let source = "// A point.\nstruct P { x: number, y: number } // unused\n";
    let document = Document::new(source);
    for (text, doc) in [("P {", "A point."), ("x:", ""), ("y:", "")] {
        assert_eq!(hover(&document, source, text).1, doc);
    }
}

#[test]
fn a_completion_has_the_description() {
    for (source, label, doc) in [
        ("|", "gap", "tiles between two strips"),
        ("|", "size", "Its length."),
        (
            "|",
            "Span",
            "A region of source text.\n\nOffsets count from 0.",
        ),
        ("|", "floor", descriptions::of(FUNCTIONS, "floor")),
        ("|", "Spot", &descriptions::shown(TYPES, "Spot")),
        ("span.|", "end", "Where it ends."),
        ("Mode::|", "Idle", "Nothing to do."),
        (
            "Pick::|",
            "Nearest",
            descriptions::of(MEMBERS, "Pick.Nearest"),
        ),
        (
            "@this.|",
            "sensor",
            &descriptions::shown(FUNCTIONS, "Building.sensor"),
        ),
        ("print(@|", "@mapw", descriptions::of(VARIABLES, "mapw")),
        (
            "@this.sensor(@|",
            "@health",
            descriptions::of(descriptions::PROPERTIES, "health"),
        ),
        (
            "@this.sensor(@|",
            "@type",
            descriptions::of(descriptions::PROPERTIES, "type"),
        ),
    ] {
        let found = completions(&format!("{DOCUMENTED}{source}"));
        let docs: Vec<&str> = found
            .iter()
            .filter(|c| c.label == label)
            .map(|c| &*c.doc)
            .collect();
        assert_eq!(docs, [doc], "{source} {label}");
    }
}

#[test]
fn hover_describes_the_built_ins() {
    let source = "ubind @poly as u { let s = u.locate_damaged(); let n: number = s.x; let e = \
                  u.locate_building(BlockGroup::Core, u.sensor(@dead)); print(@mapw); \
                  print(number(u.sensor(@dead))); \
                  print(u.sensor(@type) == @poly); }";
    let document = Document::new(source);
    assert_eq!(document.problems, []);
    for (text, code, table, name) in [
        (
            "locate_damaged",
            "Unit.locate_damaged() -> Spot",
            FUNCTIONS,
            "Unit.locate_damaged",
        ),
        ("number", "number", TYPES, "number"),
        (
            "number(u",
            "func number(value: bool | enum) -> number",
            FUNCTIONS,
            "number",
        ),
        ("x;", "(field) Spot.x: number", MEMBERS, "Spot.x"),
        ("Core", "BlockGroup::Core", MEMBERS, "BlockGroup.Core"),
        ("@dead", "@dead: bool", descriptions::PROPERTIES, "dead"),
        (
            "@type",
            "@type: Block or UnitType",
            descriptions::PROPERTIES,
            "type",
        ),
        (
            "sensor",
            "Unit.sensor(what: Property | Item | Liquid | UnitType | Block)",
            FUNCTIONS,
            "Unit.sensor",
        ),
        ("@mapw", "@mapw: number", VARIABLES, "mapw"),
        ("print", "func print(value, ...)", FUNCTIONS, "print"),
    ] {
        let found = hover(&document, source, text);
        // The example of `number` is the function's.
        let described = if table == TYPES {
            descriptions::of(table, name).to_owned()
        } else {
            descriptions::shown(table, name)
        };
        assert_eq!((&*found.0, &*found.1), (code, &*described));
        assert!(!found.1.is_empty());
    }
}

#[test]
fn every_built_in_has_a_description() {
    let check = |table: descriptions::Table, names: Vec<String>| {
        let mut described: Vec<String> = table.iter().map(|(n, _)| (*n).to_owned()).collect();
        let mut names = names;
        described.sort();
        names.sort();
        assert_eq!(described, names);
    };
    let owned = |name: &&str| (*name).to_owned();
    // Those that a program can't call have none.
    let operations = OPERATIONS
        .iter()
        .map(|op| op.name)
        .filter(|n| !["ubind", "found_unit", "found_building"].contains(n));
    let functions = BUILTIN_FUNCTIONS.keys().copied().chain(operations);
    check(FUNCTIONS, functions.map(str::to_owned).collect());
    let properties = PROPERTIES.iter().map(|(n, _)| n).chain([&"type"]);
    check(descriptions::PROPERTIES, properties.map(owned).collect());
    let variables = CONSTANTS.iter().filter(|(_, t)| !t.is_named());
    check(VARIABLES, variables.map(|(n, _)| owned(n)).collect());
    let mut types: Vec<String> = BUILTIN_TYPES.iter().map(ToString::to_string).collect();
    types.extend(["Array", "Vec", "Map", "Option", "Result", "Range"].map(str::to_owned));
    types.extend(BUILTIN_ENUMS.iter().map(|(n, _)| owned(n)));
    types.extend(BUILTIN_STRUCTS.iter().map(|(n, _)| owned(n)));
    check(TYPES, types);
    let mut members = vec!["Array.len".to_owned()];
    for (e, variants) in &*BUILTIN_ENUMS {
        members.extend(variants.iter().map(|v| format!("{e}.{v}")));
    }
    for (s, fields) in BUILTIN_STRUCTS {
        members.extend(fields.iter().map(|(f, _)| format!("{s}.{f}")));
    }
    check(MEMBERS, members);
}

#[test]
fn a_range_and_a_part_of_an_array() {
    let source = "let r = 0..4;\nlet part = [1, 2, 3][1..];\nprint(r.start, part[0]);\n";
    let document = Document::new(source);
    assert_eq!(hover(&document, source, "r = ").0, "let r: Range");
    assert_eq!(
        hover(&document, source, "part = ").0,
        "let part: Array<number, 2>"
    );
    let methods = labels(&source.replace("r.start", "r.|"));
    assert!(methods.contains(&"contains".to_owned()), "{methods:?}");
}

#[test]
fn traits_and_their_uses() {
    let source = "// Has a size.\ntrait Shape { func area(&self) -> number; func twice(&self) -> number { self.area() * 2 } }\n\
                  struct S { x: number }\nimpl Shape for S { func area(&self) -> number { self.x } }\n\
                  func f<T: Shape>(t: &T) -> number { t.twice() }\nlet s = S { x: 1 };\nprint(f(&s), s.twice());\n";
    let document = Document::new(source);
    assert_eq!(document.problems, []);
    let (code, doc) = hover(&document, source, "Shape for");
    assert_eq!(
        (&*code, &*doc),
        ("trait Shape { func area, func twice }", "Has a size.")
    );
    assert_eq!(document.references(at(source, "Shape>"), true).len(), 3);
    assert!(document.rename(at(source, "Shape {"), "Form").is_ok());
    let outline = document.outline();
    assert_eq!(outline[0].children.len(), 2);
    let methods = labels(&source.replace("s.twice()", "s.|"));
    assert!(methods.contains(&"twice".to_owned()), "{methods:?}");
}

#[test]
fn functions_of_built_in_types() {
    let source = "impl number { const TEN = 10; func half(self) -> number { self / 2 } func ten() -> number { 10 } }\n\
                  impl Array<T, N> { func first(&self) -> T { self[0] } }\nlet n = 4;\nlet a = [1, 2];\nprint(n.half(), a.first());\n";
    let document = Document::new(source);
    assert_eq!(document.problems, []);
    assert_eq!(
        labels(&source.replace("n.half()", "n.|")),
        ["half", "clamp", "rescale"]
    );
    assert_eq!(
        labels(&source.replace("a.first()", "a.|")),
        ["len", "first", "index_where", "count", "sort_by"]
    );
    assert_eq!(
        labels(&source.replace("n.half()", "number::|")),
        ["TEN", "HUGE", "MAX_INT", "ten"]
    );
    let (code, _) = hover(&document, source, "half()");
    assert!(code.contains("half(self"), "{code}");
}

#[test]
fn another_name_for_a_type() {
    let source = "struct V { x: number }\n// A pair.\ntype Two<T> = (T, V);\ntype W = V;\n\
                  func f(a: Two<V>) -> W { W { x: a.1.x } }\nprint(f((V { x: 1 }, V { x: 2 })).x);\n";
    let document = Document::new(source);
    assert_eq!(document.problems, []);
    let (code, doc) = hover(&document, source, "Two<V>");
    assert_eq!((&*code, &*doc), ("type Two<T> = (T, V);", "A pair."));
    assert_eq!(document.references(at(source, "W = V"), true).len(), 3);
    let edits = document
        .rename(at(source, "V {"), "Vector")
        .expect("a new name");
    assert_eq!(edits.len(), 6);
    assert!(labels(&source.replace("print(", "|print(")).contains(&"Two".to_owned()));
}

#[test]
fn a_function_in_another_is_seen_there() {
    let source = "func area(w: number) -> number {\n    // Not below 0.\n    func least(x: number) \
                  -> number { max(x, 0) }\n    let y = 1;\n    least(w) + y\n}\nprint(area(1));\n";
    let inside = labels(&source.replace("least(w)", "|least(w)"));
    assert!(inside.contains(&"least".to_owned()) && inside.contains(&"w".to_owned()));
    let within = labels(&source.replace("max(x", "|max(x"));
    assert!(within.contains(&"x".to_owned()) && !within.contains(&"w".to_owned()));
    let outside = labels(&source.replace("print(", "|print("));
    assert!(!outside.iter().any(|l| l.contains("least")));

    let document = Document::new(source);
    let outline = document.outline();
    assert_eq!(outline.len(), 1);
    assert_eq!(outline[0].children[0].name, "least");
    let (code, doc) = hover(&document, source, "least(w)");
    assert!(code.contains("least(x: number) -> number"), "{code}");
    assert_eq!(doc, "Not below 0.");
    assert_eq!(document.references(at(source, "least(w)"), true).len(), 2);
}

#[test]
fn a_named_argument_is_its_parameter() {
    let source =
        "func aim(x: number, fire: bool = false) { print(x, fire); }\naim(1, fire: true);\n";
    let document = Document::new(source);
    let used = source.rfind("fire").unwrap();
    let found = document.references(used, true);
    let starts: Vec<usize> = found.iter().map(|(start, _)| *start).collect();
    let all: Vec<usize> = source.match_indices("fire").map(|(at, _)| at).collect();
    assert_eq!(starts, all);
}

#[test]
fn a_snippet_is_a_construct() {
    for (keyword, snippet) in SNIPPETS {
        let is_keyword = KEYWORDS.iter().any(|k| k.text() == *keyword);
        // These go on with what is before them.
        let before = match *keyword {
            "release" => "ubind @poly as u ",
            "step" => "for i in 0..10 ",
            "operator" => "impl Unit { ",
            "overload" => "impl Unit { func name(self) {} ",
            _ => "",
        };
        assert!(
            is_keyword
                || !before.is_empty()
                || ["loop", "draw"].contains(keyword)
                || DECLARING.contains(keyword),
            "{keyword}"
        );
        // `${1:name}` is `name`, and `$0` nothing.
        let mut text = before.to_owned();
        let mut rest = *snippet;
        while let Some((before, after)) = rest.split_once('$') {
            text += before;
            rest = match after.strip_prefix('{') {
                Some(field) => {
                    let (inside, after) = field.split_once('}').unwrap();
                    text += inside.split_once(':').unwrap().1;
                    after
                }
                None => &after[1..],
            };
        }
        text += rest;
        if ["operator", "overload"].contains(keyword) {
            text += " }";
        }
        assert!(parse(&text).is_ok(), "{text}");
    }
}

// Inlay hints (L8).

/// The source with its hints written in, between `‹›`.
fn hinted(source: &str) -> String {
    let mut chars: Vec<char> = source.chars().collect();
    let hints = Document::new(source).hints(0, chars.len());
    for h in hints.iter().rev() {
        chars.splice(h.offset..h.offset, format!("‹{}›", h.label).chars());
    }
    chars.into_iter().collect()
}

const HINTS: &[&str] = &[
    "let a‹: number› = 1;",
    "let mut a‹: Array<number, 2>› = [1, 2];",
    "let a: number = 1;",
    "for i‹: number› in 0..3 { print(i); }",
    "let a‹: number› = min(1, 2);",
    "let u‹: Unit› = @unit; u.move(‹x:›1, ‹y:›(2 + 3) * 4);",
    "let x‹: number› = 1; let u‹: Unit› = @unit; u.move(x, ‹y:›(x));",
    "link b = cell1; @unit.move(b.sensor(@x), ‹y:›b.sensor(@x));",
    "wait(‹seconds:›0.5);",
    "let a‹: number› = 1; wait(a);",
    "let u‹: Unit› = @unit; let s‹: Spot› = u.locate_ore(@copper);",
    "struct P { x: number, y: number }\nenum S { Idle, Run }\nfunc twice(p: &P) -> number { p.x * 2 }\nlet p = P { x: 1, y: 2 };\nlet s = S::Idle;\nprint(twice(&p));\n",
    "func f(a: number, p: &mut number) { *p = a; } let mut p‹: number› = 1; f(‹a:›max(1, 2), &mut p);",
    "func f(a: number, b: number = 1) {}\nf(‹a:›1);",
    // A type with an error in it isn't shown.
    "let a = nothing;",
    "let a = [nothing, nothing];",
    // Nor are the names when their number is wrong.
    "func f(a: number, b: number) {}\nf(1);",
    // What doesn't parse takes only its own with it (L11).
    "let a‹: number› = 1; let b = ;",
];

#[test]
fn hints() {
    for shown in HINTS {
        let mut hidden = String::new();
        let mut rest = *shown;
        while let Some((before, after)) = rest.split_once('‹') {
            hidden += before;
            rest = after.split_once('›').unwrap().1;
        }
        hidden += rest;
        assert_eq!(hinted(&hidden), *shown);
    }
}

#[test]
fn hints_of_a_range() {
    let source = "let a = 1;\nlet b = 2;\nlet c = 3;\n";
    let hints = Document::new(source).hints(at(source, "let b"), at(source, "let c") - 1);
    let offsets: Vec<usize> = hints.iter().map(|h| h.offset).collect();
    assert_eq!(offsets, [at(source, " = 2")]);
}

// Semantic tokens (L9).

/// Each token's text, kind and modifiers, a line each.
fn tokens(source: &str) -> String {
    let document = Document::new(source);
    let mut lines = String::new();
    for t in document.semantic_tokens() {
        lines += &format!("{} {}", document.text(t.start, t.end), t.kind.name());
        for (k, name) in modifiers::ALL.iter().enumerate() {
            if t.modifiers >> k & 1 == 1 {
                lines += &format!(" {name}");
            }
        }
        lines.push('\n');
    }
    lines
}

#[test]
fn semantic_tokens() {
    assert_eq!(
        tokens(SHAPES),
        "\
P struct declaration
x property declaration
number type defaultLibrary
y property declaration
number type defaultLibrary
S enum declaration
Idle enumMember declaration
Run enumMember declaration
twice function declaration
p parameter declaration readonly
P struct
number type defaultLibrary
p parameter readonly
x property
p variable declaration readonly
P struct
x property
y property
s variable declaration readonly
S enum
Idle enumMember
print function defaultLibrary
twice function
p variable readonly
"
    );
    assert_eq!(tokens("let a = ;"), "");
}

#[test]
fn semantic_tokens_of_the_world() {
    let source = "\
link c = cell1;
expose n: number;
let mut h = c.sensor(@health);
h = c.sensor(@copper);
n = h;
wait(1);
ubind @poly as u {
    let s = u.locate_building(BlockGroup::Core, false);
    print(s.found);
}
";
    assert_eq!(Document::new(source).problems, []);
    assert_eq!(
        tokens(source),
        "\
c variable declaration readonly
n variable declaration
number type defaultLibrary
h variable declaration
c variable readonly
sensor method defaultLibrary
@health property readonly defaultLibrary
h variable
c variable readonly
sensor method defaultLibrary
@copper variable readonly defaultLibrary
n variable
h variable
wait function defaultLibrary
@poly variable readonly defaultLibrary
u variable declaration readonly
s variable declaration readonly
u variable readonly
locate_building method defaultLibrary
BlockGroup enum defaultLibrary
Core enumMember defaultLibrary
print function defaultLibrary
s variable readonly
found property defaultLibrary
"
    );
}

#[test]
fn types_of_impl_blocks_have_semantic_tokens() {
    let source = "impl Unit { func same(self) -> Self { self } }";
    let found = tokens(source);
    assert!(found.starts_with("Unit type defaultLibrary\n"), "{found}");
    assert!(found.contains("\nSelf type\n"), "{found}");
}

#[test]
fn every_name_in_the_examples_is_told_apart() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut found = 0;
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "mist") {
            continue;
        }
        found += 1;
        let document = Document::new(&std::fs::read_to_string(&path).unwrap());
        let size = document.lines.chars().len();
        assert!(document.hints(0, size).iter().all(|h| !h.label.is_empty()));
        let tokens = document.semantic_tokens();
        assert!(!tokens.is_empty());
        assert!(tokens.windows(2).all(|w| w[0].end <= w[1].start));
        // But for the processors and their kinds, the blocks of links, which
        // are the game's, the folders of imports, the labels of loops, which
        // the protocol has no kind for, and the words that are only sometimes
        // keywords, such as the `release` of `ubind`.
        let program = document.program().unwrap();
        let mut allowed = vec!["release", "step", "draw", "operator", "overload"];
        allowed.extend(DECLARING);
        for item in program.items() {
            match &item.kind {
                ItemKind::Link(l) => allowed.push(&l.block),
                ItemKind::Remote(r) => allowed.push(&r.block),
                ItemKind::Import(i) => allowed.extend(i.path.rsplit('/').skip(1)),
                ItemKind::Processors(p) => {
                    for entry in &p.entries {
                        allowed.push(&entry.name);
                        if let ProcessorValue::Kind(kind) = &entry.value {
                            allowed.push(kind);
                        }
                    }
                }
                _ => {}
            }
        }
        allowed.extend(walk(Node::Program(program)).filter_map(|node| {
            match node {
                Node::Expr(e) => match &e.kind {
                    ExprKind::While { label, .. } | ExprKind::Repeat { label, .. } => {
                        label.as_ref()
                    }
                    ExprKind::For(node) => node.label.as_ref(),
                    _ => None,
                },
                _ => None,
            }
            .map(|label| &*label.name)
        }));
        for t in document.tokens() {
            let known = tokens.iter().any(|s| s.start == t.span.start);
            assert!(
                t.kind != TokenKind::Ident || known || allowed.contains(&&*t.text),
                "{}: {}",
                path.display(),
                t.text
            );
        }
    }
    assert!(found > 5);
}

/// The source after Enter was pressed at the `|`, with the cursor where the
/// edits leave it: after an edit that ends there, before one that starts there.
fn entered(source: &str) -> String {
    let offset = at(source, "|");
    let text = source.replacen('|', "", 1);
    let mut edits = Document::new(&text).on_enter(offset, "    ");
    edits.reverse();
    let mut text = text;
    let mut cursor = offset;
    for e in edits {
        text.replace_range(e.start..e.end, &e.text);
        if e.start < offset {
            cursor = cursor + e.text.len() - (e.end - e.start);
        }
    }
    text.insert(cursor, '|');
    text
}

#[test]
fn enter_ends_a_statement() {
    for (before, after) in [
        ("let x = 1\n|", "let x = 1;\n|"),
        ("let x = 1 // One.\n|", "let x = 1; // One.\n|"),
        ("let x = 1\n|\nprint(2);", "let x = 1;\n|\nprint(2);"),
        ("link d = message1\n|", "link d = message1;\n|"),
        (
            "func f() {\n    x = 1\n    |\n}",
            "func f() {\n    x = 1;\n    |\n}",
        ),
        // The line before was the block's value until now.
        (
            "if a {\n    f()\n    g(1)\n    |\n}",
            "if a {\n    f();\n    g(1)\n    |\n}",
        ),
        (
            "if a {\n    f()\n    x = 1\n    |\n}",
            "if a {\n    f();\n    x = 1;\n    |\n}",
        ),
        // Of a file with Windows line ends.
        (
            "if a {\r\n    f()\r\n    x = 1\r\n    |\r\n}",
            "if a {\r\n    f();\r\n    x = 1;\r\n    |\r\n}",
        ),
    ] {
        assert_eq!(entered(before), after);
    }
}

#[test]
fn enter_opens_a_block() {
    for (line, header) in [
        ("if a", "if a {"),
        ("if a {} else if b", "if a {} else if b {"),
        ("if a {} else", "if a {} else {"),
        ("while a < 1", "while a < 1 {"),
        ("for i in 0..3", "for i in 0..3 {"),
        (
            "func f(x: number) -> number",
            "func f(x: number) -> number {",
        ),
        ("match a", "match a {"),
        ("struct P", "struct P {"),
        ("repeat", "repeat {"),
        ("if a // Why.", "if a { // Why."),
    ] {
        assert_eq!(
            entered(&format!("{line}\n|")),
            format!("{header}\n    |\n}}")
        );
    }
    assert_eq!(
        entered("func f() {\n    if a\n    |\n}"),
        "func f() {\n    if a {\n        |\n    }\n}"
    );
}

#[test]
fn enter_leaves_the_rest_alone() {
    for source in [
        "|",
        "\n|",
        "let x = 1;\n|",
        "let x =\n|",
        "let x = 1 +\n|",
        "f(1,\n|",
        "f(1\n|",
        "let a = [1, 2\n|]",
        "// A comment\n|",
        "let s = \"open\n|",
        "if a {\n    |\n}",
        "func f() -> number {\n    1\n    |\n}",
        // Enter within a line, and an error further up.
        "let x = 1\n| + 2;",
        "let = 1;\nlet x = 1\n|",
        "if a\n|\n{ }",
    ] {
        assert_eq!(entered(source), source);
    }
}

// Closures (SEMANTICS.md S32).

const CLOSURES: &str = "\
// Calls `f` for each.
func each(a: &Array<number, 2>, f: func(number, number)) { for i, x in a { f(i, x); } }
let mut total = 0;
each(&[1, 2], |i, x| { total += x * i; });
";

#[test]
fn closures_are_described() {
    let document = Document::new(CLOSURES);
    assert_eq!(document.problems, []);
    let hover = |text: &str| document.hover(at(CLOSURES, text)).unwrap().code;
    assert_eq!(hover("f(i, x)"), "(parameter) f: func(number, number)");
    assert_eq!(hover("x * i"), "(parameter) x: number");
    let declared = document.definition(at(CLOSURES, "f(i, x)")).unwrap();
    assert_eq!(declared.0, at(CLOSURES, "f: func"));
    assert_eq!(document.references(at(CLOSURES, "total +="), true).len(), 2);
    let hints = document.hints(at(CLOSURES, "each(&[1"), CLOSURES.len());
    let hints: Vec<(usize, &str)> = hints.iter().map(|h| (h.offset, &*h.label)).collect();
    assert_eq!(
        hints,
        [
            (at(CLOSURES, "&[1"), "a:"),
            (at(CLOSURES, "|i, x|"), "f:"),
            (at(CLOSURES, ", x| "), ": number"),
            (at(CLOSURES, "| { total"), ": number"),
        ]
    );
}

#[test]
fn closures_complete() {
    let labels = |from: &str, to: &str| -> Vec<String> {
        let source = CLOSURES.replace(from, to);
        let offset = at(&CLOSURES.replace(from, "$"), "$");
        let found = Document::new(&source).completions(offset);
        found.into_iter().map(|c| c.label).collect()
    };
    let found = labels("x * i; }", "; }");
    for name in ["i", "x", "total", "each"] {
        assert!(found.contains(&name.to_owned()), "{name}: {found:?}");
    }
    let found = labels("f(i, x); ", "");
    assert!(found.contains(&"f".to_owned()), "{found:?}");
    let active = |source: &str| {
        let document = Document::new(source);
        document.signature(source.len()).unwrap().active
    };
    let declaration = &CLOSURES[..at(CLOSURES, "let mut")];
    assert_eq!(active(&format!("{declaration}each(&[1, 2], |i, ")), 1);
    assert_eq!(active(&format!("{declaration}each(|i, x| i | x, ")), 1);
}

// What is left beside a syntax error (L11).

/// The names a hover finds, marked in a source that doesn't parse.
fn legible(source: &str) -> String {
    let document = Document::new(source);
    assert!(document.program().is_none(), "{source} parses");
    assert!(!document.problems.is_empty());
    let mut chars: Vec<char> = source.chars().collect();
    for t in document.semantic_tokens().iter().rev() {
        assert!(document.hover(t.start).is_some());
        chars.insert(t.end, '›');
        chars.insert(t.start, '‹');
    }
    chars.into_iter().collect()
}

#[test]
fn names_are_known_beside_a_syntax_error() {
    for shown in [
        // The statement being written, before another.
        "let ‹a› = 1;\nlet b = \nlet ‹c› = ‹a›;",
        "let ‹a› = 1;\nprint(a, \nlet ‹c› = ‹a›;",
        "let ‹a› = 1;\nif a < \nlet ‹c› = ‹a›;",
        "let ‹a› = 1; let b = [0; ];\nlet ‹c› = ‹a›;",
        // What is only missing a `;` or a bracket is kept.
        "let ‹a› = 1\nlet ‹c› = ‹a›;",
        "let ‹a› = 1;\n‹print›(‹a›)",
        "func ‹f›(‹n›: ‹number›) {\n    ‹print›(‹n›);\n\nfunc ‹g›() { ‹f›(1); }",
        "func ‹f›(‹n›: ‹number›)\n    ‹print›(‹n›);\n}\nfunc ‹g›() { ‹f›(1); }",
        "func ‹f›(‹n›: ‹number›) {\n    ‹print›(‹n›); // here",
        // A header loses its block, but not what is in it.
        "let ‹a› = 1;\nif a < { ‹print›(‹a›); }",
        "let ‹a› = 1;\nwhile a < a / {\n    ‹print›(‹a›);\n}\n‹print›(‹a›);",
        "let ‹a› = 1;\nif ‹a› { ‹print›(‹a›); } else if { ‹print›(‹a›); }",
        // A field, or an arm.
        "struct ‹P› { ‹x›: ‹number›, y: , ‹z›: ‹number› }\nfunc ‹f›(‹p›: &‹P›) { ‹print›(‹p›.‹z›); }",
        "let ‹a› = 1;\nmatch ‹a› { 1 => ‹print›(‹a›), 2 => , _ => ‹print›(2) }",
        // One brace too many.
        "let ‹a› = 1;\n}\n‹print›(‹a›);",
        // What the lexer can't read.
        "let ‹a› = 1;\nprint(\"a);\nlet ‹c› = ‹a›;",
        "let ‹a› = 1;\r\nprint(\"a);\r\nlet ‹c› = ‹a›;",
        "let ‹a› = 1;\n/* one\nlet ‹c› = ‹a›;",
        // Several at once.
        "let ‹a› = 1;\nlet b = ;\nlet ‹c› = ‹a›;\nlet d = );\n‹print›(‹c›);",
    ] {
        let hidden = shown.replace(['‹', '›'], "");
        assert_eq!(legible(&hidden), *shown);
    }
}

#[test]
fn features_go_on_beside_a_syntax_error() {
    let source = "// One.\nlet a = 1;\nlet b = ;\nfunc f(n: number) {}\nf(a);\n";
    let document = Document::new(source);
    let a = at(source, "a = 1");
    let used = at(source, "a);");
    assert_eq!(document.definition(used), Some((a, a + 1)));
    assert_eq!(document.references(a, true).len(), 2);
    assert_eq!(hover(&document, source, "a);").1, "One.");
    let outline = document.outline();
    let names: Vec<&str> = outline.iter().map(|o| &*o.name).collect();
    assert_eq!(names, ["a", "f"]);
    // Whether a new name would mean the same can't be told.
    let refused = document.rename(a, "z").unwrap_err().0;
    assert!(refused.starts_with("correct the syntax error"), "{refused}");
}

#[test]
fn words_for_one_place_are_offered_there() {
    for source in [
        "ubind @poly as u |",
        "ubind @poly as u r| {}",
        "ubind (if @tick > 5 { @poly } else { @mono }) as u rel|",
        "let a = 1;\nwhile true { ubind @poly as release | }",
    ] {
        assert_eq!(labels(source), ["release"], "{source}");
    }
    for source in [
        "for i in 0..10 |",
        "for i in 0..=10 s| {}",
        "for i in 0..(2 + 3) st|",
        "func f(a: [number; 3]) { for i in 10..a[0] | }",
    ] {
        assert_eq!(labels(source), ["step"], "{source}");
    }
    for source in [
        "|",
        "ubind |",
        "ubind @poly as u release { | }",
        "ubind @poly as u { | }",
        "ubind @poly as u {} |",
        "draw display1 as d |",
        "for i in |",
        "for i in 0..|",
        "for i in 0..10 + |",
        "for i in 0..10 step |",
        "for i in 0..10 step 2 |",
        "for i in 0..10 { | }",
        "for i in 0..10 {} |",
        "let a = [1, 2, 3];\nfor i in a[0..2] |",
        "for i in 0..2 { }\nlet a = 1 |",
    ] {
        let found = labels(source);
        assert!(
            !found.iter().any(|l| l == "release" || l == "step"),
            "{source}"
        );
    }
    // The block comes along where nothing follows.
    let snippet = |source| completions(source)[0].snippet;
    assert_eq!(snippet("ubind @poly as u |"), "release {\n    $0\n}");
    assert_eq!(snippet("ubind @poly as u | {}"), "");
    assert!(
        completions("ubind @poly as u |")[0]
            .doc
            .contains("Gives the unit back")
    );
}

#[test]
fn completion_goes_on_beside_a_syntax_error() {
    let has = |source: &str, name: &str| labels(source).iter().any(|l| l == name);
    // Before the cursor, or after it.
    assert!(has("let b = ;\nlet apple = 1;\nprint(|);\n", "apple"));
    assert!(has(
        "struct P { x: number }\nlet b = ;\nlet p = P { x: 1 };\np.|\n",
        "x"
    ));
    let after = "print(la|\nlet b = ;\nfunc later() -> number { 1 }\n";
    assert!(has(after, "later"));
    let source = "let b = ;\nfunc f(n: number) {}\nf(\n";
    let document = Document::new(source);
    let signature = document.signature(at(source, "f(\n") + 2).unwrap();
    assert_eq!(signature.label, "func f(n: number)");
}

#[test]
fn every_syntax_error_is_a_problem() {
    let source = "let a = ;\nlet b = 1;\nlet c = );\n";
    let starts: Vec<usize> = problems(source).iter().map(|p| p.0).collect();
    assert_eq!(starts, [8, 29]);
    // Line ends of Windows are two characters.
    let source = source.replace('\n', "\r\n");
    let starts: Vec<usize> = problems(&source).iter().map(|p| p.0).collect();
    assert_eq!(starts, [8, 31]);
}

/// The value that a pattern takes apart has no name to show (GRAMMAR.md D33).
#[test]
fn patterns_where_a_name_is_declared() {
    let source = "\
func add((a, b): (number, number), _: number) -> number { a + b }
for (x, y) in [(1, 2)] { print(x, y); }
let t = add((1, 2), 3);
let f = |(p, q): (number, number), _: number| p + q;
print(f((t, 1), 2));
";
    let document = Document::new(source);
    assert!(document.problems.is_empty(), "{:?}", document.problems);
    let shown = "func add(_: (number, number), _: number) -> number";
    let spread = "func add(\n    _: (number, number),\n    _: number\n) -> number";
    assert_eq!(hover(&document, source, "add((1").0, spread);
    let signature = document.signature(at(source, "add((1") + 4).unwrap();
    assert_eq!(signature.label, shown);
    let hints = document.hints(0, source.len());
    let labels: Vec<&str> = hints.iter().map(|h| &*h.label).collect();
    assert!(labels.iter().all(|l| !l.contains('_')), "{labels:?}");
    let x = at(source, "x, y) in");
    assert_eq!(document.definition(at(source, "x, y);")), Some((x, x + 1)));
    let a = at(source, "a, b)");
    assert_eq!(document.definition(at(source, "a + b")), Some((a, a + 1)));
    let p = at(source, "p, q)");
    assert_eq!(document.definition(at(source, "p + q")), Some((p, p + 1)));
}

/// Words that start a declaration are names anywhere else (GRAMMAR.md D46).
#[test]
fn a_word_that_starts_a_declaration_can_be_a_name() {
    let source = "let link = 1;\nlet remote = link;\nprint(remote);\n";
    let document = Document::new(source);
    let link = at(source, "link");
    assert_eq!(
        document.definition(at(source, "link;")),
        Some((link, link + 4))
    );
    assert_eq!(document.references(link, true).len(), 2);
    let renamed = Document::new("let a = 1;\nprint(a);\n").rename(4, "expose");
    assert!(renamed.is_ok());
    let has = |name: &str| labels("|\n").iter().any(|l| l == name);
    assert!(has("link") && has("expose") && has("remote") && has("processors"));
}

/// A bracket left open before a block hides nothing of what is around.
#[test]
fn a_header_with_an_open_bracket_is_legible() {
    for header in [
        "match a[k",
        "match f(k",
        "if a[k",
        "while f(k",
        "for x in f(k",
    ] {
        let source = format!(
            "let a = [1, 2];\nfunc f(x: number) -> number {{ x }}\nlet k = 0;\n{header} {{\n    \
             1 => print(k),\n    _ => print(a[0]),\n}}\nlet after = 1;\nprint(after);\n"
        );
        let document = Document::new(&source);
        assert!(!document.problems.is_empty(), "{source}");
        let after = at(&source, "after");
        let found = document.definition(at(&source, "after);"));
        assert_eq!(found, Some((after, after + 5)), "{source}");
    }
}

/// Wherever a token is missing from the examples, or the text ends, most names are
/// still told apart.
#[test]
fn most_of_an_example_is_legible_without_any_token() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    for name in ["01_formation", "05_drone_mining", "08_primes", "09_tour"] {
        let source = std::fs::read_to_string(folder.join(format!("{name}.mist"))).unwrap();
        let whole = Document::new(&source);
        let chars = whole.lines.chars();
        let all = whole.semantic_tokens();
        let check = |text: String, expected: usize| {
            let document = Document::new(&text);
            let found = document.semantic_tokens().len();
            assert!(document.outline().len() <= text.len());
            // A few names at the start of a file may all be in one statement.
            assert!(
                expected < 20 || found * 2 >= expected,
                "{found} of {expected}:\n{text}"
            );
        };
        for t in whole.tokens().iter().step_by(whole.tokens().len() / 40) {
            let (start, end) = (t.span.start, t.span.end);
            check(
                whole.text(0, start) + &whole.text(end, chars.len()),
                all.len(),
            );
            check(
                whole.text(0, end),
                all.iter().filter(|n| n.end <= end).count(),
            );
        }
    }
}

// Quick fixes (L12).

/// The fixes for all problems of a document: their titles, and what the text is
/// after each.
fn fixes_of(document: &Document) -> Vec<(String, String)> {
    let size = document.lines.chars().len();
    let fixes = document.fixes(0, size).into_iter();
    let fixed = fixes.map(|fix| {
        let mut text = String::new();
        let mut last = 0;
        for e in fix.edits {
            text += &document.text(last, e.start);
            text += &e.text;
            last = e.end;
        }
        (fix.title, text + &document.text(last, size))
    });
    fixed.collect()
}

#[test]
fn fixes() {
    for (source, title, fixed) in [
        // What the parser misses.
        (
            "let x = 1 // one\nprint(x);",
            "Add ';'",
            "let x = 1; // one\nprint(x);",
        ),
        ("print(min(1, 2);", "Add ')'", "print(min(1, 2));"),
        (
            "let a = 1;\nif a = 1 { }",
            "Write '=='",
            "let a = 1;\nif a == 1 { }",
        ),
        // Words of other languages.
        ("fn f() {}", "Write 'func'", "func f() {}"),
        ("var x = 1;", "Write 'let mut'", "let mut x = 1;"),
        (
            "if true { } elif false { }",
            "Write 'else if'",
            "if true { } else if false { }",
        ),
        (
            "var (a, b) = (1, 2);",
            "Write 'let'",
            "let (a, b) = (1, 2);",
        ),
        (
            "print(@links-(1));",
            "Write '@links -'",
            "print(@links -(1));",
        ),
        (
            "let a = 1 + 7 // 2;\nprint(a);",
            "Use 'div_floor'",
            "let a = 1 + div_floor(7, 2);\nprint(a);",
        ),
        (
            "let mut a = 7;\na //= 2;\nprint(a);",
            "Use 'div_floor'",
            "let mut a = 7;\na = div_floor(a, 2);\nprint(a);",
        ),
        (
            "func f(c: &mut number) { c = 1; }",
            "Write '*' before it",
            "func f(c: &mut number) { *c = 1; }",
        ),
        (
            "struct P { x: number }\nfunc f(p: &P) { let q = p; }",
            "Copy it",
            "struct P { x: number }\nfunc f(p: &P) { let q = copy(p); }",
        ),
        (
            "struct S { x: number }\nimpl S { func g<T>(&self, a: T) -> T { a } }\nprint(S { x: 1 }.g<number>(1));",
            "Remove the type arguments",
            "struct S { x: number }\nimpl S { func g<T>(&self, a: T) -> T { a } }\nprint(S { x: 1 }.g(1));",
        ),
        ("print(@pi);", "Write 'math::PI'", "print(math::PI);"),
        (
            "print(@links-1);",
            "Write '@links - 1'",
            "print(@links - 1);",
        ),
        (
            "func f(c: &number) -> bool { c == 1 }",
            "Write '*' before it",
            "func f(c: &number) -> bool { *c == 1 }",
        ),
        (
            "func f<T>(a: T) -> T { a }\nprint(f<number>(1));",
            "Add '::'",
            "func f<T>(a: T) -> T { a }\nprint(f::<number>(1));",
        ),
        (
            "func f<T, const N>(a: T) -> T { a }\nprint(f<number, 2>(1));",
            "Add '::'",
            "func f<T, const N>(a: T) -> T { a }\nprint(f::<number, 2>(1));",
        ),
        (
            "print({ if true { 5 } else { 6 } - 1 });",
            "Add parentheses",
            "print({ (if true { 5 } else { 6 }) - 1 });",
        ),
        (
            "print({ if true { 5 } else { 6 } + 1 });",
            "Add parentheses",
            "print({ (if true { 5 } else { 6 }) + 1 });",
        ),
        (
            "let mut x = 1;\nx++;",
            "Write '+= 1'",
            "let mut x = 1;\nx += 1;",
        ),
        (
            "let a = true;\nif a && a { }",
            "Write 'and'",
            "let a = true;\nif a and a { }",
        ),
        (
            "let a = true;\nif a&&a { }",
            "Write 'and'",
            "let a = true;\nif a and a { }",
        ),
        // `mut`, where the variable is declared.
        (
            "let x = 1;\nx = 2;",
            "Declare 'x' with 'let mut'",
            "let mut x = 1;\nx = 2;",
        ),
        (
            "let (a, b) = (1, 2);\nb += a;",
            "Declare 'b' with 'let mut'",
            "let (a, mut b) = (1, 2);\nb += a;",
        ),
        (
            "let x: number;\nx = 1;\nx = 2;",
            "Declare 'x' with 'let mut'",
            "let mut x: number;\nx = 1;\nx = 2;",
        ),
        // Borrows.
        (
            "func f(n: &mut number) {}\nlet mut x = 1;\nf(x);",
            "Pass '&mut '",
            "func f(n: &mut number) {}\nlet mut x = 1;\nf(&mut x);",
        ),
        (
            "func f(n: &mut number) {}\nlet mut x = 1;\nf(&x);",
            "Pass '&mut'",
            "func f(n: &mut number) {}\nlet mut x = 1;\nf(&mut x);",
        ),
        // Names close to what is written.
        (
            "let count = 1;\nprint(cuont);",
            "Write 'count'",
            "let count = 1;\nprint(count);",
        ),
        ("let x: numbr = 1;", "Write 'number'", "let x: number = 1;"),
        ("prnt(1);", "Write 'print'", "print(1);"),
        (
            "print(@unit.sensor(@maxHealht));",
            "Write '@maxHealth'",
            "print(@unit.sensor(@maxHealth));",
        ),
        ("@unit.moev(1, 2);", "Write 'move'", "@unit.move(1, 2);"),
        (
            "let g = BlockGroup::Cor;",
            "Write 'Core'",
            "let g = BlockGroup::Core;",
        ),
        (
            "struct P { size: number }\nlet p = P { size: 1 };\nprint(p.siez);",
            "Write 'size'",
            "struct P { size: number }\nlet p = P { size: 1 };\nprint(p.size);",
        ),
        // An older name of the game's.
        (
            "print(idiv(5, 2));",
            "Write 'div_floor'",
            "print(div_floor(5, 2));",
        ),
        // Lists.
        (
            "struct P { x: number, b: bool, u: Unit }\nlet p = P { x: 1 };",
            "Add the missing fields",
            "struct P { x: number, b: bool, u: Unit }\nlet p = P { x: 1, b: false, u: null };",
        ),
        (
            "struct P { x: number }\nlet p = P {};",
            "Add the missing fields",
            "struct P { x: number }\nlet p = P { x: 0 };",
        ),
        (
            "enum S { A, B, C }\nlet s = S::A;\nmatch s {\n    S::A => print(1) // one\n}",
            "Add the missing arms",
            "enum S { A, B, C }\nlet s = S::A;\nmatch s {\n    S::A => print(1), // one\n    \
             S::B => {},\n    S::C => {},\n}",
        ),
        (
            "let b = true;\nmatch b { true => {} }",
            "Add the missing arms",
            "let b = true;\nmatch b { true => {}, false => {} }",
        ),
    ] {
        let found = fixes_of(&Document::new(source));
        assert_eq!(found, [(title.to_owned(), fixed.to_owned())], "{source}");
    }
}

#[test]
fn a_problem_may_have_several_fixes() {
    let document = Document::new("public func f() {}");
    let expected = [
        ("Remove 'public'", "func f() {}"),
        ("Write 'export'", "export func f() {}"),
    ];
    assert_eq!(
        fixes_of(&document),
        expected.map(|(a, b)| (a.to_owned(), b.to_owned()))
    );
    assert!(document.fixes(0, 0).iter().all(|fix| !fix.is_only));
    // In a type's block, there is nothing to export.
    let document = Document::new("struct P { x: number }\nimpl P { public func f() {} }");
    let titles: Vec<String> = fixes_of(&document)
        .into_iter()
        .map(|(title, _)| title)
        .collect();
    assert_eq!(titles, ["Remove 'public'"]);
}

#[test]
fn a_module_is_imported() {
    for (source, fixed) in [
        (
            "print(shapes::SIDES);",
            "import shapes;\nprint(shapes::SIDES);",
        ),
        (
            "processors { micro: 1 }\n\n// Prints.\nprint(shapes::SIDES);",
            "processors { micro: 1 }\n\nimport shapes;\n// Prints.\nprint(shapes::SIDES);",
        ),
    ] {
        let found = fixes_of(&with_module(source));
        assert_eq!(
            found,
            [("Import 'shapes'".to_owned(), fixed.to_owned())],
            "{source}"
        );
    }
    // Not one that there isn't.
    assert_eq!(fixes_of(&with_module("print(nothing::SIDES);")), []);
}

#[test]
fn what_solves_nothing_is_not_offered() {
    for source in [
        // Nothing is close to the name, or it is too short to tell.
        "print(something);",
        "let a = 1;\nprint(b);",
        // A `;` would only move the error.
        "let a = 1 );",
        "print(1 2);",
        // Where the brace goes can't be told.
        "func f() {",
    ] {
        assert_eq!(fixes_of(&Document::new(source)), [], "{source}");
    }
    // Those elsewhere aren't asked for.
    let document = Document::new("prnt(1);\nprnt(2);");
    assert_eq!(document.fixes(0, 3).len(), 1);
}

/// Where `div_floor` would change what else the expression means, it is left to the
/// program's author.
#[test]
fn a_division_is_only_fixed_where_it_is_simple() {
    for source in [
        "let a = 3 * 7 // 2;\nprint(a);",
        "let a = -7 // 2;\nprint(a);",
        "let a = 7 // 2 ** 3;\nprint(a);",
        "let a = 7 // floor(2);\nprint(a);",
        "let mut a = 7;\na //= 2 + 1;\nprint(a);",
    ] {
        let fixes = fixes_of(&Document::new(source));
        assert!(
            fixes.iter().all(|(title, _)| title != "Use 'div_floor'"),
            "{source}: {fixes:?}"
        );
    }
}

#[test]
fn a_warning_has_a_fix_too() {
    let document = Document::new("let a = 7 // 2\n  + 1;\nprint(a);");
    assert!(document.problems.is_empty());
    assert_eq!(document.warnings.len(), 1);
    let fixed = "let a = div_floor(7, 2)\n  + 1;\nprint(a);";
    assert_eq!(
        fixes_of(&document),
        [("Use 'div_floor'".to_owned(), fixed.to_owned())]
    );
}

#[test]
fn a_statement_that_does_nothing_has_a_warning() {
    let document = Document::new("let mut n = 1;\nn == 2;\nprint(n);");
    assert!(document.problems.is_empty());
    let [warning] = &document.warnings[..] else {
        panic!("{:?}", document.warnings);
    };
    assert!(warning.is_warning && warning.start == 15, "{warning:?}");
    assert!(warning.message.starts_with("'==' only compares"));
}

#[test]
fn an_assignment_written_as_a_comparison_has_a_fix() {
    let document = Document::new("let mut n = 1;\nn == 1 + 1;\nprint(n);");
    let fixed = "let mut n = 1;\nn = 1 + 1;\nprint(n);";
    assert_eq!(
        fixes_of(&document),
        [("Assign with '='".to_owned(), fixed.to_owned())]
    );
}

#[test]
fn common_mistakes_have_fixes() {
    for (source, title, fixed) in [
        (
            "let a = 1;\nif a = 1 { }",
            "Write '=='",
            "let a = 1;\nif a == 1 { }",
        ),
        (
            "enum S { Idle, Busy }\nlet s = S::Idle;\nmatch s { Idle => (), S::Busy => () }",
            "Write 'S::Idle'",
            "enum S { Idle, Busy }\nlet s = S::Idle;\nmatch s { S::Idle => (), S::Busy => () }",
        ),
        (
            "enum S { Idle, Busy }\nlet s = S::Idle;\nprint(s == Idle);",
            "Write 'S::Idle'",
            "enum S { Idle, Busy }\nlet s = S::Idle;\nprint(s == S::Idle);",
        ),
    ] {
        let fixes = fixes_of(&Document::new(source));
        assert_eq!(fixes, [(title.to_owned(), fixed.to_owned())], "{source}");
    }
}

/// The compiler decides what is inlined (GRAMMAR.md D7).
#[test]
fn inline_can_be_taken_out() {
    for (source, fixed) in [
        ("inline func f() { }\nf();", "func f() { }\nf();"),
        ("export inline  func f() { }", "export func f() { }"),
        (
            "struct P { x: number }\nimpl P { inline func f(&self) { } }",
            "struct P { x: number }\nimpl P { func f(&self) { } }",
        ),
    ] {
        let fix = ("Remove 'inline'".to_owned(), fixed.to_owned());
        assert_eq!(fixes_of(&Document::new(source)), [fix], "{source}");
    }
}

// Enums with values and patterns (GRAMMAR.md D32-D34).

#[test]
fn the_short_names_of_variants_are_known() {
    // They are offered where a value is due (GRAMMAR.md D51).
    let found = labels("let a: Option<number> = |;");
    for name in ["Some", "None", "Ok", "Err"] {
        assert!(found.iter().any(|l| l == name), "{name}: {found:?}");
    }
    let own = completions("func Some(x: number) -> number { x }\nprint(|);");
    let own: Vec<&Completion> = own.iter().filter(|c| c.label == "Some").collect();
    assert!(
        own.len() == 1 && own[0].kind == CompletionKind::Function,
        "{own:?}"
    );
    // What is said about one is what is said about the whole name.
    let whole = "let a = Option::Some(4);\nprint(a.unwrap());";
    let short = "let a = Some(4);\nprint(a.unwrap());";
    let hovered = |source: &str| hover(&Document::new(source), source, "Some");
    assert_eq!(hovered(short), hovered(whole));
    assert_eq!(problems(short), []);
}

const PATTERNS: &str = "\
enum Shape { Circle(number), Rect(number, number), Empty }
struct Point { x: number, y: number }
func area(s: &Shape) -> number {
    match s { Shape::Circle(r) => r * r, Shape::Rect(w, h) => w * h, Shape::Empty => 0 }
}
let s = Shape::Circle(2);
let Point { x, .. } = Point { x: 1, y: 2 };
if let Shape::Rect(width, _) = s { print(width + x); }
print(Option::Some(3).unwrap_or(1));
";

#[test]
fn variants_with_values_are_described() {
    let document = Document::new(PATTERNS);
    assert_eq!(document.problems, []);
    let code = |text: &str| document.hover(at(PATTERNS, text)).unwrap().code;
    assert_eq!(
        code("Shape {"),
        "enum Shape {\n    Circle(number),\n    Rect(number, number),\n    Empty\n}"
    );
    assert_eq!(code("Rect(w,"), "Shape::Rect(number, number)");
    assert_eq!(code("Circle(2)"), "Shape::Circle(number)");
    assert_eq!(code("w * h"), "let w: number");
    assert_eq!(code("width +"), "let width: number");
    assert!(
        document
            .hover(at(PATTERNS, "Option"))
            .unwrap()
            .doc
            .contains("or none")
    );
}

#[test]
fn variants_and_names_in_patterns_are_renamed() {
    let renamed = |text: &str| {
        let edits = Document::new(PATTERNS)
            .rename(at(PATTERNS, text), "New")
            .unwrap();
        let mut renamed = PATTERNS.to_owned();
        for (start, end, new) in edits.into_iter().rev() {
            renamed.replace_range(start..end, &new);
        }
        renamed
    };
    assert_eq!(renamed("Circle(number)"), PATTERNS.replace("Circle", "New"));
    assert_eq!(renamed("Shape {"), PATTERNS.replace("Shape", "New"));
    let x = renamed("x); }");
    assert!(x.contains("let Point { x: New, .. }"), "{x}");
    assert!(x.contains("print(width + New)"), "{x}");
    let field = renamed("x: number, y");
    assert!(
        field.contains("let Point { New: x, .. } = Point { New: 1, y: 2 }"),
        "{field}"
    );
}

#[test]
fn names_in_patterns_and_variants_complete() {
    let found =
        labels("enum E { A(number), B } match E::B { E::A(size) => print(si|), E::B => () }");
    assert!(found.contains(&"size".to_owned()), "{found:?}");
    let found = labels("enum E { A(number), B } let e = E::|;");
    assert_eq!(found[..2], ["A", "B"]);
    let found = labels("enum E { A(number), B } impl E { func f(&self) { } } let e = E::B; e.|");
    assert_eq!(found, ["f"]);
}

const TANK: &str = "\
struct Tank { level: number }
impl Tank {
    // The most that fits.
    const MAX = 100;
    const START: Tank = Tank { level: 1 };
    func full(&self, by: Tank = Tank::START) -> bool { self.level >= Tank::MAX }
}
let n = 2;
print(f\"{n} of {Tank::MAX}\", match n { Tank::MAX => 1, _ => 0 });
";

/// Constants of a type, and the parts of f-strings (GRAMMAR.md D35, D36).
#[test]
fn constants_of_a_type_and_parts_of_a_text_are_names() {
    let document = Document::new(TANK);
    assert!(document.problems.is_empty(), "{:?}", document.problems);
    let most = "The most that fits.".to_owned();
    for place in ["MAX = 100", "MAX }", "MAX}", "MAX =>"] {
        let found = hover(&document, TANK, place);
        assert_eq!(
            found,
            ("const Tank::MAX: number = 100".to_owned(), most.clone())
        );
    }
    assert_eq!(hover(&document, TANK, "n} of").0, "let n: number");
    assert_eq!(document.references(at(TANK, "MAX}"), true).len(), 4);
    assert_eq!(document.references(at(TANK, "n} of"), true).len(), 3);
    let edits = document.rename(at(TANK, "MAX}"), "MOST").unwrap();
    assert_eq!(edits.len(), 4);
    let full = hover(&document, TANK, "full(").0;
    assert!(full.contains("by: Tank = Tank { level: 1 }"), "{full}");
    let outline = document.outline();
    let block = outline
        .iter()
        .find(|o| o.kind == OutlineKind::Impl)
        .unwrap();
    let names: Vec<&str> = block.children.iter().map(|c| &*c.name).collect();
    assert_eq!(names, ["MAX", "START", "full"]);
    let written = TANK.replace("print(f", "let x = Tank::|;\nprint(f");
    let found = labels(&written);
    assert!(found.contains(&"MAX".to_owned()), "{found:?}");
    assert!(!found.contains(&"full".to_owned()), "{found:?}");
}

#[test]
fn functions_in_variables() {
    let source = "let n = 2;\nlet scale = |x: number| x * n;\nlet twice = scale;\nprint(scale(3), twice(4));\n";
    let document = Document::new(source);
    assert_eq!(document.problems, []);
    let (code, _) = hover(&document, source, "scale(3)");
    assert_eq!(code, "let scale: func(number) -> number");
    let hints = document.hints(0, source.len());
    assert!(
        hints.iter().all(|h| !h.label.contains("closure")),
        "{hints:?}"
    );
    assert_eq!(document.references(at(source, "scale ="), true).len(), 3);

    let source = "func adder(n: number) -> func(number) -> number { |x| x + n }\nlet add = adder(2);\nprint(add(3));\n";
    let document = Document::new(source);
    assert_eq!(document.problems, []);
    let (code, _) = hover(&document, source, "add(3)");
    assert_eq!(code, "let add: func(number) -> number");
    let (code, _) = hover(&document, source, "adder(2)");
    assert_eq!(code, "func adder(n: number) -> func(number) -> number");
}

/// While a program is being typed, any of its beginnings may be all there is.
#[test]
fn every_beginning_of_a_program_has_tokens() {
    let unfinished = "trait Ord {\n    func compare(self, o: Self) -> number;";
    let names: Vec<String> = (Document::new(unfinished).semantic_tokens().iter())
        .map(|t| unfinished[t.start..t.end].to_owned())
        .collect();
    assert!(names.contains(&"compare".to_owned()), "{names:?}");
    let source = "trait Ord { func compare(self, o: Self) -> number; func same(self, o: Self) -> bool { self.compare(o) == 0 } }\n\
                  struct P<T, const N> { a: Array<T, N>, n: number = N }\n\
                  impl Ord for number { func compare(self, o: number) -> number { self - o } }\n\
                  impl P<T, N> { func each(&self, f: func(T) -> number) -> number { f(self.a[0]) } }\n\
                  let p = P { a: [1, 2] };\nprint(p.each(|x| x + 1), 1.same(2));\n";
    assert_eq!(Document::new(source).problems, []);
    for end in 0..=source.len() {
        let document = Document::new(&source[..end]);
        document.semantic_tokens();
        document.outline();
    }
}

/// A default is shown as it is written, not as the compiler sees it (LSP.md L4).
#[test]
fn defaults_are_shown_as_written() {
    let function =
        "func f<T>(a: T, b: number = 1 + 2 * K, c: Array<number, 2> = [1, // One.\n    -2]) {}";
    let label = "func f<T>(a: T, b: number = 1 + 2 * K, c: Array<number, 2> = [1, -2])";
    let source = format!("const K = 3;\n{function}\nf(1, 2);\n");
    let document = Document::new(&source);
    assert_eq!(document.problems, []);
    assert_eq!(
        hover(&document, &source, "f(1").0,
        "func f<T>(\n    a: T,\n    b: number = 1 + 2 * K,\n    c: Array<number, 2> = [1, -2]\n)"
    );
    let shown = |source: &str| {
        let offset = at(source, "|");
        let document = Document::new(&source.replacen('|', "", 1));
        let signature = document.signature(offset).unwrap();
        let completion = document
            .completions(offset)
            .into_iter()
            .find(|c| c.label == "f");
        (signature.label, completion.unwrap().detail)
    };
    let source = format!("const K = 3;\n{function}\nf(1, |");
    assert_eq!(shown(&source), (label.to_owned(), label.to_owned()));
    // Its text is in the module.
    let module = format!("const K = 3;\nexport {function}\n");
    let load = move |_: &str| Ok(File::new("/maps/m.mist", &module));
    let source = "import m;\nlet far = \"(1 + 2)\";\nm::f(1, 2);\nm::f(1, ";
    let document = Document::open(source, Files::new("/maps/main.mist", load));
    let label = label.replace("func f", "func m::f");
    assert_eq!(document.signature(source.len()).unwrap().label, label);
    let hovered = hover(&document, source, "f(1, 2)").0;
    assert!(hovered.contains("b: number = 1 + 2 * K,"), "{hovered}");
}

/// The constants of `number` (SEMANTICS.md S51).
#[test]
fn constants_of_numbers_are_described() {
    let source = "print(number::HUGE);\n";
    let document = Document::new(source);
    assert_eq!(document.problems, []);
    let hover = document.hover(at(source, "HUGE")).unwrap();
    assert_eq!(hover.code, "const number::HUGE: number = 1e300");
    assert!(hover.doc.starts_with("Larger than any number"), "{hover:?}");
    assert!(document.foreign_definition(at(source, "HUGE")).is_none());
    assert!(document.rename(at(source, "HUGE"), "BIG").is_err());
    assert_eq!(labels("print(number::|);"), ["HUGE", "MAX_INT"]);
}

/// The library's module `math` (SEMANTICS.md S51), which needs no import.
#[test]
fn the_module_math_is_described() {
    let source = "print(math::PI);\n";
    let document = Document::new(source);
    assert_eq!(document.problems, []);
    let hover = document.hover(at(source, "PI")).unwrap();
    assert_eq!(hover.code, "const PI: number = 3.1415927410125732");
    assert!(hover.doc.starts_with("The circumference"), "{hover:?}");
    let hover = document.hover(at(source, "math")).unwrap();
    assert_eq!(hover.code, "math");
    for name in ["math", "PI"] {
        assert!(document.foreign_definition(at(source, name)).is_none());
        assert!(document.rename(at(source, name), "other").is_err());
    }
    let all = ["PI", "E", "DEG_TO_RAD", "RAD_TO_DEG"];
    assert_eq!(labels("print(math::|);"), all);
    assert!(labels("|").contains(&"math".to_owned()));
}

/// The examples of the built-in names are programs, and print what they say.
#[test]
fn examples_are_right() {
    let known = |name: &&str| {
        [FUNCTIONS, TYPES]
            .iter()
            .any(|t| !descriptions::of(t, name).is_empty())
    };
    let mut wrong = Vec::new();
    for &(name, example) in EXAMPLES {
        assert!(known(&name), "{name}");
        let problems = Document::new(example).problems;
        if !problems.is_empty() {
            wrong.push(format!("{name}: {problems:?}"));
            continue;
        }
        let said = example.lines().filter(|line| line.contains("print("));
        let said: Vec<&str> = said
            .filter_map(|line| Some(line.split_once("// ")?.1))
            .collect();
        if said.is_empty() {
            continue;
        }
        let made = compile_program(example, &Options::default()).unwrap();
        let options = check::options(&made.program, &made.output);
        let done = emulate(&made.output.text, options).unwrap();
        if done.printed.concat() != said.concat() {
            wrong.push(format!("{name}: prints {:?}", done.printed.concat()));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn keywords_are_described() {
    let source =
        "ubind @poly as u { u.stop(); }\nloop { break; }\nlet n = null;\nexpose job: number;\n";
    let document = Document::new(source);
    for (word, form) in [
        ("ubind", "ubind @poly as u { … } else { … }"),
        ("loop", "loop { … }"),
        ("null", "null: null"),
        ("expose", "expose name: number;"),
    ] {
        let (code, doc) = hover(&document, source, word);
        assert_eq!(
            (&*code, &*doc),
            (form, descriptions::keyword(word).unwrap().1)
        );
    }
    let found = completions("|");
    for c in found.iter().filter(|c| c.kind == CompletionKind::Keyword) {
        assert!(!c.doc.is_empty(), "{}", c.label);
    }
    // Any other name of the program's is the program's.
    let source = "let link = 1;\nprint(link);\n";
    let (code, _) = hover(&Document::new(source), source, "link)");
    assert_eq!(code, "let link: number");
}

/// Markers (MINDUSTRY.md W11), texts (W13) and what loops go over (W14).
#[test]
fn a_marker_has_its_methods() {
    let world = "processors { main: world }\n";
    let source =
        &format!("{world}let m = Marker::new(MarkerKind::Point, 1, 2, 3);\nm.set_text(4);\n");
    let document = Document::new(source);
    assert_eq!(document.problems, []);
    let (code, doc) = hover(&document, source, "new");
    assert_eq!(
        code,
        "Marker::new(\n    kind: MarkerKind,\n    id: number,\n    x: number,\n    y: number\n) -> Marker"
    );
    assert_eq!(doc, descriptions::shown(FUNCTIONS, "Marker.new"));
    assert_eq!(
        hover(&document, source, "Marker").1,
        descriptions::of(TYPES, "Marker")
    );
    assert_eq!(hover(&document, source, "m.").0, "let m: Marker");
    assert_eq!(
        hover(&document, source, "set_text").0,
        "Marker.set_text(text)"
    );
    for name in ["new", "Marker"] {
        assert!(document.rename(at(source, name), "other").is_err());
    }
    let call = format!("{world}Marker::new(MarkerKind::Point, )");
    let signature = Document::new(&call).signature(call.len() - 1).unwrap();
    assert!(signature.label.starts_with("Marker::new("), "{signature:?}");
    assert_eq!(signature.active, 1);
    assert_eq!(labels(&format!("{world}Marker::|")), ["new", "get"]);
    assert_eq!(
        labels(&format!("{world}let m = Marker::get(1);\nm.|")).len(),
        27
    );
    assert!(!labels("|").contains(&"Marker::new".to_owned()));
}

#[test]
fn what_loops_go_over() {
    let source = "processors { main: world }\nfor u in units_of(@crux) {\n    print(u);\n}\n";
    let document = Document::new(source);
    assert_eq!(document.problems, []);
    assert_eq!(
        hover(&document, source, "u in").0,
        "(loop variable) u: Unit"
    );
    assert_eq!(
        hover(&document, source, "units_of").0,
        "units_of(\n    team: Team,\n    type: UnitType = null\n) -> each Unit"
    );
    let own = labels("|");
    assert!(own.contains(&"links".to_owned()) && !own.contains(&"units_of".to_owned()));
    let world = labels("processors { main: world }\n|");
    assert!(world.contains(&"units_of".to_owned()) && !world.contains(&"found_unit".to_owned()));
    let inside = labels(&source.replace("print(u)", "u.|"));
    assert!(inside.contains(&"set_prop".to_owned()), "{inside:?}");
}

/// `draw` blocks (MINDUSTRY.md W12).
#[test]
fn a_canvas_has_what_draws() {
    let source = "link s = display1;\ndraw s as d {\n    d.rect(0, 0, 8, 8);\n}\n";
    let document = Document::new(source);
    assert_eq!(document.problems, []);
    let (code, doc) = hover(&document, source, "rect");
    assert!(code.contains("rect(\n    x: number,"), "{code}");
    assert_eq!(doc, descriptions::shown(FUNCTIONS, "Canvas.rect"));
    assert_eq!(hover(&document, source, "d.rect").0, "(drawn on) d: Canvas");
    let (form, text) = descriptions::keyword("draw").unwrap();
    let (code, doc) = hover(&document, source, "draw s");
    assert_eq!((&*code, &*doc), (form, text));
    let d = at(source, "d {");
    assert_eq!(document.definition(at(source, "d.rect")), Some((d, d + 1)));
    let edits = document.rename(d, "pen").unwrap();
    assert_eq!(edits.len(), 2);
    // Also while the block isn't finished.
    for open in [
        "draw s as d {\n    d.|\n}",
        "draw s as d {\n    d.|",
        "draw s as d { d.re| }",
    ] {
        let found = labels(&format!("link s = display1;\n{open}"));
        assert_eq!(found.len(), 17, "{open}: {found:?}");
        assert!(found.contains(&"rect_outline".to_owned()) && found.contains(&"flush".to_owned()));
    }
    let found = labels("|");
    assert!(found.contains(&"draw".to_owned()) && found.contains(&"Canvas".to_owned()));
    assert!(!found.contains(&"rect".to_owned()));
    // A name anywhere else (GRAMMAR.md D47).
    let named = "let draw = 1;\nprint(draw);\n";
    assert_eq!(
        hover(&Document::new(named), named, "draw").0,
        "let draw: number"
    );
}

/// Versions of a function (SEMANTICS.md S52), and the library's module `std/vector` (S54).
#[test]
fn overloads_are_described() {
    let source = "\
import std/vector;
struct P { x: number }
impl P {
    // Adds.
    operator +(&self, o: &P) -> P { P { x: self.x + o.x } }
    // Its size.
    func size(&self) -> number { self.x }
    // Its size, larger.
    overload func size(&self, by: number) -> number { self.size() * by }
}
let p = P { x: 1 } + P { x: 2 };
print(p.size(), p.size(2));
let home = vector::Vector2::new(1, 2);
ubind @poly as u {
    u.move(&home);
    u.move(1, 2);
}
";
    let document = Document::new(source);
    assert_eq!(document.problems, []);
    let shown = |text: &str| hover(&document, source, text);
    let plus = (
        "operator P::+(\\n    &self,\\n    o: &P\\n) -> P".replace("\\n", "\n"),
        "Adds.".to_owned(),
    );
    assert_eq!(shown("+(&self"), plus);
    assert_eq!(shown("size(), p").1, "Its size.");
    let (code, doc) = shown("size(2)");
    assert_eq!(doc, "Its size, larger.");
    assert!(code.contains("P::size(") && !code.contains('‡'), "{code}");
    // Each call goes to its own version.
    let first = at(source, "size(&self) -> number");
    assert_eq!(
        document.definition(at(source, "size(), p")).unwrap().0,
        first
    );
    let second = at(source, "size(&self, by");
    assert_eq!(
        document.definition(at(source, "size(2)")).unwrap().0,
        second
    );
    // They have one name.
    assert_eq!(document.rename(first, "length").unwrap().len(), 5);
    // An operator has no name to change.
    let refused = document.rename(at(source, "+(&self"), "plus").unwrap_err();
    assert_eq!(
        refused.to_string(),
        "an operator has no name to change (GRAMMAR.md D49)"
    );
    // The game's `move` and the module's.
    assert!(shown("move(1").0.starts_with("Unit.move("));
    let (code, _) = shown("move(&home");
    assert!(code.contains("to: &vector::Vector2"), "{code}");
    let (code, doc) = shown("vector::Vector2::new");
    assert_eq!(code, "import std/vector;");
    assert!(doc.contains("Vector2"), "{doc}");
    assert_eq!(document.definition(at(source, "move(&home")), None);
    assert!(
        document
            .foreign_definition(at(source, "move(&home"))
            .is_none()
    );
}

#[test]
fn overloads_are_offered() {
    let unit = |start: &str| completions(&format!("{start}ubind @poly as u {{ u.| }}"));
    let one = |found: &[Completion], name: &str| -> Vec<String> {
        let named = found.iter().filter(|c| c.label == name);
        named.map(|c| c.detail.clone()).collect()
    };
    let with = unit("import std/vector;\n");
    let moves = one(&with, "move");
    assert_eq!(moves.len(), 1);
    assert!(moves[0].ends_with(" (+1 overload)"), "{moves:?}");
    assert_eq!(one(&with, "position").len(), 1);
    // Without the import, there is neither.
    let without = unit("");
    assert!(!one(&without, "move")[0].contains("overload"));
    assert_eq!(one(&without, "position").len(), 0);
    // An operator isn't called by its name.
    let own = "struct P { x: number }\nimpl P { operator +(&self, o: &P) -> P { P { x: 1 } } func one(&self) {} }\n";
    let found = labels(&format!("{own}let p = P {{ x: 1 }};\np.|"));
    assert_eq!(found, ["x", "one"]);
    // The signatures, first the one that the arguments fit.
    let signatures = |call: &str| -> Vec<String> {
        let source = format!("import std/vector;\nubind @poly as u {{ {call}");
        let found = Document::new(&source).signatures(source.len());
        found.into_iter().map(|s| s.label).collect()
    };
    let found = signatures("u.move(");
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found[0].contains("to: &vector::Vector2"), "{found:?}");
    assert!(signatures("u.move(1, ")[0].starts_with("Unit.move("));
    // The modules of the library.
    assert!(labels("import |").contains(&"std".to_owned()));
    assert_eq!(labels("import std/|"), ["vector"]);
    assert!(labels("|").contains(&"overload".to_owned()));
}

#[test]
fn overloads_are_fixed() {
    let fixed = |source: &str| fixes_of(&Document::new(source));
    let import = |source: &str| {
        let text = format!("import std/vector;\n{source}");
        vec![("Import 'std/vector'".to_owned(), text)]
    };
    let position = "ubind @poly as u { print(u.position().x); }";
    assert_eq!(fixed(position), import(position));
    let new = "let v = vector::Vector2::new(1, 2);\nprint(v.x);";
    assert_eq!(fixed(new), import(new));
    assert_eq!(
        fixed("impl Unit { func move(self, x: number) { self.move(x, x); } }"),
        [(
            "Make it an overload".to_owned(),
            "impl Unit { overload func move(self, x: number) { self.move(x, x); } }".to_owned()
        )]
    );
}
