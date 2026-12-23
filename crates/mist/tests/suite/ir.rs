//! The IR: lowering, printing and verification (IR.md).

use mist::intern::Name;
use mist::ir::*;
use mist::mlog::Cmp;

use crate::{behavior, lowered};

fn ir(source: &str) -> String {
    let program = lowered(source);
    verify(&program).unwrap_or_else(|e| panic!("{source}: {e}"));
    printer::program(&program)
}

fn function(source: &str, name: &str) -> String {
    let program = lowered(source);
    verify(&program).unwrap_or_else(|e| panic!("{source}: {e}"));
    let f = program.each_function().find(|f| f.name == name).unwrap();
    printer::function(f, &program.arrays)
}

fn main_of(source: &str) -> String {
    function(source, "main")
}

/// The lines of `text` that hold `part`, without their indentation.
fn lines<'a>(text: &'a str, part: &str) -> Vec<&'a str> {
    (text.lines().map(str::trim))
        .filter(|l| l.contains(part))
        .collect()
}

/// `text` with its values renumbered in the order they appear.
fn renumbered(text: &str) -> String {
    let mut seen: Vec<&str> = Vec::new();
    let mut out = String::new();
    for word in text.split_inclusive(|c: char| !c.is_ascii_alphanumeric()) {
        let name = word.trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
        let is_value = name
            .strip_prefix('v')
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        if !is_value {
            out += word;
            continue;
        }
        let k = seen.iter().position(|s| *s == name).unwrap_or_else(|| {
            seen.push(name);
            seen.len() - 1
        });
        out += &format!("v{k}{}", &word[name.len()..]);
    }
    out
}

/// Every program the checker accepts lowers to valid IR.
#[test]
fn valid_programs_lower() {
    for source in behavior::programs() {
        ir(&source);
    }
}

// What lowering produces.

#[test]
fn straight_line_code() {
    assert_eq!(
        main_of("let x = 1 + 2; let y = x * x; print(y);"),
        "\
func main() -> () effects {
b0:
  x.0: number = add 1, 2
  y.1: number = mul x.0, x.0
  mindustry print(y.1) writes
  end
}"
    );
}

#[test]
fn if_joins_with_block_parameters() {
    let source = "func f(c: bool) -> number { let mut x = 1; if c then { x = 2; } x }";
    assert_eq!(
        function(source, "f"),
        "\
func f(c.0: bool) -> (number) {
b0:
  branch equal c.0, true ? b1 : b2
b1:
  jump b3(2)
b2:
  jump b3(1)
b3(x.1: number):
  return x.1
}"
    );
}

#[test]
fn if_value_and_short_circuit() {
    let source = "func f(a: bool, b: bool) -> number { if a and b then { 1 } else { 2 } }";
    assert_eq!(
        function(source, "f"),
        "\
func f(a.0: bool, b.1: bool) -> (number) {
b0:
  branch equal a.0, true ? b1 : b3
b1:
  branch equal b.1, true ? b2 : b3
b2:
  jump b4(1)
b3:
  jump b4(2)
b4(v2: number):
  return v2
}"
    );
}

#[test]
fn a_comparison_condition_is_the_branch() {
    let text = function(
        "func f(x: number) { if not (x < 3) then { print(x); } }",
        "f",
    );
    assert!(text.contains("branch lessThan x.0, 3 ? b1 : b2\nb1:\n  jump b3"));
    assert!(!text.contains("lessThan x.0, 3\n")); // no separate `op`
}

#[test]
fn while_loop() {
    let source = "func f() -> number { let mut i = 0; while i < 10 do { i += 1; } i }";
    assert_eq!(
        function(source, "f"),
        "\
func f() -> (number) {
b0:
  jump b1(0)
b1(i.0: number):
  branch lessThan i.0, 10 ? b2 : b3
b2:
  i.1: number = add i.0, 1
  jump b1(i.1)
b3:
  return i.0
}"
    );
}

/// Both the end of the body and `continue` reach the one condition block.
#[test]
fn repeat_continue_goes_to_the_condition() {
    let source = "func f() { let mut t = 0; repeat { t += 1; if t == 2 then { continue; } print(t); } until t > 3; }";
    let text = function(source, "f");
    assert_eq!(lines(&text, "branch greaterThan").len(), 1);
    assert_eq!(lines(&text, "print(").len(), 1);
}

#[test]
fn for_range_counters() {
    let text = main_of("for i in 0..4 do { print(i); }");
    assert!(text.contains("i.0: number int [0, 4]"));
    assert!(text.contains("branch lessThan i.0, 4"));
    // The bounds are evaluated once.
    let source = "func f(n: number) { let mut m = n; for i in 0..m do { m = 0; print(i); } }";
    assert!(function(source, "f").contains("branch lessThan i.1, n.0"));
    // The counter reaches 3 at the header before 3 < 2.5 ends the loop.
    let text = main_of("for i in 0..2.5 do { print(i); }");
    assert!(text.contains("i.0: number int [0, 3]"));
    let text = main_of("let a = [1, 2, 3]; for x in a do { print(x); }");
    assert!(!lines(&text, ": number int [0, 3]").is_empty(), "{text}");
}

#[test]
fn match_tests_each_arm_but_the_last() {
    let source =
        "enum E { A, B, C } func f(e: E) -> number { match e { E::A => 1, E::B => 2, E::C => 3 } }";
    let text = function(source, "f");
    assert_eq!(lines(&text, "branch equal e.0").len(), 2);
    assert!(!text.contains("E::C"));
}

#[test]
fn structs_are_split_into_fields() {
    let source = "struct P { x: number, y: number } func swap(p: P) -> P { P { x: p.y, y: p.x } }";
    assert!(ir(source).starts_with(
        "\
func swap(p.x.0: number, p.y.1: number) -> (number, number) {
b0:
  return p.y.1, p.x.0
}"
    ));
}

#[test]
fn a_mut_reference_is_copied_in_and_out_through_one_elem() {
    let bump = "func bump(r: &mut number) { *r += 1; }";
    let text = main_of(&format!(
        "{bump} let mut a = [1, 2]; let i = 1; bump(&mut a[i]);"
    ));
    // The literal's store, then the call.
    assert_eq!(lines(&text, "elem a.a0[1]").len(), 2);
    let call = &text[text
        .rfind("  v")
        .and_then(|_| text.rfind("elem a.a0[1]"))
        .unwrap()..];
    assert_eq!(
        renumbered(call),
        "\
elem a.a0[1]
  v0: number = load v1
  v2: number = call bump(v0)
  store v1, v2
  end
}"
    );
    // The function returns the final value.
    assert_eq!(
        function(bump, "bump"),
        "\
func bump(r.0: number) -> (number) {
b0:
  r.1: number = add r.0, 1
  return r.1
}"
    );
}

#[test]
fn compound_assignment_selects_the_element_once() {
    let text = main_of("let mut a = [1, 2]; let i = 0; a[i] += 5;");
    let last = &text[text.rfind("elem a.a0[0]").unwrap()..];
    assert_eq!(
        renumbered(last),
        "\
elem a.a0[0]
  v0: number = load v1
  v2: number = add v0, 5
  store v1, v2
  end
}"
    );
}

#[test]
fn arrays() {
    let text = main_of("let g = [[1, 2], [3, 4]]; let i = 1; print(g[i][0]);");
    assert!(text.contains("elem g.a2[1, 0]"));
    // Arrays of structs are split by field.
    let text = main_of(
        "struct P { x: number, y: number } let ps = [P { x: 1, y: 2 }, P { x: 3, y: 4 }]; print(ps[1].y);",
    );
    assert!(text.contains("elem ps.y.a1[1]"));
    // A move copies. The literal's temporary became `a` itself.
    let text = main_of("let a = [1, 2]; let b = a; print(b[0]);");
    assert!(text.contains("copy_array b.a1[], a.a0[]"));
}

#[test]
fn values_keep_source_types() {
    let text = main_of(
        r#"enum E { A, B } let e = E::B; let b = e == E::A; let s = "hi"; print(b); print(s);"#,
    );
    assert!(text.contains("b.0: bool = equal E::B, E::A"));
    assert!(text.contains(r#"print("hi")"#));
}

#[test]
fn world_effects() {
    let text = ir("func pure(x: number) -> number { x + 1 } func loud() { print(1); }");
    assert!(text.contains("func pure(x.0: number) -> (number) {"));
    assert!(text.contains("func loud() -> () effects {"));
}

#[test]
fn code_after_an_infinite_loop_is_dropped() {
    let text = main_of("while true do { print(1); } print(2);");
    assert!(!text.contains("print(2)"));
    assert!(!text.contains("end"));
}

#[test]
fn unary_operators_use_mlog_names() {
    let text = function(
        "func f(x: number, b: bool) { print(~x); print(not b); }",
        "f",
    );
    assert!(text.contains("= not x.0")); // MLOG's bitwise `op not r a 0`
    assert!(text.contains("= lnot b.1")); // logical not, which MLOG lacks
}

#[test]
fn built_ins() {
    // @unit changes with `ubind`: `u` keeps the value it had when read.
    let text = main_of("let u = @unit; print(u); print(u);");
    assert!(text.contains("u.0: Unit = mindustry builtin(@unit) reads"));
    assert_eq!(lines(&text, "print(u.0)").len(), 2);
    // Fixed constants stay operands.
    let text = main_of("let c = @copper; let t = @this; print(c); print(t);");
    assert!(text.contains("print(@copper)"));
    assert!(text.contains("print(@this)"));
}

// The verifier.

/// What the verifier says of a `main` of the blocks `build` adds.
fn verified(build: impl FnOnce(&mut Function)) -> Result<(), String> {
    let mut program = Program::new(Function::new(Name::new("main")));
    build(&mut program.main);
    let count = program.main.block_count() as u32;
    program.main.order = (0..count).map(BlockId).collect();
    verify(&program)
}

fn block(instrs: Vec<Instr>, terminator: Terminator) -> Block {
    Block {
        params: Vec::new(),
        instrs,
        terminator,
    }
}

#[track_caller]
fn assert_rejected(message: &str, build: impl FnOnce(&mut Function)) {
    let error = verified(build).unwrap_err();
    assert!(error.contains(message), "{error}");
}

#[test]
fn the_verifier() {
    let end = || block(Vec::new(), Terminator::End);
    let one = Operand::number(1);
    verified(|f| {
        f.add_block(end());
    })
    .unwrap();
    assert_rejected("unreachable", |f| {
        f.add_block(end());
        f.add_block(end());
    });
    assert_rejected("passes 0 arguments for 1 parameters", |f| {
        let entry = f.add_block(end());
        let target = f.add_block(end());
        let v = f.new_value(Scalar::Number);
        f[target].params.push(v);
        f[entry].terminator = Terminator::Jump(Edge::to(target));
    });
    assert_rejected("never defined", |f| {
        let dest = f.new_value(Scalar::Number);
        let elem = f.new_value(Scalar::ElemRef);
        f.add_block(block(vec![Instr::Load { dest, elem }], Terminator::End));
    });
    assert_rejected("doesn't dominate", |f| {
        let entry = f.add_block(end());
        let v = f.new_value(Scalar::Number);
        let copied = f.new_value(Scalar::Number);
        let copy = |dest, src| Instr::Copy { dest, src };
        let join = f.add_block(block(vec![copy(copied, v.into())], Terminator::End));
        let left = f.add_block(block(vec![copy(v, one)], Terminator::Jump(Edge::to(join))));
        let right = f.add_block(block(Vec::new(), Terminator::Jump(Edge::to(join))));
        f[entry].terminator = Terminator::Branch {
            cmp: Cmp::Equal,
            left: one,
            right: one,
            then: Edge::to(left),
            otherwise: Edge::to(right),
        };
    });
    assert_rejected("entry function returns", |f| {
        f.add_block(block(Vec::new(), Terminator::Return(Vec::new())));
    });
    assert_rejected("store to a non-elemref", |f| {
        let elem = f.new_value(Scalar::Number);
        let store = Instr::Store { elem, value: one };
        f.add_block(block(vec![store], Terminator::End));
    });
}
