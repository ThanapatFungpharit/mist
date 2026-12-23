"""Mindustry operations, links and the world model (MINDUSTRY.md)."""

import re
from pathlib import Path

import pytest
from test_codegen import (
    SETUPS,
    emulated,
    generate,
    planned,
    reference,
    restarts,
    same,
)

from mist.ir import lower_source
from mist.ir.interp import run
from mist.ir.nodes import Mindustry, Save
from mist.semantics.checker import check_source
from mist.semantics.mindustry import (
    _RENAMED,
    BUILTIN_ENUMS,
    MATH_FUNCTIONS,
    OPERATIONS,
)
from mist.semantics.types import BUILDING
from mist.storage import Options
from mist.storage.names import name_values
from mist.storage.select import StorageError
from mist.syntax import parse
from mist.syntax.ast import Link
from mist.syntax.tokens import MistSyntaxError

HAUL = """// A mono carries copper from the core to a linked container.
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
"""

WORLD = [
    HAUL,
    # Links in functions and the entry point; printflush.
    """
    link msg = message1;
    func report(n: number) { print(n); msg.print_flush(); }
    report(1); report(2);
    """,
    # Sensing: numbers, bools and other types.
    """
    link core = core1;
    print(core.sensor(@copper));
    print(core.sensor(@health));
    if core.sensor(@enabled) then { print("on"); }
    print(core.sensor(@team));
    print(core.sensor(@firstItem));
    print(core.sensor(@name));
    """,
    # Unit control in blocks, and a function that binds its own unit.
    """
    func other() { ubind @mono as m { m.move(0, 0); } }
    ubind @poly as u {
        u.move(10, 20);
        u.boost(true);
        u.approach(1, 2, 3);
        u.set_flag(u.sensor(@x) + 1);
    }
    other();
    ubind @poly as u release { u.stop(); }
    """,
    # Two units in turn; an else for no unit.
    """
    ubind @poly as a { a.move(1, 1); }
    ubind @mono as b {
        b.move(2, 2);
        if b.within(0, 0, 5) then { b.drop_item(get_link(0), 10); }
    } else {
        print("no mono");
    }
    """,
    # Radar and locate; binding a unit value.
    """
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
    """,
    # Memory through a link; another processor's variables.
    """
    link cell = cell2;
    link other = processor1;
    for i in 0..4 do { cell.write(i, i * i); }
    let total = cell.read(1) + cell.read(3);
    print(total);
    other.write_var("speed", total);
    print(other.read_var("speed"));
    """,
    # Drawing and waiting in a loop.
    """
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
    """,
    # Links live across a recursive call, which never saves them.
    """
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
    """,
    # Buildings: control.
    """
    link door = door1;
    link sorter = sorter1;
    door.set_enabled(false);
    sorter.configure(@lead);
    let gun = get_link(2);
    gun.aim(10, 20, true);
    """,
    # A function that controls the unit it is given, called in a block.
    """
    func patrol(u: Unit, x: number) {
        u.move(x, 0);
        u.boost(x > 5);
        u.set_flag(x);
        print(x);
        u.approach(x, x, 1);
    }
    ubind @poly as p { patrol(p, 1); patrol(p, 7); patrol(p, 3); } else { print("none"); }
    """,
]


@pytest.mark.parametrize("setup", range(len(SETUPS)))
@pytest.mark.parametrize("source", WORLD)
def test_world_programs_behave_as_planned(source: str, setup: int) -> None:
    options, stack = SETUPS[setup]
    program = planned(source, options, stack)
    output = generate(program)
    got, ref = emulated(program, output.text), reference(program)
    assert same(got, ref)


@pytest.mark.parametrize("source", WORLD)
def test_the_interpreter_logs_the_same_before_and_after_planning(source: str) -> None:
    assert run(lower_source(source)).log == reference(planned(source)).log


def test_a_world_log_shows_each_change_with_its_unit() -> None:
    program = planned(WORLD[3])
    assert reference(program).log == [
        "ucontrol move <poly> 10 20",
        "ucontrol boost <poly> 1",
        "ucontrol approach <poly> 1 2 3",
        "ucontrol flag <poly> 2",
        "ucontrol move <mono> 0 0",
        "ucontrol stop <poly>",
        "ucontrol unbind <poly>",
    ]


def test_the_comparison_sees_a_missing_bind() -> None:
    program = planned(WORLD[4])
    text = generate(program).text
    assert "ubind @mono" in text
    broken = "\n".join(x for x in text.splitlines() if x != "ubind @mono")
    assert not same(emulated(program, broken), reference(program))


def mlog(source: str) -> list[str]:
    return generate(planned(source)).text.splitlines()


def test_a_block_binds_once_and_checks_for_a_unit() -> None:
    lines = mlog("ubind @poly as u { u.move(1, 2); u.boost(true); u.stop(); }")
    # Every method acts on @unit: no copy and no second bind (MINDUSTRY.md W5).
    assert lines == [
        "ubind @poly",
        "jump 0 equal @unit null",
        "ucontrol move 1 2",
        "ucontrol boost 1",
        "ucontrol stop",
    ]


def test_methods_never_bind() -> None:
    # A block binds once, whatever runs inside it, calls to functions
    # that control the unit included.
    for source in (HAUL, WORLD[3], WORLD[10]):
        program = planned(source)
        lines = generate(program).text.splitlines()
        blocks = source.count("ubind ")
        assert sum(x.startswith("ubind") for x in lines) == blocks


def test_no_unit_runs_the_else() -> None:
    from mist.codegen.emulate import Emulator

    program = planned(WORLD[10])
    emulator = Emulator(generate(program).text, restarts_at_zero=restarts(program))
    emulator.world.units_exist = False
    outcome = emulator.run()
    assert outcome.printed == ["none"]
    assert outcome.log == []


def test_release_unbinds_at_the_end() -> None:
    lines = mlog("ubind @poly as u release { u.move(1, 2); }")
    assert lines[-1] == "ucontrol unbind"


def test_a_link_is_its_blocks_name() -> None:
    lines = mlog("link msg = message1; print(1); msg.print_flush();")
    assert lines[:2] == ["print 1", "printflush message1"]


def test_a_link_is_not_saved_around_a_recursive_call() -> None:
    program = planned(WORLD[8])
    saves = [
        i
        for f in program.functions.values()
        for b in f.blocks
        for i in b.instrs
        if isinstance(i, Save)
    ]
    assert saves
    assert all(v.type != BUILDING for s in saves for v in s.values)


def test_a_bool_sensor_is_normalized() -> None:
    lines = mlog("link b = door1; if b.sensor(@enabled) then { print(1); }")
    assert lines[0] == "sensor _v0 door1 @enabled"
    # Only branched on: the jump tests the sensed number itself.
    assert re.fullmatch(r"jump \d+ equal _v0 0", lines[1])
    lines = mlog("link b = door1; let e = b.sensor(@enabled); print(e);")
    assert lines[1] == "op notEqual _v0 _v0 0"


def test_ubind_is_a_block_not_a_function() -> None:
    with pytest.raises(MistSyntaxError, match="expected 'as'"):
        parse("let u = ubind(@poly);")


def test_link_syntax() -> None:
    program = parse("link msg = message1;")
    assert program.body[0] == Link(
        name="msg", block="message1", span=program.body[0].span
    )
    with pytest.raises(MistSyntaxError, match="linked block"):
        parse("link msg = message;")


ERRORS = [
    ("link a = message1; link a = message2;", "already declared"),
    ("link a = message1; link b = message1;", "already linked"),
    ("link a = message1; a = get_link(0);", "immutable"),
    ("let x = @health;", "property"),
    ("link c = core1; c.sensor(5);", "property constant"),
    ("link c = core1; c.fly();", "no method 'fly'"),
    ("link c = core1; c.read();", "takes 1 argument"),
    ("enum Pick { A }", "built-in enum"),
    (
        (
            "link t = ripple1; let k = UnitFilter::Enemy; "
            "t.radar(k, UnitFilter::Any, UnitFilter::Any, Pick::Nearest);"
        ),
        "constant UnitFilter",
    ),
    ("ubind @poly as u { u.move(true, 1); }", "expected a number"),
    # Unit binding (MINDUSTRY.md W5).
    ("ubind @poly as u { u.stop(); } u.stop();", "'u' is out of scope"),
    ("ubind @poly as u { ubind @mono as m { m.stop(); } }", "can't be nested"),
    (
        "func f() { ubind @mono as m { m.stop(); } } ubind @poly as u { f(); }",
        "'f' binds a unit, which would replace 'u'",
    ),
    ("ubind @poly as u { let v = u; v.stop(); }", "'stop' controls a unit"),
    ("func g(u: Unit) { u.stop(); } g(@unit);", "'g' controls its unit 'u'"),
    (
        "func g(u: Unit) { u.stop(); ubind @mono as m { m.stop(); } }",
        "can't bind a unit itself",
    ),
    ("ubind 5 as u { }", "'ubind' takes a unit type"),
    ("enum UnitFilter { A }", "built-in enum"),
    ("func wait(s: number) {}", "built-in function"),
]


@pytest.mark.parametrize(("source", "message"), ERRORS)
def test_errors(source: str, message: str) -> None:
    errors = check_source(source).errors
    assert any(message in e.message for e in errors), errors


RENAMED = [
    (
        "link m = message1; m.printflush();",
        "a Building has no method 'printflush'",
        "'print_flush'",
    ),
    ("@unit.target(1, 2, true);", "an Unit has no method 'target'", "'aim'"),
    (
        "@unit.pay_take(true);",
        "an Unit has no method 'pay_take'",
        "'take_unit' or 'take_building'",
    ),
    ("let a = [1, 2]; print(len(a));", "unknown function 'len'", "'hypot'"),
    ("print(idiv(7, 2));", "unknown function 'idiv'", "'div_floor'"),
    ("func f(g: Group) {}", "unknown type 'Group'", "'BlockGroup'"),
    ("let t = Target::Any;", "unknown enum 'Target'", "'UnitFilter'"),
]


@pytest.mark.parametrize(("source", "error", "new"), RENAMED)
def test_an_old_name_gives_the_new_one(source: str, error: str, new: str) -> None:
    """MINDUSTRY.md W8: one error, and nothing cascades from it."""
    messages = [e.message for e in check_source(source).errors]
    assert messages == [f"{error}; it is now {new}"]


def test_old_names_are_free_to_declare() -> None:
    source = "enum Target { A } func len(a: number) -> number { a + 1 } print(len(2));"
    assert run(lower_source(source)).printed == ["3"]


def test_every_new_name_is_an_operation() -> None:
    names = {op.method for op in OPERATIONS.values()}
    names |= {*MATH_FUNCTIONS, *BUILTIN_ENUMS}
    for new in _RENAMED.values():
        assert set(re.findall(r"'(\w+)'", new)) <= names


@pytest.mark.parametrize(
    ("call", "line"),
    [
        ("t.radar({f}, Pick::Nearest)", "radar enemy any any distance ripple1 1 "),
        ("t.radar({f}, Pick::Farthest)", "radar enemy any any distance ripple1 0 "),
        (
            "t.radar({f}, Pick::LowestMaxHealth)",
            "radar enemy any any maxHealth ripple1 0 ",
        ),
        ("u.radar({f}, Pick::HighestArmor)", "uradar enemy any any armor 0 1 "),
        ("u.take_unit()", "ucontrol payTake 1"),
        ("u.take_building()", "ucontrol payTake 0"),
        ("u.aim(1, 2, true)", "ucontrol target 1 2 1"),
        ("t.aim(1, 2, true)", "control shoot ripple1 1 2 1"),
        ("t.set_enabled(false)", "control enabled ripple1 0"),
        ("print(hypot(@links, 4))", "op len "),
        ("print(div_floor(@links, 4))", "op idiv "),
    ],
)
def test_the_instruction_a_name_stands_for(call: str, line: str) -> None:
    """MINDUSTRY.md W4, W8: literal MLOG, since the interpreter and the
    emulator share the table."""
    call = call.replace("{f}", "UnitFilter::Enemy, UnitFilter::Any, UnitFilter::Any")
    if "radar" in call:
        call = f"print({call}.sensor(@x))"
    lines = mlog(f"link t = ripple1; ubind @poly as u {{ {call}; }}")
    assert any(x.startswith(line) for x in lines), lines


def test_links_are_visible_in_functions() -> None:
    source = "link m = message1; func f() { m.print_flush(); } f();"
    assert check_source(source).ok


def warnings(source: str) -> list[str]:
    return generate(planned(source)).warnings


def test_a_loop_that_draws_without_flushing_is_warned() -> None:
    assert any(
        "draw buffer" in w
        for w in warnings(
            "let mut i = 0; while i < 9 do { draw_rect(i, i, 1, 1); i += 1; }"
        )
    )


def test_a_loop_that_flushes_is_not_warned() -> None:
    assert warnings(WORLD[7]) == []
    source = (
        "link d = display1; func show() { d.draw_flush(); } "
        "let mut i = 0; while i < 9 do { draw_rect(i, i, 1, 1); show(); i += 1; }"
    )
    assert warnings(source) == []


def test_a_loop_that_draws_through_a_call_is_warned() -> None:
    source = (
        "func dot(i: number) { draw_rect(i, i, 1, 1); } "
        "let mut i = 0; while i < 9 do { dot(i); i += 1; }"
    )
    assert any("draw buffer" in w for w in warnings(source))


def test_long_constant_text_is_warned() -> None:
    long = "x" * 250
    source = f'link m = message1; print("{long}"); print("{long}"); m.print_flush();'
    assert any("text buffer" in w for w in warnings(source))
    flushed = (
        f'link m = message1; print("{long}"); m.print_flush(); '
        f'print("{long}"); m.print_flush();'
    )
    assert warnings(flushed) == []


def test_a_linked_block_cant_hold_arrays_or_the_stack() -> None:
    source = "link c = cell1; let mut a = [0; 70]; a[@tick] = 1; print(a[1]); c.print_flush();"
    with pytest.raises(StorageError, match="linked"):
        planned(source, Options(memory=("cell1",)))
    recursive = (
        "link b = bank1; func f(n: number) -> number { if n <= 0 then { return 0; } "
        "f(n - 1) + n } print(f(3)); b.print_flush();"
    )
    with pytest.raises(StorageError, match="linked"):
        planned(recursive, stack="bank1")


def test_the_cli_prints_warnings(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    from mist import main

    path = tmp_path / "w.mist"
    path.write_text(
        "let n = @tick; let mut i = 0; while i < n do { draw_rect(i, i, 1, 1); i += 1; }"
    )
    assert main([str(path)]) == 0
    assert "warning" in capsys.readouterr().err


def test_a_link_has_no_variable_name() -> None:
    program = planned(WORLD[8])
    names = name_values(program).values
    links = [
        i.dests[0]
        for f in [program.main, *program.functions.values()]
        for b in f.blocks
        for i in b.instrs
        if isinstance(i, Mindustry) and i.name == "link"
    ]
    assert links
    assert not any(v in names for v in links)


def test_print_formats_numbers_as_mlog_does() -> None:
    from mist.ir.interp import mlog_text

    # LExecutor.PrintI: within 0.00001 of an integer prints the integer;
    # anything else prints as Java's Double.toString.
    assert mlog_text(2.000001) == "2"
    assert mlog_text(2.5) == "2.5"
    assert mlog_text(12345678.5) == "1.23456785E7"
    assert mlog_text(0.0001) == "1.0E-4"
    assert mlog_text(1e20) == "1.0E20"
    assert mlog_text(-0.0) == "0"
    assert mlog_text(True) == "1"
    assert mlog_text(None) == "null"


def test_with_no_unit_within_is_false_and_the_unit_is_dead() -> None:
    from mist.world import World

    world = World()
    out: dict[str, object] = {}
    values = {"x": 1.0, "nothing": None}
    world.bound = None
    out["r"] = 7.0
    world.execute(
        ["ucontrol", "within", "x", "x", "x", "r"], values.get, out.__setitem__
    )
    assert out["r"] == 7.0  # unchanged, as in LExecutor: hence `set r 0`
    world.execute(["sensor", "d", "nothing", "@dead"], values.get, out.__setitem__)
    assert out["d"] == 1.0
    lines = mlog("ubind @poly as u { if u.within(1, 2, 3) then { print(1); } }")
    k = next(i for i, x in enumerate(lines) if x.startswith("ucontrol within"))
    assert lines[k - 1].startswith("set ") and lines[k - 1].endswith(" 0")


def test_within_never_overwrites_its_own_operand() -> None:
    # The result may share a variable with x: it gets a temporary.
    for line in mlog(HAUL):
        if line.startswith("ucontrol within"):
            *_, result = line.split()
            assert result not in line.split()[2:-1]


def test_a_unit_parameter_costs_no_line() -> None:
    # `patrol` only controls its unit, which is @unit: the argument is never
    # read, so its copy is left out, as is the bind's `set v @unit`.
    from mist.codegen.emit import _generate

    output = generate(planned(WORLD[10]))
    lines = output.text.splitlines()
    assert not any(x.startswith("set _v") and x.endswith("@unit") for x in lines)
    # Without the copies tail duplication makes to save jumps (G10). The
    # last call returns past the jump over the `else` (G10, return addresses
    # threaded), which then goes.
    plain = _generate(planned(WORLD[10]), False, False, post_duplicate=False)
    assert plain.sizes[""] == 13


RELEASE_EXITS = [
    # A return leaves the block.
    """
    func f(n: number) {
        ubind @poly as u release {
            if n > 0 then { return; }
            u.move(1, 2);
        }
    }
    f(1); f(0);
    """,
    # A break leaves the block; a loop inside it does not.
    """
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
    """,
]


@pytest.mark.parametrize("setup", range(len(SETUPS)))
@pytest.mark.parametrize("source", RELEASE_EXITS)
def test_release_unbinds_on_every_exit(source: str, setup: int) -> None:
    options, stack = SETUPS[setup]
    program = planned(source, options, stack)
    got = emulated(program, generate(program).text)
    ref = reference(program)
    assert same(got, ref)
    unbinds = [x for x in ref.log if x.startswith("ucontrol unbind")]
    # One unbind per block entered: two calls, three loop turns.
    assert len(unbinds) == {0: 2, 1: 3}[RELEASE_EXITS.index(source)], ref.log


def test_out_of_scope_is_reported_only_in_the_same_body() -> None:
    source = "func f() { ubind @poly as u { u.stop(); } } func g() { print(u); }"
    (error,) = check_source(source).errors
    assert "unknown name 'u'" in error.message


def test_new_operations_check() -> None:
    ok = """
    link r = reactor1;
    let t: Block = r.sensor(@type);
    ubind @poly as u {
        let k: UnitType = u.sensor(@type);
        let s: Spot = u.locate_ore(@copper);
        let d = u.locate_damaged();
        let c: Spot = u.locate_building(BlockGroup::Core, true);
        if c.found then { u.move(c.x, c.y); }
        if s.found and d.found and u == u and r != r then { u.move(s.x, d.y); }
        let b: Building = u.get_building(1, 2);
        if u.get_block(1, 2) == @conveyor then { u.build(1, 2, @titanium-conveyor, 0); }
    }
    """
    assert check_source(ok).errors == []
    (error,) = check_source("struct Spot { x: number }").errors
    assert "built-in struct" in error.message
    (error,) = check_source("let x = sin(1, 2);").errors
    assert "takes 1 argument" in error.message


def test_waits_with_nothing_logged_between_are_one() -> None:
    # Merging waits in the MLOG (CODEGEN.md G10) is invisible in the log.
    source = "wait(1); wait(-1); print(0); wait(2); @this.print_flush(); wait(0.5);"
    log = run(lower_source(source)).log
    assert log[0] == "wait 3"
    assert log[-1] == "wait 0.5"


def test_locate_reads_the_position_outputs() -> None:
    source = """
    ubind @poly as u {
        let c = u.locate_building(BlockGroup::Core, true);
        if c.found then { u.move(c.x, c.y); }
    }
    """
    program = planned(source)
    text = generate(program).text
    (locate,) = [x for x in text.splitlines() if x.startswith("ulocate")]
    x, y, found = locate.split()[5:8]
    assert f"ucontrol move {x} {y}" in text
    assert any(
        line.startswith("jump") and found in line.split() for line in text.splitlines()
    )
    assert same(emulated(program, text), reference(program))


def test_locate_gives_the_building() -> None:
    # What `ulocate` writes last, with no other line to get it.
    source = """
    ubind @poly as u {
        let core = u.locate_building(BlockGroup::Core, false);
        if core.found then { u.take_item(core.building, @copper, 5); }
        let hurt = u.locate_damaged();
        if hurt.building != null then { print(hurt.building.sensor(@health)); }
        let ore = u.locate_ore(@copper);
        if ore.building == null then { print("free"); }
    }
    """
    program = planned(source)
    text = generate(program).text
    core, damaged, _ = (
        x.split()[8] for x in text.splitlines() if x.startswith("ulocate")
    )
    assert f"ucontrol itemTake {core} @copper 5" in text
    assert re.search(rf"^sensor \S+ {damaged} @health$", text, re.MULTILINE)
    assert "getBlock" not in text
    assert same(emulated(program, text), reference(program))
    assert emulated(program, text).printed == ["1", "free"]


def test_assigning_a_variable_again_writes_its_own_names() -> None:
    # The second search's results need no copies into `s` (STORAGE.md M7).
    lines = mlog(
        "ubind @poly as u { let mut s = u.locate_building(BlockGroup::Core, false); "
        "if not s.found then { s = u.locate_building(BlockGroup::Turret, false); } "
        "print(s.x); print(s.y); }"
    )
    first, second = (x.split()[5:7] for x in lines if x.startswith("ulocate"))
    assert first == second
    k = next(n for n, x in enumerate(lines) if x.startswith("ulocate building turret"))
    assert lines[k + 1 :] == [f"print {first[0]}", f"print {first[1]}"]


def test_the_best_so_far_is_chosen_in_place() -> None:
    # The value after the `if` takes the variable the loop keeps it in
    # (STORAGE.md M7), and one `select` chooses it (CODEGEN.md G17).
    lines = mlog(
        "link c = core1; let mut best = 0; for i in 0..@links do { "
        "let v = get_link(i).sensor(@copper); if v > best then { best = v; } } "
        "print(best);"
    )
    copies = [x for x in lines if re.fullmatch(r"set _v\d+ _v\d+", x)]
    assert copies == []
    chosen = [x.split() for x in lines if x.startswith("select ")]
    assert len(chosen) == 1
    assert chosen[0][1] in chosen[0][5:]


def test_a_unit_instructions_results_are_not_its_operands() -> None:
    # A copy that only `getBlock`'s results would "read" is dead (G10).
    lines = mlog(
        "ubind @poly as u { let mut x = u.get_block(1, 2); let y = x; "
        "if x == @duo then { x = u.get_block(3, 4); } print(x); print(y); }"
    )
    assert not [x for x in lines if re.fullmatch(r"set _v\d+ _v\d+", x)]
    # Nor does its line keep the result from starting at null.
    assert sum(x.startswith("set ") and x.endswith(" null") for x in lines) == 2


def test_a_unit_instruction_reads_a_built_in_in_place() -> None:
    lines = mlog("ubind @poly as u { u.move(@thisx, @time); }")
    assert lines[-1] == "ucontrol move @thisx @time"


@pytest.mark.parametrize(
    "name",
    ["mapw", "maph", "blockCount", "unitCount", "itemCount", "liquidCount"],
)
def test_a_fixed_built_in_is_an_operand(name: str) -> None:
    lines = mlog(f"ubind @poly as u {{ wait(1); u.move(@{name}, @{name}); }}")
    assert lines[-1] == f"ucontrol move @{name} @{name}"


@pytest.mark.parametrize("name", ["waveNumber", "waveTime"])
def test_a_wave_built_in_is_read_each_time(name: str) -> None:
    lines = mlog(f"let a = @{name}; wait(1); print(@{name} - a);")
    assert sum(f"@{name}" in x for x in lines) == 2


def test_math_constants_are_the_games_floats() -> None:
    # Java floats widened to doubles, so not Python's math.pi. A pattern
    # is the same number.
    assert mlog("print(@pi);") == ["print 3.1415927410125732"]
    assert mlog("print(@e);") == ["print 2.7182817459106445"]
    assert mlog("print(@degToRad);") == ["print 0.01745329238474369"]
    assert mlog("print(@radToDeg);") == ["print 57.2957763671875"]
    lines = mlog("print(match @tick { @pi => { 1 } _ => { 2 } });")
    assert any("3.1415927410125732" in x for x in lines)
