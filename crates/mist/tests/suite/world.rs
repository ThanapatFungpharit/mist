//! Mindustry operations, links and the world model (MINDUSTRY.md).

use mist::analysis::names::name_values;
use mist::codegen::Output;
use mist::intern::Name;
use mist::ir::*;
use mist::storage::Options;
use mist::syntax::parse;
use mist_vm::{Emulator, check};
use rayon::prelude::*;

use crate::codegen::{
    DEFAULT, DRAFT, Ran, emulated, generate, like, plain, ran_right, setups, some_like,
    starts_like, try_planned,
};
use crate::storage::memory;
use crate::{assert_each, assert_errors, assert_rejected, count, errors, lowered, run};

const HAUL: &str = "// A mono carries copper from the core to a linked container.
link box = container1;

// Units transfer items within about 3 tiles. Controls the unit it is given:
// called inside a `ubind` block, with that block's unit.
func go_to(u: Unit, x: number, y: number) -> bool {
    u.approach(x, y, 2);
    u.within(x, y, 3)
}

ubind @mono as u {
    let core = u.locate_building(BlockGroup::Core, false);
    if u.sensor(@totalItems) == 0 then {
        // Empty: fetch a load from the core.
        if go_to(u, core.x, core.y) then {
            u.take_item(u.get_building(core.x, core.y), @copper, 20);
        }
    } else {
        // Loaded: drop it in the container.
        if go_to(u, box.sensor(@x), box.sensor(@y)) then {
            u.drop_item(box, 20);
        }
    }
}
";

/// A function that controls the unit it is given, called in a block.
const PATROL: &str = r#"
    func patrol(u: Unit, x: number) {
        u.move(x, 0);
        u.boost(x > 5);
        u.set_flag(x);
        print(x);
        u.approach(x, x, 1);
    }
    ubind @poly as p { patrol(p, 1); patrol(p, 7); patrol(p, 3); } else { print("none"); }
    "#;

/// Links live across a recursive call, which never saves them.
const COUNT: &str = "
    link msg = message1;
    func count(n: number) -> number {
        if n <= 0 then { return 0; }
        print(n);
        msg.print_flush();
        let r = count(n - 1);
        msg.print_flush();
        r + 1
    }
    print(count(3));
    ";

/// Drawing and waiting in a loop.
const DRAWING: &str = "
    link display = display1;
    let mut x = 0;
    while x < 3 do {
        draw_clear(0, 0, 0);
        draw_color(255, x * 80, 0, 255);
        draw_rect(x, x, 10, 10);
        draw_poly(40, 40, 6, 10, x * 15);
        display.draw_flush();
        wait(0.1);
        x += 1;
    }
    ";

/// Unit control in blocks, and a function that binds its own unit.
const CONTROL: &str = "
    func other() { ubind @mono as m { m.move(0, 0); } }
    ubind @poly as u {
        u.move(10, 20);
        u.boost(true);
        u.approach(1, 2, 3);
        u.set_flag(u.sensor(@x) + 1);
    }
    other();
    ubind @poly as u release { u.stop(); }
    ";

/// Two units in turn; an else for no unit.
const TWO_UNITS: &str = r#"
    ubind @poly as a { a.move(1, 1); }
    ubind @mono as b {
        b.move(2, 2);
        if b.within(0, 0, 5) then { b.drop_item(get_link(0), 10); }
    } else {
        print("no mono");
    }
    "#;

const WORLD: &[&str] = &[
    HAUL,
    PATROL,
    COUNT,
    DRAWING,
    CONTROL,
    TWO_UNITS,
    // Links in functions and the entry point; printflush.
    "
    link msg = message1;
    func report(n: number) { print(n); msg.print_flush(); }
    report(1); report(2);
    ",
    // Sensing: numbers, bools and other types.
    r#"
    link core = core1;
    print(core.sensor(@copper));
    print(core.sensor(@health));
    if core.sensor(@enabled) then { print("on"); }
    print(core.sensor(@team));
    print(core.sensor(@firstItem));
    print(core.sensor(@name));
    "#,
    // Radar and locate; binding a unit value.
    "
    link turret = ripple1;
    let found = turret.radar(UnitFilter::Enemy, UnitFilter::Flying, UnitFilter::Any, Pick::HighestHealth);
    turret.aim_unit(found, true);
    ubind @flare as u {
        let near = u.radar(UnitFilter::Ally, UnitFilter::Any, UnitFilter::Any, Pick::Farthest);
        u.aim_unit(near, false);
        let core = u.locate_building(BlockGroup::Core, false);
        u.take_item(u.get_building(core.x, core.y), @copper, 5);
    }
    ubind found as f { f.stop(); }
    ",
    // Memory through a link; another processor's variables.
    r#"
    link cell = cell4;
    link other = processor1;
    for i in 0..4 do { cell.write(i, i * i); }
    let total = cell.read(1) + cell.read(3);
    print(total);
    other.write_var("speed", total);
    print(other.read_var("speed"));
    "#,
    // Buildings: control.
    "
    link door = door1;
    link sorter = sorter1;
    door.set_enabled(false);
    sorter.configure(@lead);
    let gun = get_link(2);
    gun.aim(10, 20, true);
    ",
];

/// A `ubind … release` block with several ways out, and how often it is entered.
const RELEASE_EXITS: [(&str, usize); 2] = [
    // A return leaves the block.
    (
        "
    func f(n: number) {
        ubind @poly as u release {
            if n > 0 then { return; }
            u.move(1, 2);
        }
    }
    f(1); f(0);
    ",
        2,
    ),
    // A break leaves the block; a loop inside it does not.
    (
        "
    let mut k = 0;
    while k < 3 do {
        k += 1;
        ubind @poly as u release {
            for i in 0..2 do { if i == 1 then { break; } u.set_flag(i); }
            if k == 2 then { continue; }
            if k == 3 then { break; }
            u.stop();
        }
    }
    ",
        3,
    ),
];

fn text(source: &str) -> String {
    generate(&plain(source), DEFAULT).text
}

/// The operands of the first line that starts with `keyword`.
fn operands_of(text: &str, keyword: &str) -> Vec<String> {
    let line = text.lines().find(|line| starts_like(line, keyword));
    let line = line.unwrap_or_else(|| panic!("no {keyword} in\n{text}"));
    line.split(' ').map(str::to_owned).collect()
}

#[test]
fn world_programs_behave_as_planned() {
    let setups = setups();
    let exits = RELEASE_EXITS.map(|(source, _)| source);
    let all: Vec<&str> = WORLD.iter().chain(&exits).copied().collect();
    all.par_iter().for_each(|source| {
        for (options, stack) in &setups {
            ran_right(&try_planned(source, options, *stack).unwrap());
        }
        let log = check::reference(&plain(source), None).log;
        assert_eq!(run(&lowered(source)).log, log, "{source}");
    });
}

#[test]
fn a_world_log_shows_each_change_with_its_unit() {
    let expected = [
        "ucontrol move <poly> 10 20",
        "ucontrol boost <poly> 1",
        "ucontrol approach <poly> 1 2 3",
        "ucontrol flag <poly> 2",
        "ucontrol move <mono> 0 0",
        "ucontrol stop <poly>",
        "ucontrol unbind <poly>",
    ];
    assert_eq!(ran_right(&plain(CONTROL)).outcome.log, expected);
}

#[test]
fn the_comparison_sees_a_missing_bind() {
    let program = plain(TWO_UNITS);
    let output = generate(&program, DEFAULT);
    let lines = output.text.lines();
    let broken: Vec<&str> = lines.filter(|line| *line != "ubind @mono").collect();
    assert!(broken.len() < output.text.lines().count());
    let text = broken.join("\n");
    let got = emulated(&program, Output { text, ..output }, 1).outcome;
    assert!(!check::is_same(&got, &check::reference(&program, None)));
}

// Binding (MINDUSTRY.md W5).

/// Every method acts on `@unit`: no copy and no second bind.
#[test]
fn a_block_binds_once_and_checks_for_a_unit() {
    let text = text("ubind @poly as u { u.move(1, 2); u.boost(true); u.stop(); }");
    let expected = [
        "ubind @poly",
        "jump 0 equal @unit null",
        "ucontrol move 1 2",
        "ucontrol boost 1",
        "ucontrol stop",
    ];
    assert_eq!(text.lines().collect::<Vec<_>>(), expected);
}

/// A block binds once, whatever runs inside it, calls to functions that control
/// the unit included.
#[test]
fn methods_never_bind() {
    for (source, blocks) in [(HAUL, 1), (CONTROL, 3), (PATROL, 1)] {
        let text = text(source);
        let binds = text.lines().filter(|x| x.starts_with("ubind"));
        assert_eq!(binds.count(), blocks, "{text}");
    }
}

#[test]
fn no_unit_runs_the_else() {
    let program = plain(PATROL);
    let output = generate(&program, DEFAULT);
    let mut emulator = Emulator::new(&output.text, check::options(&program, &output)).unwrap();
    emulator.world.units_exist = false;
    let outcome = emulator.run(100_000, 1).unwrap();
    assert_eq!(outcome.printed, ["none"]);
    assert_eq!(outcome.log, [""; 0]);
}

#[test]
fn release_unbinds_on_every_exit() {
    let short = text("ubind @poly as u release { u.move(1, 2); }");
    assert_eq!(short.lines().last(), Some("ucontrol unbind"));
    for (source, entered) in RELEASE_EXITS {
        let log = ran_right(&plain(source)).outcome.log;
        let unbinds = log.iter().filter(|x| x.starts_with("ucontrol unbind"));
        assert_eq!(unbinds.count(), entered, "{log:?}");
    }
}

/// `patrol` only controls its unit, which is `@unit`: the argument is never read,
/// so its copy is left out, as is the bind's `set v @unit`.
#[test]
fn a_unit_parameter_costs_no_line() {
    let program = plain(PATROL);
    assert!(!some_like(
        &generate(&program, DEFAULT).text,
        "set _v# @unit"
    ));
    // Without the copies tail duplication makes to save jumps (G10). The last call
    // returns past the jump over the `else` (G10, return addresses threaded), which
    // then goes.
    assert_eq!(generate(&program, DRAFT).sizes[&Name::default()], 13);
}

// Links.

#[test]
fn a_link_is_its_blocks_name() {
    let text = text("link msg = message1; print(1); msg.print_flush();");
    assert!(text.starts_with("print 1\nprintflush message1"), "{text}");
}

#[test]
fn a_link_has_no_variable_and_is_not_saved() {
    let program = plain(COUNT);
    let (mut links, mut saves) = (0, 0);
    let functions = [&program.main]
        .into_iter()
        .chain(program.functions.values());
    for (f, names) in functions.zip(name_values(&program).into_values()) {
        for i in f.instrs() {
            match i {
                Instr::Mindustry { name, dests, .. } if *name == "link" => {
                    assert_eq!(names[dests[0].index()], None);
                    links += 1;
                }
                Instr::Save { saved, .. } => {
                    assert!(
                        saved
                            .values
                            .iter()
                            .all(|v| f.type_of((*v).into()) != Scalar::Building)
                    );
                    saves += 1;
                }
                _ => {}
            }
        }
    }
    assert!(links > 0 && saves > 0);
}

#[test]
fn a_linked_block_cant_hold_arrays_or_the_stack() {
    let array = "link c = cell1; let mut a = [0; 70]; a[@tick] = 1; print(a[1]); c.print_flush();";
    let recursive = "link b = bank1; func f(n: number) -> number { if n <= 0 then { return 0; } \
         f(n - 1) + n } print(f(3)); b.print_flush();";
    for (source, options, stack) in [
        (array, memory(&["cell1"]), None),
        (recursive, Options::default(), Some("bank1")),
    ] {
        let error = try_planned(source, &options, stack).err().unwrap();
        assert!(error.to_string().contains("linked"), "{error}");
    }
}

// Checking.

#[test]
fn links_and_blocks_have_their_own_syntax() {
    assert!(parse("link msg = message1;").is_ok());
    let cases = [
        ("link msg = message;", "linked block"),
        ("let u = ubind(@poly);", "expected 'as'"),
    ];
    assert_rejected(&cases, parse);
}

#[test]
fn wrong_uses_of_the_world_are_reported() {
    assert_errors(&[
        ("link a = message1; link a = message2;", "already declared"),
        ("link a = message1; link b = message1;", "already linked"),
        ("link a = message1; a = get_link(0);", "immutable"),
        ("let x = @health;", "property"),
        ("link c = core1; c.sensor(5);", "property constant"),
        ("link c = core1; c.fly();", "no method 'fly'"),
        ("link c = core1; c.read();", "takes 1 argument"),
        ("enum Pick { A }", "built-in enum"),
        (
            "link t = ripple1; let k = UnitFilter::Enemy; \
             t.radar(k, UnitFilter::Any, UnitFilter::Any, Pick::Nearest);",
            "constant UnitFilter",
        ),
        ("ubind @poly as u { u.move(true, 1); }", "expected a number"),
        // Unit binding (MINDUSTRY.md W5).
        (
            "ubind @poly as u { u.stop(); } u.stop();",
            "'u' is out of scope",
        ),
        (
            "ubind @poly as u { ubind @mono as m { m.stop(); } }",
            "can't be nested",
        ),
        (
            "func f() { ubind @mono as m { m.stop(); } } ubind @poly as u { f(); }",
            "'f' binds a unit, which would replace 'u'",
        ),
        (
            "ubind @poly as u { let v = u; v.stop(); }",
            "'stop' controls a unit",
        ),
        (
            "func g(u: Unit) { u.stop(); } g(@unit);",
            "'g' controls its unit 'u'",
        ),
        (
            "func g(u: Unit) { u.stop(); ubind @mono as m { m.stop(); } }",
            "can't bind a unit itself",
        ),
        ("ubind 5 as u { }", "'ubind' takes a unit type"),
        ("enum UnitFilter { A }", "built-in enum"),
        ("func wait(s: number) {}", "built-in function"),
        // Out of scope is reported only in the same body.
        (
            "func f() { ubind @poly as u { u.stop(); } } func g() { print(u); }",
            "unknown name 'u'",
        ),
        ("struct Spot { x: number }", "built-in struct"),
        ("let x = sin(1, 2);", "takes 1 argument"),
    ]);
}

#[test]
fn operations_that_find_things_check() {
    let source = "
        link r = reactor1;
        let t: Block = r.sensor(@type);
        func f() { r.print_flush(); }
        f();
        ubind @poly as u {
            let k: UnitType = u.sensor(@type);
            let s: Spot = u.locate_ore(@copper);
            let d = u.locate_damaged();
            let c: Spot = u.locate_building(BlockGroup::Core, true);
            if c.found then { u.move(c.x, c.y); }
            if s.found and d.found and u == u and r != r then { u.move(s.x, d.y); }
            let b: Building = u.get_building(1, 2);
            if u.get_block(1, 2) == @conveyor then { u.build(1, 2, @titanium-conveyor, 0); }
        }";
    assert_eq!(errors(source), [""; 0]);
}

/// MINDUSTRY.md W8: one error, and nothing cascades from it.
#[test]
fn an_old_name_gives_the_new_one() {
    for (source, error) in [
        (
            "link m = message1; m.printflush();",
            "a Building has no method 'printflush'; it is now 'print_flush'",
        ),
        (
            "@unit.target(1, 2, true);",
            "an Unit has no method 'target'; it is now 'aim'",
        ),
        (
            "@unit.pay_take(true);",
            "an Unit has no method 'pay_take'; it is now 'take_unit' or 'take_building'",
        ),
        (
            "let a = [1, 2]; print(len(a));",
            "unknown function 'len'; it is now 'hypot'",
        ),
        (
            "print(idiv(7, 2));",
            "unknown function 'idiv'; it is now 'div_floor'",
        ),
        (
            "func f(g: Group) {}",
            "unknown type 'Group'; it is now 'BlockGroup'",
        ),
        (
            "let t = Target::Any;",
            "unknown enum 'Target'; it is now 'UnitFilter'",
        ),
    ] {
        assert_eq!(errors(source), [error]);
    }
    let source = "enum Target { A } func len(a: number) -> number { a + 1 } print(len(2));";
    assert_eq!(run(&lowered(source)).printed, ["3"]);
}

// Warnings.

#[test]
fn full_buffers_are_warned_about() {
    let warnings = |source: &str| generate(&plain(source), DEFAULT).warnings;
    let has = |source: &str, text: &str| warnings(source).iter().any(|w| w.contains(text));
    assert_each(
        &[
            "let mut i = 0; while i < 9 do { draw_rect(i, i, 1, 1); i += 1; }",
            "func dot(i: number) { draw_rect(i, i, 1, 1); } \
             let mut i = 0; while i < 9 do { dot(i); i += 1; }",
        ],
        |source| has(source, "draw buffer"),
    );
    let long = "x".repeat(250);
    let twice = |between: &str| {
        format!(
            "link m = message1; print(\"{long}\"); {between} print(\"{long}\"); m.print_flush();"
        )
    };
    assert!(has(&twice(""), "text buffer"));
    let flushed = "link d = display1; func show() { d.draw_flush(); } \
         let mut i = 0; while i < 9 do { draw_rect(i, i, 1, 1); show(); i += 1; }";
    for source in [DRAWING, flushed, &twice("m.print_flush();")] {
        assert_eq!(warnings(source), [""; 0]);
    }
}

// The instructions. They are given literally: the interpreter and the emulator
// share the table of operations (MINDUSTRY.md W4, W8).

#[test]
fn each_name_stands_for_an_instruction() {
    let filters = "UnitFilter::Enemy, UnitFilter::Any, UnitFilter::Any";
    for (call, line) in [
        (
            "t.radar({f}, Pick::Nearest)",
            "radar enemy any any distance ripple1 1 ",
        ),
        (
            "t.radar({f}, Pick::Farthest)",
            "radar enemy any any distance ripple1 0 ",
        ),
        (
            "t.radar({f}, Pick::LowestMaxHealth)",
            "radar enemy any any maxHealth ripple1 0 ",
        ),
        (
            "u.radar({f}, Pick::HighestArmor)",
            "uradar enemy any any armor 0 1 ",
        ),
        ("u.take_unit()", "ucontrol payTake 1"),
        ("u.take_building()", "ucontrol payTake 0"),
        ("u.aim(1, 2, true)", "ucontrol target 1 2 1"),
        ("t.aim(1, 2, true)", "control shoot ripple1 1 2 1"),
        ("t.set_enabled(false)", "control enabled ripple1 0"),
        ("print(hypot(@links, 4))", "op len "),
        ("print(div_floor(@links, 4))", "op idiv "),
    ] {
        let mut call = call.replace("{f}", filters);
        if call.contains("radar") {
            call = format!("print({call}.sensor(@x))");
        }
        let text = text(&format!("link t = ripple1; ubind @poly as u {{ {call}; }}"));
        assert!(
            text.lines().any(|x| x.starts_with(line)),
            "{line} in\n{text}"
        );
    }
}

#[test]
fn a_bool_sensor_is_normalized() {
    let branched = text("link b = door1; if b.sensor(@enabled) then { print(1); }");
    let lines: Vec<&str> = branched.lines().collect();
    assert_eq!(lines[0], "sensor _v0 door1 @enabled");
    // Only branched on: the jump tests the sensed number itself.
    assert!(like(lines[1], "jump * equal _v0 0"), "{branched}");
    let printed = text("link b = door1; let e = b.sensor(@enabled); print(e);");
    assert_eq!(printed.lines().nth(1), Some("op notEqual _v0 _v0 0"));
}

/// Merging waits in the MLOG (CODEGEN.md G10) is invisible in the log.
#[test]
fn waits_with_nothing_logged_between_are_one() {
    let source = "wait(1); wait(-1); print(0); wait(2); @this.print_flush(); wait(0.5);";
    let log = run(&lowered(source)).log;
    assert_eq!(log.first().unwrap(), "wait 3");
    assert_eq!(log.last().unwrap(), "wait 0.5");
}

/// `ucontrol within` leaves its result as it was with no unit, as in `LExecutor`:
/// hence the `set` before it. The result may share a variable with an operand: it
/// then gets a temporary.
#[test]
fn within_is_false_at_first_and_never_overwrites_its_operands() {
    let text_of = |source| text(source).lines().map(str::to_owned).collect::<Vec<_>>();
    let lines = text_of("ubind @poly as u { if u.within(1, 2, 3) then { print(1); } }");
    let at = lines
        .iter()
        .position(|x| x.starts_with("ucontrol within"))
        .unwrap();
    assert!(like(&lines[at - 1], "set * 0"), "{lines:?}");
    let lines = text_of(HAUL);
    let within = lines.iter().filter(|x| x.starts_with("ucontrol within"));
    for line in within {
        let words: Vec<&str> = line.split(' ').collect();
        let (result, before) = words.split_last().unwrap();
        assert!(!before[2..].contains(result), "{line}");
    }
}

#[test]
fn locate_reads_the_position_outputs() {
    let program = plain(
        "ubind @poly as u { \
         let c = u.locate_building(BlockGroup::Core, true); \
         if c.found then { u.move(c.x, c.y); } }",
    );
    let text = ran_right(&program).output.text;
    let locate = operands_of(&text, "ulocate");
    let [x, y, found] = [5, 6, 7].map(|n| locate[n].as_str());
    assert!(text.contains(&format!("ucontrol move {x} {y}")), "{text}");
    let tests_it = |line: &str| line.starts_with("jump") && line.split(' ').any(|w| w == found);
    assert!(text.lines().any(tests_it), "{text}");
}

/// What `ulocate` writes last, with no other line to get it.
#[test]
fn locate_gives_the_building() {
    let program = plain(
        "ubind @poly as u { \
         let core = u.locate_building(BlockGroup::Core, false); \
         if core.found then { u.take_item(core.building, @copper, 5); } \
         let hurt = u.locate_damaged(); \
         if hurt.building != null then { print(hurt.building.sensor(@health)); } \
         let ore = u.locate_ore(@copper); \
         if ore.building == null then { print(\"free\"); } }",
    );
    let Ran {
        output, outcome, ..
    } = ran_right(&program);
    assert_eq!(outcome.printed.concat(), "1free");
    let text = output.text;
    let core = &operands_of(&text, "ulocate building")[8];
    let damaged = &operands_of(&text, "ulocate damaged")[8];
    assert!(
        text.contains(&format!("ucontrol itemTake {core} @copper 5")),
        "{text}"
    );
    assert!(
        some_like(&text, &format!("sensor * {damaged} @health")),
        "{text}"
    );
    assert!(!text.contains("getBlock"));
}

/// The second search's results need no copies into `s` (STORAGE.md M7).
#[test]
fn assigning_a_variable_again_writes_its_own_names() {
    let text = text(
        "ubind @poly as u { let mut s = u.locate_building(BlockGroup::Core, false); \
         if not s.found then { s = u.locate_building(BlockGroup::Turret, false); } \
         print(s.x); print(s.y); }",
    );
    let first = operands_of(&text, "ulocate building core")[5..7].to_vec();
    let second = operands_of(&text, "ulocate building turret")[5..7].to_vec();
    assert_eq!(first, second);
    let mut after = text
        .lines()
        .skip_while(|x| !x.starts_with("ulocate building turret"));
    after.next();
    let expected = first.iter().map(|name| format!("print {name}"));
    assert!(after.eq(expected), "{text}");
}

/// The value after the `if` takes the variable the loop keeps it in (STORAGE.md
/// M7), and one `select` chooses it (CODEGEN.md G17).
#[test]
fn the_best_so_far_is_chosen_in_place() {
    let text = text(
        "link c = core1; let mut best = 0; for i in 0..@links do { \
         let v = get_link(i).sensor(@copper); if v > best then { best = v; } } print(best);",
    );
    assert!(!some_like(&text, "set _v# _v#"), "{text}");
    assert_eq!(count(&text, "select "), 1);
    let chosen = operands_of(&text, "select");
    assert!(chosen[5..].contains(&chosen[1]), "{text}");
}

/// A copy that only `getBlock`'s results would "read" is dead (G10).
#[test]
fn a_unit_instructions_results_are_not_its_operands() {
    let text = text(
        "ubind @poly as u { let mut x = u.get_block(1, 2); let y = x; \
         if x == @duo then { x = u.get_block(3, 4); } print(x); print(y); }",
    );
    assert!(!some_like(&text, "set _v# _v#"), "{text}");
    // Nor does its line keep the result from starting at null.
    assert_eq!(
        text.lines().filter(|x| like(x, "set * null")).count(),
        2,
        "{text}"
    );
}

#[test]
fn an_unchanging_built_in_is_an_operand() {
    let source = "ubind @poly as u { u.move(@thisx, @time); }";
    assert_eq!(
        text(source).lines().last(),
        Some("ucontrol move @thisx @time")
    );
    for name in [
        "mapw",
        "maph",
        "blockCount",
        "unitCount",
        "itemCount",
        "liquidCount",
    ] {
        let text = text(&format!(
            "ubind @poly as u {{ wait(1); u.move(@{name}, @{name}); }}"
        ));
        let expected = format!("ucontrol move @{name} @{name}");
        assert_eq!(text.lines().last(), Some(expected.as_str()));
    }
}

#[test]
fn a_wave_built_in_is_read_each_time() {
    for name in ["@waveNumber", "@waveTime"] {
        let text = text(&format!("let a = {name}; wait(1); print({name} - a);"));
        assert_eq!(text.lines().filter(|x| x.contains(name)).count(), 2);
    }
}

/// Java floats widened to doubles, so not Rust's constants. A pattern is the same
/// number.
#[test]
fn math_constants_are_the_games_floats() {
    for (name, number) in [
        ("@pi", "3.1415927410125732"),
        ("@e", "2.7182817459106445"),
        ("@degToRad", "0.01745329238474369"),
        ("@radToDeg", "57.2957763671875"),
    ] {
        assert_eq!(
            text(&format!("print({name});")).trim_end(),
            format!("print {number}")
        );
    }
    let matched = text("print(match @tick { @pi => { 1 } _ => { 2 } });");
    assert!(matched.contains("3.1415927410125732"), "{matched}");
}
