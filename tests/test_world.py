"""Mindustry operations, links and the world model (MINDUSTRY.md)."""

import pytest
from test_codegen import SETUPS, emulated, planned, reference, same

from mist.codegen import generate
from mist.ir import lower_source
from mist.ir.interp import run
from mist.ir.nodes import Mindustry, Save
from mist.semantics.checker import check_source
from mist.semantics.types import BUILDING
from mist.storage import Options
from mist.storage.names import name_values
from mist.storage.select import StorageError
from mist.syntax import parse
from mist.syntax.ast import Link
from mist.syntax.tokens import MistSyntaxError

HAUL = """// A mono carries copper from the core to a linked container.
link box = container1;

// Units transfer items within about 3 tiles.
func go_to(u: Unit, x: number, y: number) -> bool {
    u.approach(x, y, 2);
    u.within(x, y, 3)
}

let u = ubind(@mono);
let core = u.locate(Group::Core, false);

if u.sensor(@totalItems) == 0 then {
    // Empty: fetch a load from the core.
    if go_to(u, core.sensor(@x), core.sensor(@y)) then {
        u.item_take(core, @copper, 20);
    }
} else {
    // Loaded: drop it in the container.
    if go_to(u, box.sensor(@x), box.sensor(@y)) then {
        u.item_drop(box, 20);
    }
}
"""

WORLD = [
    HAUL,
    # Links in functions and the entry point; printflush.
    """
    link msg = message1;
    func report(n: number) { print(n); msg.printflush(); }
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
    # Unit control: binding once per unit, rebinding after a call.
    """
    func other() { let m = ubind(@mono); m.move(0, 0); }
    let u = ubind(@poly);
    u.move(10, 20);
    u.boost(true);
    other();
    u.approach(1, 2, 3);
    u.flag(u.sensor(@x) + 1);
    """,
    # Two units in turn.
    """
    let a = ubind(@poly);
    let b = ubind(@mono);
    a.move(1, 1);
    b.move(2, 2);
    a.stop();
    if b.within(0, 0, 5) then { b.item_drop(getlink(0), 10); }
    """,
    # Radar and locate; units held in a variable.
    """
    link turret = ripple1;
    let found = turret.radar(Target::Enemy, Target::Flying, Target::Any, Sort::Health, 1);
    turret.shoot_at(found, true);
    let u = ubind(@flare);
    let near = u.radar(Target::Ally, Target::Any, Target::Any, Sort::Distance, 0);
    u.target_unit(near, false);
    let core = u.locate(Group::Core, false);
    u.item_take(core, @copper, 5);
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
        display.drawflush();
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
        msg.printflush();
        let r = count(n - 1);
        msg.printflush();
        r + 1
    }
    print(count(3));
    """,
    # Buildings: control.
    """
    link door = door1;
    link sorter = sorter1;
    door.enable(false);
    sorter.configure(@lead);
    let gun = getlink(2);
    gun.shoot(10, 20, true);
    """,
]


@pytest.mark.parametrize("setup", range(len(SETUPS)))
@pytest.mark.parametrize("source", WORLD)
def test_world_programs_behave_as_planned(source, setup):
    options, stack = SETUPS[setup]
    program = planned(source, options, stack)
    output = generate(program)
    got, ref = emulated(program, output.text), reference(program)
    assert same(got, ref)


@pytest.mark.parametrize("source", WORLD)
def test_the_interpreter_logs_the_same_before_and_after_planning(source):
    assert run(lower_source(source)).log == reference(planned(source)).log


def test_a_world_log_shows_each_change_with_its_unit():
    program = planned(WORLD[3])
    assert reference(program).log == [
        "ucontrol move <poly> 10 20",
        "ucontrol boost <poly> 1",
        "ucontrol move <mono> 0 0",
        "ucontrol approach <poly> 1 2 3",
        "ucontrol flag <poly> 2",
    ]


def test_the_comparison_sees_a_missing_bind():
    program = planned(WORLD[4])
    text = generate(program).text
    assert "ubind _" in text
    broken = "\n".join(x for x in text.splitlines() if not x.startswith("ubind _"))
    assert not same(emulated(program, broken), reference(program))


def mlog(source: str) -> list[str]:
    return generate(planned(source)).text.splitlines()


def test_a_unit_is_bound_once_in_a_block():
    lines = mlog("let u = ubind(@poly); u.move(1, 2); u.boost(true); u.stop();")
    # Every use reads @unit while it is bound: no copy (MINDUSTRY.md W5).
    assert lines[:4] == [
        "ubind @poly",
        "ucontrol move 1 2",
        "ucontrol boost 1",
        "ucontrol stop",
    ]


def test_a_branch_keeps_the_unit_bound_but_a_join_rebinds_it():
    lines = mlog(
        "let u = ubind(@poly); if @tick > 5 then { u.move(1, 2); } "
        "else { u.stop(); } u.boost(true);"
    )
    # Bound once in the entry block; each branch has it as its only
    # predecessor. Where the branches join, the unit is bound again.
    assert [x for x in lines if x.startswith("ubind")] == ["ubind @poly", "ubind _v0"]


def test_the_hauling_program_binds_its_unit_once():
    lines = mlog(HAUL)
    assert [x for x in lines if x.startswith("ubind")] == ["ubind @mono"]


def test_a_unit_is_bound_again_after_a_call():
    lines = mlog(
        "func f() { let m = ubind(@mono); m.stop(); } "
        "let u = ubind(@poly); u.move(1, 2); f(); u.stop();"
    )
    assert sum(x.startswith("ubind") for x in lines) == 3


def test_a_link_is_its_blocks_name():
    lines = mlog("link msg = message1; print(1); msg.printflush();")
    assert lines[:2] == ["print 1", "printflush message1"]


def test_a_link_is_not_saved_around_a_recursive_call():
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


def test_a_bool_sensor_is_normalized():
    lines = mlog("link b = door1; if b.sensor(@enabled) then { print(1); }")
    assert lines[0] == "sensor _v0 door1 @enabled"
    assert lines[1] == "op notEqual _v0 _v0 0"


def test_link_syntax():
    program = parse("link msg = message1;")
    assert program.body[0] == Link(
        name="msg", block="message1", span=program.body[0].span
    )
    with pytest.raises(MistSyntaxError, match="linked block"):
        parse("link msg = message;")


ERRORS = [
    ("link a = message1; link a = message2;", "already declared"),
    ("link a = message1; link b = message1;", "already linked"),
    ("link a = message1; a = getlink(0);", "immutable"),
    ("let x = @health;", "property"),
    ("link c = core1; c.sensor(5);", "property constant"),
    ("link c = core1; c.fly();", "no method 'fly'"),
    ("link c = core1; c.read();", "takes 1 argument"),
    (
        (
            "link t = ripple1; let k = Target::Enemy; "
            "t.radar(k, Target::Any, Target::Any, Sort::Distance, 1);"
        ),
        "constant Target",
    ),
    ("let u = ubind(@poly); u.move(true, 1);", "expected a number"),
    ("enum Target { A }", "built-in enum"),
    ("func wait(s: number) {}", "built-in function"),
]


@pytest.mark.parametrize(("source", "message"), ERRORS)
def test_errors(source, message):
    errors = check_source(source).errors
    assert any(message in e.message for e in errors), errors


def test_links_are_visible_in_functions():
    source = "link m = message1; func f() { m.printflush(); } f();"
    assert check_source(source).ok


def warnings(source: str) -> list[str]:
    return generate(planned(source)).warnings


def test_a_loop_that_draws_without_flushing_is_warned():
    assert any(
        "draw buffer" in w
        for w in warnings(
            "let mut i = 0; while i < 9 do { draw_rect(i, i, 1, 1); i += 1; }"
        )
    )


def test_a_loop_that_flushes_is_not_warned():
    assert warnings(WORLD[7]) == []
    source = (
        "link d = display1; func show() { d.drawflush(); } "
        "let mut i = 0; while i < 9 do { draw_rect(i, i, 1, 1); show(); i += 1; }"
    )
    assert warnings(source) == []


def test_a_loop_that_draws_through_a_call_is_warned():
    source = (
        "func dot(i: number) { draw_rect(i, i, 1, 1); } "
        "let mut i = 0; while i < 9 do { dot(i); i += 1; }"
    )
    assert any("draw buffer" in w for w in warnings(source))


def test_long_constant_text_is_warned():
    long = "x" * 250
    source = f'link m = message1; print("{long}"); print("{long}"); m.printflush();'
    assert any("text buffer" in w for w in warnings(source))
    flushed = (
        f'link m = message1; print("{long}"); m.printflush(); '
        f'print("{long}"); m.printflush();'
    )
    assert warnings(flushed) == []


def test_a_linked_block_cant_hold_arrays_or_the_stack():
    source = "link c = cell1; let mut a = [0; 70]; a[@tick] = 1; print(a[1]); c.printflush();"
    with pytest.raises(StorageError, match="linked"):
        planned(source, Options(memory=("cell1",)))
    recursive = (
        "link b = bank1; func f(n: number) -> number { if n <= 0 then { return 0; } "
        "f(n - 1) + n } print(f(3)); b.printflush();"
    )
    with pytest.raises(StorageError, match="linked"):
        planned(recursive, stack="bank1")


def test_the_cli_prints_warnings(tmp_path, capsys):
    from mist import main

    path = tmp_path / "w.mist"
    path.write_text("let mut i = 0; while i < 9 do { draw_rect(i, i, 1, 1); i += 1; }")
    assert main([str(path)]) == 0
    assert "warning" in capsys.readouterr().err


def test_a_link_has_no_variable_name():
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


def test_print_formats_numbers_as_mlog_does():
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


WITHOUT_A_UNIT = """
let u = ubind(@poly);
let x = @tick;
if u.within(x, x, 3) then { print("near"); } else { print("far"); }
print(u.sensor(@dead));
"""


def test_with_no_unit_within_is_false_and_the_unit_is_dead():
    from mist.codegen.emulate import Emulator

    program = planned(WITHOUT_A_UNIT)
    text = generate(program).text
    lines = text.splitlines()
    k = next(i for i, x in enumerate(lines) if x.startswith("ucontrol within"))
    assert lines[k - 1].endswith(" 0") and lines[k - 1].startswith("set ")
    emulator = Emulator(text)
    emulator.world.units_exist = False
    assert emulator.run().printed == ["far", "1"]
    assert emulated(program, text).printed == ["near", "0"]


def test_within_never_overwrites_its_own_operand():
    # The result may share a variable with x: it gets a temporary.
    for line in mlog(HAUL):
        if line.startswith("ucontrol within"):
            *_, result = line.split()
            assert result not in line.split()[2:-1]
