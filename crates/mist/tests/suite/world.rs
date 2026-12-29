//! Mindustry operations, links and the world model (MINDUSTRY.md).

use mist::analysis::names::name_values;
use mist::codegen::Output;
use mist::intern::Name;
use mist::ir::*;
use mist::semantics::catalog::FIXED;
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
    if u.sensor(@totalItems) == 0 {
        // Empty: fetch a load from the core.
        if go_to(u, core.x, core.y) {
            u.take_item(u.get_building(core.x, core.y), @copper, 20);
        }
    } else {
        // Loaded: drop it in the container.
        if go_to(u, box.sensor(@x), box.sensor(@y)) {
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
        if n <= 0 { return 0; }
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
    while x < 3 {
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
        if b.within(0, 0, 5) { b.drop_item(get_link(0), 10); }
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
    if core.sensor(@enabled) { print("on"); }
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
    for i in 0..4 { cell.write(i, i * i); }
    let total = cell.read(1) + cell.read(3);
    print(total);
    other.write_var("speed", total);
    print(other.read_var("speed"));
    "#,
    // Everything content and buildings are set to, hold and are made of.
    r#"
    link sorter = sorter1;
    link display = display1;
    sorter.configure(@lead);
    sorter.configure(null);
    sorter.set_color(pack_color(rand(1), 0, 1, 1));
    let mut kind: Item;
    print(kind == null, sorter.sensor(kind));
    kind = lookup_item(3);
    print(sorter.sensor(kind), kind.sensor(@id), kind.sensor(@name), sorter.config_item() == kind);
    let id = rand(9);
    print(lookup_liquid(id), lookup_block(id), lookup_unit(id), lookup_team(id), lookup_item(99));
    print(@mono.sensor(@flying), @router.sensor(@copper), @router.sensor(@id), @crux.sensor(@id));
    let c = unpack_color(pack_color(rand(1), rand(2), rand(0), 1));
    print(c.r, c.g, c.b, c.a);
    for i in 0..3 { print("a", i, "b"); print_char(65 + i); draw_print(i, 0, TextAlign::Left); }
    print_char(@copper);
    draw_translate(1, 2); draw_rotate(45); draw_image(0, 0, display, 8, 0); draw_reset();
    display.draw_flush();
    "#,
    // Units: building, payloads and what they do.
    "
    ubind @mega as u {
        if u.sensor(@building) == null { u.build_with(1, 2, @sorter, 0, @lead); }
        u.deconstruct(3, 4);
        u.clear_item();
        if u.payload_unit() == @dagger { u.enter_payload(); } else { u.auto_pathfind(); }
        print(u.get_floor(1, 2), u.sensor(@controller), u.sensor(@velocityX), u.locate_spawn().x);
    }
    if rand(3) > 1 { stop(); }
    print(1);
    ",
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
            if n > 0 { return; }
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
    while k < 3 {
        k += 1;
        ubind @poly as u release {
            for i in 0..2 { if i == 1 { break; } u.set_flag(i); }
            if k == 2 { continue; }
            if k == 3 { break; }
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

/// Much of what a world processor can do, together.
const WORLD_PROCESSOR: &str = r#"processors { main: world }
    expose job: number;
    func spawned(team: Team, x: number) -> number {
        let mut n = 0;
        for i in 0..count_units(team) {
            let u = fetch_unit(team, i);
            u.set_prop(@health, u.sensor(@health) + x);
            u.set_prop(@team, @crux);
            u.set_prop(@copper, 5);
            apply_status(u, @status-boss, x);
            n += 1;
        }
        n
    }
    print(spawned(@sharded, 3), spawned(null, 4));
    let team = lookup_team(rand(3));
    print(count_units_of(team, @dagger), fetch_core(team, 0), fetch_core(team, 9) == null, fetch_unit(null, 0) == null);
    let made = spawn_unit(@dagger, 1, 2, 90, team, true);
    if made != null { clear_status(made, @status-wet); }
    for i in 0..find_units(null, 5, 6, 7) { print(found_unit(i)); }
    for i in 0..find_buildings(@crux, 5, 6, 7) { found_building(i).set_prop(@totalPower, i); }
    print("a", 1, "b"); print_locale("intro"); print("c", rand(3), "d");
    let mut wait_for: number = 3;
    let shown = try_show_message(MessageKind::Announce, wait_for);
    print("x", rand(3), "y"); show_message(MessageKind::Toast, wait_for);
    if !shown { print("busy"); }
    if !get_flag("started") { set_flag("started", true); }
    print(get_flag("started"), get_flag("other"));
    let mut sound = @sfx-shoot; if rand(2) > 5 { sound = @sfx-door; }
    play_sound_at(sound, 1, 2, 3, 4);
    let mut weather = @rain; if weather_active(weather) { set_weather(weather, false); }
    job = rand(9); sync(job); job += 1; sync(job);
    if get_block(1, 2) != @air { set_block(1, 2, @router, team, 0); }
    if @server or @clientMobile { print(@clientName, @clientUnit.sensor(@health), @clientTeam); }
    print("p"); set_marker_text(3); print("q");
    if cutscene_active() and hud_shown() { end_cutscene(); }
    "#;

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
    let all: Vec<&str> = WORLD
        .iter()
        .chain(&exits)
        .copied()
        .chain([WORLD_PROCESSOR])
        .collect();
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

// Facts of a building (OPTIMIZE.md O25).

/// How many lines of the program sense `property`.
fn senses(source: &str, property: &str) -> usize {
    let program = plain(source);
    let text = generate(&program, DRAFT).text;
    let ends = format!(" @{property}");
    let lines = text.lines().filter(|line| line.starts_with("sensor "));
    lines.filter(|line| line.ends_with(&ends)).count()
}

/// Senses `property` of a vault, does `between`, and senses it again.
fn sensed_twice(property: &str, between: &str) -> String {
    format!(
        "link box = vault1;
        func deep(n: number) -> number {{ if n <= 0 {{ return 0; }} deep(n - 1) + n }}
        ubind @mega as u {{
            print(box.sensor(@{property}), \"a\");
            {between}
            print(box.sensor(@{property}), \"b\");
        }}"
    )
}

#[test]
fn a_fact_of_a_building_is_sensed_once() {
    for property in FIXED {
        assert_eq!(
            senses(&sensed_twice(property, ""), property),
            1,
            "{property}"
        );
    }
    for between in [
        "box.set_enabled(false);",
        "u.approach(1, 2, 3); u.drop_item(box, 5);",
        "if rand(2) > 1 { u.move(1, 2); } else { print(\"c\"); }",
    ] {
        assert_eq!(senses(&sensed_twice("x", between), "x"), 1, "{between}");
    }
    // Each building has its own.
    let two = "print(get_link(0).sensor(@x), \" \", get_link(1).sensor(@x));";
    assert_eq!(senses(two, "x"), 2);
}

/// What changes is sensed each time it is written, and so is a core's
/// `@itemCapacity`, which grows with the containers next to it.
#[test]
fn what_changes_is_sensed_every_time() {
    for property in ["health", "itemCapacity", "totalItems", "copper", "enabled"] {
        assert_eq!(
            senses(&sensed_twice(property, ""), property),
            2,
            "{property}"
        );
    }
    // Not a unit's: it moves.
    let unit = "ubind @mono as u { print(u.sensor(@x), \" \", u.sensor(@x)); }";
    assert_eq!(senses(unit, "x"), 2);
}

/// A unit may carry a building off, so where it is holds for a moment only.
#[test]
fn a_building_may_be_elsewhere_later() {
    for between in [
        "wait(1);",
        "for i in 0..@links { print(i); }",
        "print(deep(@links));",
        "u.take_building();",
        "u.drop_payload();",
        "if rand(2) > 1 { wait(1); }",
    ] {
        assert_eq!(senses(&sensed_twice("x", between), "x"), 2, "{between}");
    }
    // Sensed on one way only.
    let one_way = "link box = vault1;
        if rand(2) > 1 { print(box.sensor(@x)); }
        print(\" \", box.sensor(@x));";
    assert_eq!(senses(one_way, "x"), 2);
    // A loop senses it on every lap.
    let laps = "link box = vault1; let x = box.sensor(@x);
        for i in 0..@links { print(box.sensor(@x) - x); wait(1); }";
    assert_eq!(senses(laps, "x"), 2);
    let message = "processors { main: world }
        link box = vault1;
        print(box.sensor(@x)); show_message(MessageKind::Toast, 3); print(box.sensor(@x));";
    assert_eq!(senses(message, "x"), 2);
}

// The variable of the bound unit (MINDUSTRY.md W5).

/// How many lines copy the bound unit.
fn unit_copies(source: &str) -> usize {
    let text = text(source);
    text.lines()
        .filter(|line| line.starts_with("set ") && line.ends_with(" @unit"))
        .count()
}

/// The unit is `@unit` after an `if`, in a loop and after it, as long as nothing
/// else was bound on the way.
#[test]
fn a_bound_unit_is_read_as_the_built_in() {
    for body in [
        "if rand(2) > 1 { u.stop(); } else { u.boost(true); }",
        "for i in 0..@links { u.set_flag(i + u.sensor(@health)); }",
        "let mut n = 0; while u.sensor(@health) > n { n += 1; }",
        "if u.sensor(@health) > 5 { for i in 0..@links { print(i); } }",
    ] {
        let source = format!("ubind @poly as u {{ {body} print(u, u.sensor(@health)); }}");
        assert_eq!(unit_copies(&source), 0, "{}", text(&source));
        ran_right(&plain(&source));
    }
}

/// Where one way binds another unit or lets this one go, its variable is read.
#[test]
fn a_unit_let_go_on_one_way_keeps_its_variable() {
    let other = r#"func other() { ubind @mono as m { m.stop(); } }
        let mut first: Unit = null;
        ubind @poly as u { first = u; }
        if rand(2) >= 0 { other(); }
        print(first);"#;
    let ran = ran_right(&plain(other));
    assert_eq!(ran.outcome.printed, ["<poly>"]);
    let released = "let mut last: Unit = null;
        for i in 0..2 {
            print(last, \" \");
            ubind @poly as u release { last = u; }
        }
        print(last);";
    let printed = ran_right(&plain(released)).outcome.printed.concat();
    assert_eq!(printed, "null <poly> <poly>");
}

/// Once nothing reads the unit, another value may take its variable, and is read
/// from there.
#[test]
fn a_value_in_the_variable_of_a_unit_is_not_the_unit() {
    for (value, printed) in [("rand(9)", "<poly> 4.5 5.5 4.5"), ("@time", "<poly> 1 2 1")] {
        let source = format!(
            "ubind @poly as u {{
                print(u, \" \");
                let t = {value};
                print(t, \" \", t + 1, \" \", t);
            }}"
        );
        let ran = ran_right(&plain(&source));
        assert_eq!(ran.outcome.printed.concat(), printed, "{value}");
    }
}

/// The game reads the numbers of these as 0 where they are `null`, so `+ 0` tells
/// nothing (OPTIMIZE.md O4). `print` shows it.
#[test]
fn adding_nothing_to_a_number_the_game_reads_goes() {
    let sum = |use_: &str| {
        let source = format!(
            "link box = vault1;
            ubind @poly as u {{ let x = box.sensor(@health) + 0; {use_} }}"
        );
        ran_right(&plain(&source));
        text(&source)
            .lines()
            .filter(|x| x.starts_with("op add"))
            .count()
    };
    for use_ in [
        "u.move(x, 1);",
        "u.approach(1, x, 2);",
        "u.aim(x, x, true);",
        "box.aim(x, 2, true);",
        "if u.within(x, 1, 2) { u.mine(x, 1); }",
    ] {
        assert_eq!(sum(use_), 0, "{use_}");
    }
    for use_ in [
        "print(x);",
        "u.move(x, 1); print(x);",
        "box.write_var(\"a\", x);",
    ] {
        assert_eq!(sum(use_), 1, "{use_}");
    }
    // Of no building, it is null, which is logged as the 0 that the game reads.
    let nowhere = "ubind @poly as u { u.move(get_link(99).sensor(@x) + 0, 1); }";
    let log = ran_right(&plain(nowhere)).outcome.log;
    assert_eq!(log, ["ucontrol move <poly> 0 1"]);
}

/// What only a world processor can do (W10), in the order of the fields that
/// `LStatements` reads.
#[test]
fn world_operations_are_the_instructions_they_name() {
    let cases = [
        ("print(get_ore(1, 2));", "getblock ore _v# 1 2"),
        ("print(get_building(1, 2));", "getblock building _v# 1 2"),
        (
            "set_block(1, 2, @router, @crux, 3);",
            "setblock block @router 1 2 @crux 3",
        ),
        ("set_floor(1, 2, @router);", "setblock floor @router 1 2"),
        (
            "print(spawn_unit(@dagger, 1, 2, 90, @crux, true));",
            "spawn @dagger 1 2 90 @crux _v# 1",
        ),
        (
            "spawn_bullet(@duo, @graphite, 1, 2, 3, @crux, null, -1, 4, 5, 6, 7);",
            "bullet null @duo @graphite 1 2 3 @crux null -1 4 5 6 7",
        ),
        (
            "apply_status(@unit, @status-wet, 5);",
            "status false @status-wet @unit 5",
        ),
        (
            "clear_status(@unit, @status-wet);",
            "status true @status-wet @unit",
        ),
        ("print(weather_active(@rain));", "weathersense _v# @rain"),
        ("set_weather(@rain, false);", "weatherset @rain 0"),
        ("spawn_wave(1, 2);", "spawnwave 1 2 false"),
        (
            "set_rule(WorldRule::WaveSpacing, 30);",
            "setrule waveSpacing 30",
        ),
        (
            "switch_rule(WorldSwitch::CanGameOver, false);",
            "setrule canGameOver 0",
        ),
        (
            "set_team_rule(TeamRule::UnitDamage, @crux, 2);",
            "setrule unitDamage 2 @crux",
        ),
        ("set_map_area(1, 2, 3, 4);", "setrule mapArea 0 1 2 3 4"),
        ("ban(@router);", "setrule ban @router"),
        (
            "show_message(MessageKind::Toast, 3);",
            "message toast 3 @wait",
        ),
        (
            "print(try_show_message(MessageKind::Notify, 3));",
            "message notify 3 _v#",
        ),
        (r#"print_locale("intro");"#, r#"localeprint "intro""#),
        ("pan_camera(1, 2, 3);", "cutscene pan 1 2 3"),
        ("print(hud_shown());", "cutscene getHud _v#"),
        (
            "show_effect(EffectKind::SmokeSquareBig, 1, 2, 3, 4);",
            "effect smokeSquareBig 1 2 3 4",
        ),
        (
            "show_block_fall(1, 2, @router);",
            "effect blockFall 1 2 0 0 @router",
        ),
        (
            "explode(@crux, 1, 2, 3, 4, true, false, true, false);",
            "explosion @crux 1 2 3 4 1 0 1 0",
        ),
        ("set_rate(500);", "setrate 500"),
        ("print(fetch_unit(@crux, 1));", "fetch unit _v# @crux 1"),
        (
            "print(fetch_unit_of(@crux, @dagger, 1));",
            "fetch unit _v# @crux 1 @dagger",
        ),
        (
            "print(count_buildings_of(@crux, @router));",
            "fetch buildCount _v# @crux 0 @router",
        ),
        (
            "print(find_units(null, 1, 2, 3));",
            "query circle unit null 1 2 3",
        ),
        (
            "print(find_buildings_in(@crux, 1, 2, 3, 4));",
            "query rect building @crux 1 2 3 4",
        ),
        ("print(found_unit(1));", "read _v# @queries 1"),
        (r#"print(get_flag("a"));"#, r#"getflag _v# "a""#),
        (r#"set_flag("a", true);"#, r#"setflag "a" 1"#),
        ("@this.set_prop(@health, 5);", "setprop @health @this 5"),
        (
            "@unit.set_prop(@payloadType, null);",
            "setprop @payloadType @unit null",
        ),
        ("@this.set_prop(@copper, 5);", "setprop @copper @this 5"),
        (
            "play_sound(@sfx-shoot, 1, 2, 3);",
            "playsound false @sfx-shoot 1 2 3",
        ),
        (
            "play_sound_at(@sfx-shoot, 1, 2, 3, 4);",
            "playsound true @sfx-shoot 3 4 0 1 2",
        ),
        (r#"play_music("game1");"#, r#"playmusic "game1" true"#),
        ("expose job: number; job = 3; sync(job);", "sync job"),
        (
            r#"send_to_clients("a", @copper, true);"#,
            r#"clientdata "a" @copper 1"#,
        ),
        (
            "make_marker(MarkerKind::ShapeText, 7, 1, 2);",
            "makemarker shapeText 7 1 2 true",
        ),
        ("set_marker_text(7);", "setmarker flushText 7 false"),
        (
            "set_marker_text_align(7, TextAlign::TopLeft);",
            "setmarker textAlign 7 @topLeft",
        ),
        (
            "set_marker_texture(7, @router);",
            "setmarker texture 7 false @router",
        ),
        ("set_quad_position(7, 1, 2, 3);", "setmarker posi 7 1 2 3"),
    ];
    for (source, line) in cases {
        let text = text(&format!("processors {{ main: world }} {source}"));
        assert!(some_like(&text, line), "no '{line}' in\n{text}");
    }
}

/// A constant team is never null, so a result needs no value of its own first.
#[test]
fn a_known_team_saves_the_initial_value() {
    let known = text("processors { main: world } print(fetch_core(@crux, 0));");
    assert!(!known.contains("set "), "{known}");
    let read = text("processors { main: world } print(fetch_core(lookup_team(@tick), 0));");
    assert!(some_like(&read, "set _v# null"), "{read}");
}

#[test]
fn what_a_world_processor_reads_is_printed() {
    let source = r#"processors { main: world }
        expose job: number;
        print(count_cores(@crux), fetch_core(@crux, 1), fetch_core(@crux, 2), fetch_core(null, 1), count_units(null));
        print(get_flag("a")); set_flag("a", true); print(get_flag("a")); set_flag("a", false); print(get_flag("a"));
        print(find_units(@crux, 1, 2, 3), found_unit(0), found_unit(5));
        print(try_show_message(MessageKind::Toast, 1), weather_active(@fog));
        job = 7; sync(job);"#;
    let outcome = ran_right(&plain(source)).outcome;
    let printed = [
        "2",
        "<core @crux 1>",
        "null",
        "null",
        "0",
        "0",
        "1",
        "0",
        "2",
        "<unit 0>",
        "null",
        "1",
        "1",
    ];
    assert_eq!(outcome.printed, printed);
    let log = [
        "setflag a 1",
        "setflag a 0",
        "query circle unit @crux 1 2 3",
        "message toast 1",
        "sync 7",
    ];
    assert_eq!(outcome.log, log);
}

/// The MLOG of an operation, as the game reads it: the interpreter and the
/// emulator share the table it comes from.
#[test]
fn operations_are_the_instructions_they_name() {
    let unit = |body: &str| format!("ubind @mega as u {{ {body} }}");
    let link = |body: &str| format!("link b = sorter1; {body}");
    let cases = [
        (
            link("b.configure(@water);"),
            "control config sorter1 @water",
        ),
        (link("b.configure(null);"), "control config sorter1 null"),
        (link("b.set_color(7);"), "control color sorter1 7"),
        (
            link("print(b.config_block());"),
            "sensor _v# sorter1 @config",
        ),
        (
            link("print(b.ammo_item());"),
            "sensor _v# sorter1 @currentAmmoType",
        ),
        (
            link("print(b.payload_unit());"),
            "sensor _v# sorter1 @payloadType",
        ),
        (
            link("print(b.sensor(lookup_item(@tick)));"),
            "sensor _v# sorter1 _v#",
        ),
        (
            "print(@router.sensor(@copper));".to_owned(),
            "sensor _v# @router @copper",
        ),
        (
            "print(@mono.sensor(@speed));".to_owned(),
            "sensor _v# @mono @speed",
        ),
        (
            unit("u.locate_building(BlockGroup::Drill, false);"),
            "ulocate building drill 0 @copper _v# _v# _v# _v#",
        ),
        (
            unit("u.locate_building(BlockGroup::Shield, true);"),
            "ulocate building shield 1 @copper _v# _v# _v# _v#",
        ),
        (
            "processors { main: world } make_marker(MarkerKind::Light, 7, 1, 2);".to_owned(),
            "makemarker light 7 1 2 true",
        ),
        (
            link("print(b.sensor(@bulletTime), b.sensor(@bulletLifetime));"),
            "sensor _v# sorter1 @bulletLifetime",
        ),
        (
            unit("print(u.sensor(@pingText));"),
            "sensor _v# @unit @pingText",
        ),
        (
            "processors { main: world } print(@unit.sensor(@cameraX), @unit.sensor(@cameraHeight));"
                .to_owned(),
            "sensor _v# @unit @cameraHeight",
        ),
        (unit("u.auto_pathfind();"), "ucontrol autoPathfind"),
        (unit("u.clear_item();"), "ucontrol itemDrop @air 0"),
        (unit("u.enter_payload();"), "ucontrol payEnter"),
        (unit("u.deconstruct(1, 2);"), "ucontrol deconstruct 1 2"),
        (
            unit("u.build_with(1, 2, @sorter, 0, @lead);"),
            "ucontrol build 1 2 @sorter 0 @lead",
        ),
        (
            unit("print(u.get_floor(1, 2));"),
            "ucontrol getBlock 1 2 _v# _v# _v#",
        ),
        (
            unit("print(u.locate_spawn().x);"),
            "ulocate spawn core true @copper _v# _v# _v# _v#",
        ),
        ("draw_color_packed(7);".to_owned(), "draw col 7"),
        (
            "draw_image(1, 2, @copper, 8, 90);".to_owned(),
            "draw image 1 2 @copper 8 90",
        ),
        (
            "draw_poly_outline(1, 2, 6, 8, 90);".to_owned(),
            "draw linePoly 1 2 6 8 90",
        ),
        (
            "draw_print(1, 2, TextAlign::TopLeft);".to_owned(),
            "draw print 1 2 @topLeft",
        ),
        ("draw_translate(1, 2);".to_owned(), "draw translate 1 2"),
        ("draw_scale(1, 2);".to_owned(), "draw scale 1 2"),
        // The game takes the angle from the third operand.
        ("draw_rotate(45);".to_owned(), "draw rotate 0 0 45"),
        ("draw_reset();".to_owned(), "draw reset"),
        ("print_char(@copper);".to_owned(), "printchar @copper"),
        (
            "print(lookup_team(@tick));".to_owned(),
            "lookup team _v# @tick",
        ),
        (
            "print(pack_color(@tick, 0, 1, 1));".to_owned(),
            "packcolor _v# @tick 0 1 1",
        ),
        (
            "let c = unpack_color(@tick); print(c.r, c.g, c.b, c.a);".to_owned(),
            "unpackcolor _v# _v# _v# _v# _v#",
        ),
        (
            "print(mod_floor(@tick, 4));".to_owned(),
            "op emod _v# @tick 4",
        ),
        (
            "print(angle_diff(@tick, 4));".to_owned(),
            "op angleDiff _v# @tick 4",
        ),
        (
            "print(log_base(@tick, 4));".to_owned(),
            "op logn _v# @tick 4",
        ),
        ("print(noise(@tick, 4));".to_owned(), "op noise _v# @tick 4"),
        ("print(sign(@tick - 5));".to_owned(), "op sign _v# _v#"),
    ];
    for (source, line) in cases {
        let text = text(&source);
        assert!(some_like(&text, line), "no '{line}' in\n{text}");
    }
}

/// A constant color is a literal, which costs no instruction.
#[test]
fn a_constant_color_is_a_literal() {
    let source = "const RED = pack_color(1, 0, 0, 1); draw_color_packed(RED); \
         draw_color_packed(pack_color(0, 0.5, 2, 0));";
    assert_eq!(
        text(source).lines().collect::<Vec<_>>(),
        ["draw col %ff0000ff", "draw col %007fff00"]
    );
}

/// `draw print` empties the text buffer, so what is printed before it doesn't
/// count towards what is printed after.
#[test]
fn drawn_text_is_gone() {
    let print = format!("print(\"{}\");", "x".repeat(300));
    let warnings = |source: &str| {
        mist::compile(source, &mist::Options::default())
            .unwrap()
            .warnings
    };
    let drawn = format!("{print} draw_print(1, 1, TextAlign::Left); {print}");
    assert_eq!(warnings(&drawn), [""; 0]);
    assert_eq!(warnings(&format!("{print} {print}")).len(), 1);
}

#[test]
fn stop_ends_the_program_for_good() {
    let source = "func f(x: number) -> number { if x > 2 { print(\"no\"); stop() } x * 2 } \
         let n = @tick; print(f(n)); print(f(n + 2)); print(\"never\");";
    let ran = ran_right(&plain(source));
    assert_eq!(ran.outcome.printed.concat(), "2no");
    assert_eq!(ran.outcome.ending, mist_vm::Ending::Stop);
}

// Links.

#[test]
fn a_link_is_its_blocks_name() {
    let text = text("link msg = message1; print(1); msg.print_flush();");
    assert!(text.starts_with("print 1\nprintflush message1"), "{text}");
}

#[test]
fn a_link_has_no_variable_and_is_not_saved() {
    // Two calls, as one would be two loops without a stack (CALLS.md C11).
    let two = "if n == 2 { count(n - 1) } else { count(n - 1) + 1 }";
    let program = plain(&COUNT.replace("count(n - 1)", two));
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
    let recursive = "link b = bank1; func f(n: number) -> number { if n <= 0 { return 0; } \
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
        (
            "link c = core1; c.sensor(5);",
            "'sensor' takes a property, such as @health, or content, such as @copper, not a number",
        ),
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
            if c.found { u.move(c.x, c.y); }
            if s.found and d.found and u == u and r != r { u.move(s.x, d.y); }
            let b: Building = u.get_building(1, 2);
            if u.get_block(1, 2) == @conveyor { u.build(1, 2, @titanium-conveyor, 0); }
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
            "a Unit has no method 'target'; it is now 'aim'",
        ),
        (
            "@unit.pay_take(true);",
            "a Unit has no method 'pay_take'; it is now 'take_unit' or 'take_building'",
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
            "let mut i = 0; while i < 9 { draw_rect(i, i, 1, 1); i += 1; }",
            "func dot(i: number) { draw_rect(i, i, 1, 1); } \
             let mut i = 0; while i < 9 { dot(i); i += 1; }",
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
         let mut i = 0; while i < 9 { draw_rect(i, i, 1, 1); show(); i += 1; }";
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
    let branched = text("link b = door1; if b.sensor(@enabled) { print(1); }");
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
    let lines = text_of("ubind @poly as u { if u.within(1, 2, 3) { print(1); } }");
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
         if c.found { u.move(c.x, c.y); } }",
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
         if core.found { u.take_item(core.building, @copper, 5); } \
         let hurt = u.locate_damaged(); \
         if hurt.building != null { print(hurt.building.sensor(@health)); } \
         let ore = u.locate_ore(@copper); \
         if ore.building == null { print(\"free\"); } }",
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
         if not s.found { s = u.locate_building(BlockGroup::Turret, false); } \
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
        "link c = core1; let mut best = 0; for i in 0..@links { \
         let v = get_link(i).sensor(@copper); if v > best { best = v; } } print(best);",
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
         if x == @duo { x = u.get_block(3, 4); } print(x); print(y); }",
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

/// Only a world processor senses where a player looks (W10). `command-center`
/// is a block of the content table with no built-in of its own.
#[test]
fn what_the_game_lacks_is_rejected() {
    assert_errors(&[
        (
            "print(@unit.sensor(@cameraX));",
            "only a world processor has '@cameraX'",
        ),
        (
            "print(@unit.sensor(@cameraY), 0);",
            "only a world processor has '@cameraY'",
        ),
        (
            "print(@unit.sensor(@cameraWidth));",
            "only a world processor has '@cameraWidth'",
        ),
        (
            "print(@unit.sensor(@cameraHeight));",
            "only a world processor has '@cameraHeight'",
        ),
        (
            "print(@command-center);",
            "unknown constant '@command-center'",
        ),
    ]);
}

/// `lookup` still finds a retired block, but the compiler may not write it as a
/// constant: the game would read `null`.
#[test]
fn a_retired_block_is_never_a_constant() {
    let place = mist::content::CONTENT[&Name::new("block")]
        .iter()
        .position(|name| *name == "command-center")
        .expect("in the table");
    let sources = [
        format!("print(lookup_block({place}));"),
        format!(
            "for i in {place}..{} {{ print(lookup_block(i)); }}",
            place + 1
        ),
        format!("print(lookup_block({place}) == null);"),
    ];
    for source in sources {
        let text = text(&source);
        assert!(!text.contains("@command-center"), "{source}\n{text}");
    }
}
