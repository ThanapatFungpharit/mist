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
    content::load()
}

/// The text a program prints. The game prints content by name; the emulator
/// keeps its `@`.
fn shown(text: &str) -> String {
    let options = Options {
        content: content(),
        ..Options::default()
    };
    emulate(text, options)
        .unwrap()
        .printed
        .concat()
        .replace('@', "")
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
    ("sensor r core1 null", "null"),
    ("sensor r @copper @name", "copper"),
    ("sensor r @copper @size", "null"),
    ("sensor r @router @copper", "1"),
    ("sensor r @mono @copper", "null"),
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
        emulate(text, options).unwrap().printed.concat()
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
    )
    .unwrap();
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
    let mut em = Emulator::new("op add n n 1\nprint n", Options::default()).unwrap();
    assert_eq!(em.run(STEPS, 3).unwrap().printed, ["1", "2", "3"]);
}

// Time (LogicBlock.updateTile, LExecutor.WaitI).

/// The ticks `text` takes at 8 instructions a tick, and what it prints.
fn timed(text: &str) -> (u64, String) {
    let options = Options {
        ipt: 8,
        ..Options::default()
    };
    let mut main = Emulator::new(text, options).unwrap();
    let printed = run_linked(&mut main, &[], STEPS).unwrap().printed.concat();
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
    let helper = Emulator::new("set n 5\nstop", Options::default()).unwrap();
    let mut main = Emulator::new(
        "read r processor2 \"n\"\njump 0 notEqual r 5\n\
         read a processor2 \"@counter\"\nread b processor2 \"nothing\"\n\
         read c processor2 0\nprint a\nprint b\nprint c",
        Options::default(),
    )
    .unwrap();
    let helpers = [(Name::new("processor2"), Rc::new(RefCell::new(helper)))];
    let out = run_linked(&mut main, &helpers, STEPS).unwrap();
    assert_eq!(out.printed, ["1", "null", "null"]);
}

#[test]
fn memory_keeps_any_value() {
    let text = "write \"a\" cell1 0\nwrite @copper cell1 1\nwrite null cell1 2\n\
                read a cell1 0\nread b cell1 1\nread c cell1 2\nread d cell1 3\n\
                print a\nprint b\nprint c\nprint d";
    assert_eq!(shown(text), "acoppernull0"); // (STORAGE.md §8.4)
}

// Text that isn't a program (`Fault`).

fn fault(text: &str) -> String {
    emulate(text, Options::default()).unwrap_err().to_string()
}

#[test]
fn a_fault_says_which_line_and_why() {
    for (text, expected) in [
        (
            "print 1\n\nop foo a b c",
            "line 1, 'op foo a b c': no operation 'foo'",
        ),
        ("print", "line 0, 'print': it needs 1 operands, not 0"),
        ("jump x always", "line 0, 'jump x always': 'x' isn't a line"),
        (
            "jump 0 near a b",
            "line 0, 'jump 0 near a b': no test 'near'",
        ),
        (
            "op add r 1",
            "line 0, 'op add r 1': 'op add' takes two operands",
        ),
        (
            "print \"abc",
            "line 0, 'print \"abc': the string \"abc isn't closed",
        ),
        (
            "print \"a\\\"",
            "line 0, 'print \"a\\\"': the string \"a\\\" isn't closed",
        ),
        (
            "print 1\nfly up",
            "line 1, 'fly up': the emulator doesn't model this instruction",
        ),
    ] {
        assert_eq!(fault(text), expected);
    }
}

#[test]
fn a_fault_of_a_helper_names_it() {
    let new = |text| Emulator::new(text, Options::default()).unwrap();
    let mut main = new("wait 1");
    let helpers = [(
        Name::new("processor1"),
        Rc::new(RefCell::new(new("fly up"))),
    )];
    let found = run_linked(&mut main, &helpers, STEPS).unwrap_err();
    assert!(found.message.ends_with("(on processor1)"), "{found}");
}

/// Whatever the text, the emulator runs it or says why not.
#[test]
fn no_text_panics() {
    let words: Vec<&str> = "set op jump select read write lookup wait print printchar format \
        printflush drawflush draw end stop sensor packcolor unpackcolor setrate ubind ucontrol \
        uradar radar ulocate getlink control add not rand noise logn div shl always equal \
        strictEqual lessThan item team unit block getBlock within build move ore building core \
        triangle color x y _s0 cell1 bank2 processor1 message1 @this @unit @counter @links \
        @itemCount @copper @poly @health @type @id @name @size @color @air 0 1 -1 1.5 1e300 -1e300 \
        0x10 % %ff0000 null true false \" \"\" \"a \"a\" \"日本\" \"\\ \"\\\\\" \"\\ud800\" \
        \"\\u12\" \"@dead\" \"<building\" \"<building 1>\" \"{0}\" 日 # ; a: \t \r"
        .split(' ')
        .collect();
    let mut state = 1_u64;
    let mut below = |size: usize| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (state >> 33) as usize % size
    };
    let (mut ran, mut faults) = (0, 0);
    for round in 0..300_000 {
        let lines: Vec<String> = (0..below(6))
            .map(|_| {
                // A line of the shape of an instruction, or of anything.
                let first = if below(20) == 0 { words.len() } else { 26 };
                let mut line = vec![words[below(first)]];
                line.extend((0..below(10)).map(|_| words[below(words.len())]));
                line.join(" ")
            })
            .collect();
        let options = Options {
            buffers: round % 3 == 0,
            block: (round % 5 == 0).then(|| Name::new("@conveyor")),
            restarts_at_zero: round % 7 == 0,
            ..Options::default()
        };
        let outcome = Emulator::new(&lines.join("\n"), options).and_then(|mut emulator| {
            if round % 4 == 0 {
                run_linked(&mut emulator, &[], 50)
            } else {
                emulator.run(50, 2)
            }
        });
        if outcome.is_ok() {
            ran += 1;
        } else {
            faults += 1;
        }
    }
    assert!(ran > 10_000 && faults > 10_000, "{ran} {faults}");
}
