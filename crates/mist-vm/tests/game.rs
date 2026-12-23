//! What the game itself computes: results recorded from Mindustry's own logic
//! executor (`LExecutor`, v160). The interpreter and the emulator share their
//! arithmetic and their world model, so comparing the two can't show a wrong
//! idea of the game: these tests give the literal output.

use std::cell::RefCell;
use std::rc::Rc;

use mist::content::{self, Content};
use mist::intern::Name;
use mist_vm::emulator::{Options, STEPS, run_linked};
use mist_vm::world::Processor;
use mist_vm::{Emulator, emulate};

fn content() -> Content {
    content::load(content::DEFAULT_VERSION).unwrap().categories
}

/// The text a program prints. The game prints content by name; the emulator
/// keeps its `@`.
fn shown(text: &str) -> String {
    let options = Options {
        content: content(),
        keeps_object: true,
        ..Options::default()
    };
    emulate(text, options).printed.concat().replace('@', "")
}

/// Each line, then `print r` (and `stop`), and the text the game printed.
const LINES: &[(&str, &str)] = &[
    (r#"op equal r "abc" 1"#, "1"),
    (r#"op equal r null "abc""#, "0"),
    ("op equal r null 0", "1"),
    ("op equal r @copper @copper", "1"),
    ("op strictEqual r null 0", "0"),
    ("op strictEqual r 1 1.0000001", "0"),
    ("op emod r -7 3", "2"),
    ("op ushr r -1 60", "15"),
    ("op shr r -1 60", "-1"),
    ("op logn r 8 2", "3"),
    ("op logn r 8 1", "null"),
    ("op sign r -2.5 0", "-1"),
    ("op round r 2.5 0", "3"),
    ("op round r -2.5 0", "-2"),
    ("op noise r 1.5 -2.25", "-0.02149525678227844"),
    ("op angleDiff r 350 20", "30"),
    ("op angle r 1 2", "63.435035705566406"),
    ("op angle r 3 1", "18.43501853942871"),
    ("op angle r -1 -2", "243.43504333496094"),
    ("op angle r 0 -1", "270"),
    ("op angle r 1e300 1", "9.530565148452297E-5"),
    ("op len r 1 2", "2.2360680103302"),
    ("op len r 0.1 0.2", "0.22360680997371674"),
    ("op len r 1e300 0", "null"),
    ("op not r 5 0", "-6"),
    (r#"op add r "abc" 1"#, "2"),
    ("op abs r @copper 0", "1"),
    ("set r 0xff", "255"),
    ("set r -0x10", "-16"),
    ("set r 0b101", "5"),
    ("set r 1e3", "1000"),
    ("set r .5", "0.5"),
    ("set r +5", "5"),
    ("set r 1.e5", "100000"),
    ("set r 1e400", "0"),
    ("set r 0xffffffffffffffff", "-1"),
    ("set r 9223372036854775808", "null"),
    ("set r %ffffff", "0"),
    ("set r %ff800080", "0"),
    (r#"set r "a\qb\\c""#, r#"a\qb\c"#),
    ("set r 4503599627370497", "4503599627370497"),
    ("set r 0.49999999999999994", "0.49999999999999994"),
    ("select r strictEqual null 0 1 2", "2"),
    ("select r always 0 0 1 2", "1"),
    ("packcolor r 1 0.5 0 2", "0"),
    ("unpackcolor r a b c %80402010", "0.501960813999176"),
    ("lookup team r 2", "crux"),
    ("lookup team r null", "derelict"),
    ("lookup team r 7", "team#7"),
    ("lookup team r 256", "null"),
    ("lookup block r 0", "graphite-press"),
    ("sensor r @air @id", "0"),
    ("sensor r @stone @id", "0"),
    ("sensor r @quell-missile @id", "0"),
    ("sensor r @router @id", "50"),
    ("sensor r @crux @id", "2"),
    (r#"sensor r "abc" @size"#, "3"),
    ("sensor r 5 @dead", "1"),
    ("sensor r null @dead", "1"),
    ("sensor r null @team", "null"),
    ("sensor r core1 @team", "1"),
    ("sensor r core1 @name", "null"),
    ("read r cell1 64", "null"),
    ("read r cell1 -1", "null"),
    ("read r cell1 63", "0"),
    ("read r cell1 @copper", "0"),
    ("read r nothing 0", "null"),
    (r#"read r "abc" 1"#, "98"),
    (r#"read r "abc" 3"#, "null"),
    ("read r @copper 0", "null"),
];

const PROGRAMS: &[(&str, &str)] = &[
    ("set r 1\nset @counter null\nset r 2\nprint r", "2"),
    ("set r 1\nop div @counter 1 0\nset r 2\nprint r", "2"),
    ("set r 1\nset @counter \"x\"\nset r 2\nprint r", "2"),
    (
        "op add n n 1\njump 4 greaterThan n 2\nset @counter -1\nprint 9\nprint n",
        "3",
    ),
    ("set @counter 2.5\nprint 1\nprint 2\nprint @counter", "24.5"),
    (
        "print \"{0}{\"\nprint \"1}\"\nprint \"x\"\nformat \"a\"\nformat \"b\"",
        "abx",
    ),
    ("print \"{\"\nprint \"0\"\nprint \"}-\"\nformat 7", "7-"),
    ("printchar 65\nprintchar null\nprintchar 66.9", "AB"),
    (
        "set null 5\nset true 3\nset @pi 4\nprint null\nprint true",
        "null1",
    ),
];

#[test]
fn lines_give_what_the_game_gives() {
    let failed: Vec<_> = (LINES.iter())
        .map(|(line, printed)| (line, shown(&format!("{line}\nprint r\nstop")), printed))
        .filter(|(_, got, printed)| got != *printed)
        .collect();
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn programs_print_what_the_game_prints() {
    let failed: Vec<_> = (PROGRAMS.iter())
        .map(|(text, printed)| (text, shown(&format!("{text}\nstop")), printed))
        .filter(|(_, got, printed)| got != *printed)
        .collect();
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn the_text_buffer_holds_400_characters() {
    // A number is added whole while there is room; a string is cut.
    let text = "op add n n 1\nprint 1234567\njump 0 lessThan n 57\nprint \"abcdefgh\"";
    let printed = |buffers| {
        let options = Options {
            buffers,
            ..Options::default()
        };
        emulate(text, options).printed.concat()
    };
    assert_eq!(printed(true), "1234567".repeat(57) + "a");
    assert_eq!(printed(false).len(), 407);
}

#[test]
fn a_unary_op_ignores_its_second_operand() {
    // It may only declare a name (CODEGEN.md G16).
    assert_eq!(shown("op floor r 2.5 kiln\nprint r"), "2");
    assert_eq!(shown("op abs r -3 kiln\nprint r"), "3");
}

#[test]
fn a_keyword_declares_no_variable() {
    let mut em = Emulator::new(
        "ulocate building battery true @copper x y found b",
        Options::default(),
    );
    for (name, exists) in [("battery", false), ("b", true)] {
        let name = Name::new(name);
        em.write(name, mist::mlog::Value::Number(3.0));
        assert_eq!(em.read(name).number() == 3.0, exists, "{name}");
    }
}

#[test]
fn only_a_newline_ends_a_line() {
    assert_eq!(shown("read x \"a\u{1c}b\" 1\nprint x\n"), "28");
    assert_eq!(shown("read x \"a\u{2028}b\" 1\nprint x\n"), "8232");
}

#[test]
fn a_run_keeps_every_variable() {
    let mut em = Emulator::new("op add n n 1\nprint n", Options::default());
    assert_eq!(em.run(STEPS, 3).printed, ["1", "2", "3"]);
}

// Time (LogicBlock.updateTile, LExecutor.WaitI).

/// The ticks `text` takes at 8 instructions a tick, and what it prints.
fn timed(text: &str) -> (u64, String) {
    let options = Options {
        ipt: 8,
        ..Options::default()
    };
    let mut main = Emulator::new(text, options);
    let printed = run_linked(&mut main, &[], STEPS).printed.concat();
    (main.ticks, printed)
}

#[test]
fn a_wait_takes_its_time() {
    let (ticks, printed) = timed("wait 0.5\nprint 1");
    assert_eq!(printed, "1");
    assert!((30..=32).contains(&ticks), "{ticks}");
    // A wait of nothing ends the tick.
    assert_eq!(timed("wait 0\nwait 0\nprint 1").0, 3);
}

#[test]
fn a_waiting_processor_saves_up_five_ticks() {
    let (ticks, _) = timed(&format!("wait 1{}", "\nop add n n 1".repeat(100)));
    // 40 lines in the tick the wait ends, then 8 in each.
    assert!((61 + 7..=61 + 10).contains(&ticks), "{ticks}");
}

#[test]
fn processors_read_each_others_variables_as_in_game() {
    let helper = Emulator::new("set n 5\nstop", Options::default());
    let mut main = Emulator::new(
        "read r processor2 \"n\"\njump 0 notEqual r 5\n\
         read a processor2 \"@counter\"\nread b processor2 \"nothing\"\n\
         read c processor2 0\nprint a\nprint b\nprint c",
        Options::default(),
    );
    let helpers = [(Name::new("processor2"), Rc::new(RefCell::new(helper)))];
    let out = run_linked(&mut main, &helpers, STEPS);
    assert_eq!(out.printed, ["1", "null", "null"]);
}
