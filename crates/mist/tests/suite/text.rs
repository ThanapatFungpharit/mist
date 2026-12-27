//! f-strings (GRAMMAR.md D35, SEMANTICS.md S36).

use mist::syntax::parse;

use crate::{assert_errors, assert_rejected, errors, lowered, run};

/// Programs, and what each prints.
pub const PRINTED: &[(&str, &str)] = &[
    ("let n = 3; print(f\"{n} items\");", "3 items"),
    ("let n = 3; print(\"{n} items\");", "{n} items"),
    (
        "print(f\"\"); print(f\"plain\", 1, f\"{2}{3}\");",
        "plain123",
    ),
    ("print(f\"{{{1 + 1}}}\");", "{2}"),
    ("print(f\"a\\n\\\"b\\\"\");", "a\n\"b\""),
    (
        "func f(n: number) -> str { if n > 1 { \"}\" } else { \"{\" } } print(f\"{f(2)} {\"}\"} {f(1)}\");",
        "} } {",
    ),
    (
        "struct P { x: number } print(f\"x={P { x: 4 }.x} {f\"in {1}\"}\");",
        "x=4 in 1",
    ),
    // The parts are evaluated first, as the arguments of any call.
    (
        "let mut n = 1; print(f\"{n} {{ }} {{ n += 1; n }} \"); print(f\"{n} {{n += 1; n}}\");",
        "1 { } { n += 1; n } 1 {n += 1; n}",
    ),
];

#[test]
fn f_strings_print_their_parts() {
    let mut wrong = Vec::new();
    for (source, printed) in PRINTED {
        let found = run(&lowered(source)).printed.concat();
        if found != *printed {
            wrong.push((source, found));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn wrong_f_strings_are_one_error() {
    let keep = "an f-string can only be printed, as in 'print(f\"…\")': the processor can't keep a \
                text that it puts together";
    assert_eq!(errors("let s = f\"{1}\"; print(s);"), [keep]);
    assert_eq!(
        errors("print(f\"{[1, 2]} {1}\");"),
        ["cannot print an Array<number, 2>"]
    );
    assert_errors(&[("print(f\"{m}\");", "'m'")]);
    assert_rejected(
        &[
            ("print(f\"{\");", "isn't closed on its line"),
            ("print(f\"{n items\");", "isn't closed on its line"),
            ("print(f\"{n\n}\");", "isn't closed on its line"),
            ("print(f\"n}\");", "closes nothing"),
            ("print(f\"{}\");", "expected a value between the braces"),
            ("print(f\"{n:2}\");", "to close the part"),
            ("print(f\"n);", "unterminated string"),
            ("print(f\"\\q\");", "invalid escape"),
        ],
        parse,
    );
}
