//! Compiled programs that once went against the game itself. The interpreter and
//! the emulator share their arithmetic and their world model, so comparing the two
//! can't show a wrong idea of the game: these tests give the literal output.

use mist::intern::Name;
use mist::{Options, compile_program};
use mist_vm::{Emulator, Ending, check, emulator};

use crate::codegen::{plain, ran};
use crate::{assert_has, interpreter, lowered};

fn text(source: &str) -> String {
    mist::compile(source, &Options::default()).unwrap().text
}

fn emulator_of(source: &str, block: Option<&str>, edit: impl Fn(&str) -> String) -> Emulator {
    let compiled = compile_program(source, &Options::default()).unwrap();
    let options = emulator::Options {
        keeps_object: true,
        block: block.map(Name::new),
        ..check::options(&compiled.program, &compiled.output)
    };
    let lines: Vec<String> = compiled.output.text.lines().map(edit).collect();
    Emulator::new(&lines.join("\n"), options).unwrap()
}

/// What the compiled program prints, checked against the reference interpreter.
fn printed(source: &str, block: Option<&str>) -> String {
    let out = emulator_of(source, block, str::to_owned)
        .run(emulator::STEPS, 1)
        .unwrap();
    assert_eq!(out.ending, Ending::End);
    let options = interpreter::Options {
        mlog_print: true,
        block: block.map(Name::new),
        ..interpreter::Options::default()
    };
    let reference = mist_vm::interpret(&lowered(source), &options);
    assert_eq!(out.printed.concat(), reference.printed.concat());
    out.printed.concat()
}

const TEAM: &str = "link c = core1; let t = c.sensor(@team); ";

/// The same, with the number that `sensor @team` gives.
fn printed_of_team(rest: &str, team: u32) -> String {
    let edit = |line: &str| match line.split(' ').collect::<Vec<_>>()[..] {
        ["sensor", result, _, "@team"] => format!("set {result} {team}"),
        _ => line.to_owned(),
    };
    let out = emulator_of(&format!("{TEAM}{rest}"), None, edit)
        .run(emulator::STEPS, 1)
        .unwrap();
    assert_eq!(out.ending, Ending::End);
    out.printed.concat()
}

/// `sensor @team` gives a number, which a `jump` compares with a team as 1
/// (MINDUSTRY.md W3).
#[test]
fn a_sensed_team_is_a_team() {
    let teams = [(0, "derelict"), (1, "sharded"), (2, "crux"), (5, "blue")];
    for (number, name) in teams {
        assert_eq!(printed_of_team("print(t);", number), format!("@{name}"));
        for (_, other) in teams {
            let test = format!("if t == @{other} then {{ print(1); }} else {{ print(0); }}");
            let expected = if other == name { "1" } else { "0" };
            assert_eq!(printed_of_team(&test, number), expected);
        }
        let arms = "match t { @sharded => print(1), @crux => print(2), @derelict => print(0), \
             _ => print(9) }";
        let arm = if number < 3 { number } else { 9 };
        assert_eq!(printed_of_team(arms, number), arm.to_string());
    }
}

#[test]
fn the_team_of_nothing_is_null() {
    let source = "let b = get_link(99); let t = b.sensor(@team); print(t); \
         if t == @derelict then { print(1); } else { print(0); }";
    assert_eq!(printed(source, None), "null0");
}

#[test]
fn comparing_a_team_costs_no_lookup() {
    let text = text(&format!("{TEAM}print(t == @crux);"));
    let expected = ["sensor _v0 core1 @team", "op equal _v0 _v0 2", "print _v0"];
    assert_eq!(text.lines().collect::<Vec<_>>(), expected);
}

/// `sensor @id` gives 0 for content without an index, as for the press.
#[test]
fn content_without_an_index_takes_no_case() {
    let source = "ubind @poly as u { match u.get_block(3, 4) { @graphite-press => print(0), \
         @router => print(1), @duo => print(2), @conveyor => print(3), _ => print(9) } }";
    assert_has(&text(source), &["read @counter"]);
    for (block, arm) in [
        ("@graphite-press", "0"),
        ("@router", "1"),
        ("@conveyor", "3"),
        ("@kiln", "9"),
        ("@air", "9"),
        ("@stone", "9"),
    ] {
        assert_eq!(printed(source, Some(block)), arm, "{block}");
    }
}

#[test]
fn a_unit_type_without_an_index_takes_no_case() {
    let source = "ubind @poly as u { match u.sensor(@type) { @dagger => print(0), \
         @mono => print(1), @poly => print(2), @mace => print(3), _ => print(9) } }";
    assert_has(&text(source), &["read @counter"]);
    for (kind, arm) in [("poly", "2"), ("dagger", "0"), ("quell-missile", "9")] {
        let edit = |line: &str| line.replace("ubind @poly", &format!("ubind @{kind}"));
        let out = emulator_of(source, None, edit)
            .run(emulator::STEPS, 1)
            .unwrap();
        assert_eq!(out.printed, [arm], "{kind}");
    }
}

/// `ucontrol getBlock` leaves its results as they were when the unit has died since
/// its `ubind` (MINDUSTRY.md §5.4).
#[test]
fn a_lost_unit_senses_nothing() {
    for method in ["get_block", "get_building"] {
        let source = format!(
            "ubind @poly as u {{ let x = u.sensor(@x); let y = u.sensor(@y); \
             wait(1); print(u.{method}(x, y)); print(u.{method}(y, x)); }}"
        );
        let edit = |line: &str| match line.starts_with("wait") {
            true => format!("{line}\nubind nothing"),
            false => line.to_owned(),
        };
        let out = emulator_of(&source, None, edit)
            .run(emulator::STEPS, 1)
            .unwrap();
        assert_eq!(out.printed, ["null", "null"], "{method}");
    }
}

#[test]
fn locating_ore_writes_no_variable_of_the_program() {
    let source = "expose building: number; building = 7; \
         ubind @poly as u { print(u.locate_ore(@copper).found); } print(building);";
    assert_eq!(printed(source, None), "17");
}

/// 8 + 1 equals 8.9999999 in MLOG, so `a[x]` needs its bounds check.
#[test]
fn an_equality_bounds_an_index_only_to_its_tolerance() {
    let source = "let mut a = [1, 2, 3, 4, 5, 6, 7, 8]; a[0] = @time; \
         let x = rand(16); if x + 1 == 8.9999999 then { print(a[x]); } print(0);";
    let out = ran(&plain(source)).outcome;
    assert_eq!((out.ending, out.printed.len()), (Ending::Stop, 0));
}

#[test]
fn odd_integers_past_2_to_the_52_print_exactly() {
    let source = "print(\"a\"); print(4503599627370497); print(\"b\");";
    assert_eq!(printed(source, None), "a4503599627370497b");
}
