"""What the game itself computes: results recorded from Mindustry's own logic
executor (``LExecutor``, v160), and the compiled programs that once went
against them. The interpreter and the emulator share their arithmetic and
their world model, so comparing the two can't show a wrong idea of the game:
these tests give the literal output."""

import pytest
from test_codegen import emulated, generate, planned

from mist.codegen.emulate import Emulator, emulate, run_linked
from mist.compiler import compile_source
from mist.ir import lower_source
from mist.ir.interp import run
from mist.storage.content import load
from mist.world import operands, tokens

CONTENT = dict(load("v8").categories)

# Each line, then ``print r`` (and ``stop``), and the text the game printed.
# The game prints content by name; the emulator keeps its ``@``.
LINES = [
    ('op equal r "abc" 1', "1"),
    ('op equal r null "abc"', "0"),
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
    ('op add r "abc" 1', "2"),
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
    ('set r "a\\qb\\\\c"', "a\\qb\\c"),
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
    ('sensor r "abc" @size', "3"),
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
    ('read r "abc" 1', "98"),
    ('read r "abc" 3', "null"),
    ("read r @copper 0", "null"),
]

PROGRAMS = [
    ("set r 1\nset @counter null\nset r 2\nprint r", "2"),
    ("set r 1\nop div @counter 1 0\nset r 2\nprint r", "2"),
    ('set r 1\nset @counter "x"\nset r 2\nprint r', "2"),
    ("op add n n 1\njump 4 greaterThan n 2\nset @counter -1\nprint 9\nprint n", "3"),
    ("set @counter 2.5\nprint 1\nprint 2\nprint @counter", "24.5"),
    ('print "{0}{"\nprint "1}"\nprint "x"\nformat "a"\nformat "b"', "abx"),
    ('print "{"\nprint "0"\nprint "}-"\nformat 7', "7-"),
    ("printchar 65\nprintchar null\nprintchar 66.9", "AB"),
    ("set null 5\nset true 3\nset @pi 4\nprint null\nprint true", "null1"),
]


def shown(text: str) -> str:
    out = emulate(text, content=CONTENT, keeps_object=True)
    return "".join(out.printed).replace("@", "")


@pytest.mark.parametrize(("line", "printed"), LINES)
def test_one_line_gives_what_the_game_gives(line: str, printed: str) -> None:
    assert shown(f"{line}\nprint r\nstop") == printed


@pytest.mark.parametrize(("text", "printed"), PROGRAMS)
def test_a_program_prints_what_the_game_prints(text: str, printed: str) -> None:
    assert shown(f"{text}\nstop") == printed


def test_the_text_buffer_holds_400_characters() -> None:
    # A number is added whole while there is room; a string is cut.
    text = 'op add n n 1\nprint 1234567\njump 0 lessThan n 57\nprint "abcdefgh"'
    kept = "".join(emulate(text, buffers=True).printed)
    assert kept == "1234567" * 57 + "a"
    assert len("".join(emulate(text).printed)) == 407


# Compiled programs.


def printed(source: str, block: str | None = None, team: float | None = None) -> str:
    """What the compiled ``source`` prints, checked against the reference
    interpreter when the world is the one they share."""
    output = compile_source(source)
    em = Emulator(
        output.text,
        content=CONTENT,
        keeps_object=True,
        restarts_at_zero=output.restarts_at_zero,
    )
    em.world.block = block
    if team is not None:
        text = [
            f"set {t[1]} {team:g}" if t[0] == "sensor" and t[3] == "@team" else x
            for x in output.text.splitlines()
            for t in [tokens(x)]
        ]
        em.lines = [tokens(x) for x in text]
    out = em.run()
    assert out.ending == "end"
    if team is None:
        reference = run(lower_source(source), mlog_print=True, block=block)
        assert "".join(reference.printed) == "".join(out.printed)
    return "".join(out.printed)


TEAM = "link c = core1; let t = c.sensor(@team); "


@pytest.mark.parametrize(
    ("number", "name"), [(0, "derelict"), (1, "sharded"), (2, "crux"), (5, "blue")]
)
def test_a_sensed_team_is_a_team(number: float, name: str) -> None:
    # `sensor @team` gives a number, which a `jump` compares with a team as 1
    # (MINDUSTRY.md W3).
    assert printed(TEAM + "print(t);", team=number) == f"@{name}"
    for other in ("derelict", "sharded", "crux", "blue"):
        source = TEAM + f"if t == @{other} then {{ print(1); }} else {{ print(0); }}"
        assert printed(source, team=number) == str(int(other == name))
    arms = (
        "@sharded => print(1), @crux => print(2), @derelict => print(0), _ => print(9)"
    )
    expected = str(int(number)) if number < 3 else "9"
    assert printed(TEAM + f"match t {{ {arms} }}", team=number) == expected


def test_the_team_of_nothing_is_null() -> None:
    source = (
        "let b = get_link(99); let t = b.sensor(@team); print(t); "
        "if t == @derelict then { print(1); } else { print(0); }"
    )
    assert printed(source) == "null0"


def test_comparing_a_team_costs_no_lookup() -> None:
    lines = compile_source(TEAM + "print(t == @crux);").text.splitlines()
    assert lines == [
        "sensor _v0 core1 @team",
        "op equal _v0 _v0 2",
        "print _v0",
    ]


MATCH_BLOCK = (
    "ubind @poly as u { match u.get_block(3, 4) { @graphite-press => print(0), "
    "@router => print(1), @duo => print(2), @conveyor => print(3), _ => print(9) } }"
)


@pytest.mark.parametrize(
    ("block", "arm"),
    [("graphite-press", 0), ("router", 1), ("conveyor", 3), ("kiln", 9)]
    # `sensor @id` gives 0 for content without an index, as for the press.
    + [("air", 9), ("stone", 9)],
)
def test_content_without_an_index_takes_no_case(block: str, arm: int) -> None:
    assert "read @counter" in compile_source(MATCH_BLOCK).text
    assert printed(MATCH_BLOCK, block=f"@{block}") == str(arm)


def test_a_unit_type_without_an_index_takes_no_case() -> None:
    source = (
        "ubind {} as u {{ match u.sensor(@type) {{ @dagger => print(0), "
        "@mono => print(1), @poly => print(2), @mace => print(3), _ => print(9) }} }}"
    )
    text = compile_source(source.format("@poly")).text
    assert "read @counter" in text
    for kind, arm in (("poly", "2"), ("dagger", "0"), ("quell-missile", "9")):
        out = emulate(text.replace("ubind @poly", f"ubind @{kind}"), content=CONTENT)
        assert out.printed == [arm]


@pytest.mark.parametrize("method", ["get_block", "get_building"])
def test_a_lost_unit_senses_nothing(method: str) -> None:
    # `ucontrol getBlock` leaves its results as they were when the unit has
    # died since its `ubind` (MINDUSTRY.md §5.4).
    source = (
        "ubind @poly as u { let x = u.sensor(@x); let y = u.sensor(@y); "
        f"wait(1); print(u.{method}(x, y)); print(u.{method}(y, x)); }}"
    )
    lines = []
    for line in compile_source(source).text.splitlines():
        lines.append(line)
        if line.startswith("wait"):
            lines.append("ubind nothing")
    assert emulate("\n".join(lines)).printed == ["null", "null"]


def test_locating_ore_writes_no_variable_of_the_program() -> None:
    source = (
        "export building: number; building = 7; "
        "ubind @poly as u { print(u.locate_ore(@copper).found); } print(building);"
    )
    assert printed(source) == "17"


def test_an_equality_bounds_an_index_only_to_its_tolerance() -> None:
    # 8 + 1 equals 8.9999999 in MLOG, so `a[x]` needs its bounds check.
    source = (
        "let mut a = [1, 2, 3, 4, 5, 6, 7, 8]; a[0] = @time; "
        "let x = rand(16); if x + 1 == 8.9999999 then { print(a[x]); } print(0);"
    )
    program = planned(source)
    out = emulated(program, generate(program).text)
    assert (out.printed, out.ending) == ([], "stop")


def test_odd_integers_past_2_to_the_52_print_exactly() -> None:
    assert printed('print("a"); print(4503599627370497); print("b");') == (
        "a4503599627370497b"
    )


def test_a_keyword_declares_no_variable() -> None:
    line = "ulocate building battery true @copper x y found b"
    assert "battery" not in operands(tokens(line))
    assert "battery" not in Emulator(line).exists
    assert "b" in Emulator(line).exists


# Time (LogicBlock.updateTile, LExecutor.WaitI).


def test_a_wait_takes_its_time() -> None:
    main = Emulator("wait 0.5\nprint 1", ipt=8)
    assert run_linked(main, {}).printed == ["1"]
    assert 30 <= main.ticks <= 32


def test_a_wait_of_nothing_ends_the_tick() -> None:
    main = Emulator("wait 0\nwait 0\nprint 1", ipt=8)
    run_linked(main, {})
    assert main.ticks == 3


def test_a_waiting_processor_saves_up_five_ticks() -> None:
    main = Emulator("\n".join(["wait 1", *["op add n n 1"] * 100]), ipt=8)
    run_linked(main, {})
    # 40 lines in the tick the wait ends, then 8 in each.
    assert 61 + 7 <= main.ticks <= 61 + 10


def test_processors_read_each_others_variables_as_in_game() -> None:
    helper = Emulator("set n 5\nstop")
    main = Emulator(
        'read r processor2 "n"\njump 0 notEqual r 5\n'
        'read a processor2 "@counter"\nread b processor2 "nothing"\n'
        "read c processor2 0\nprint a\nprint b\nprint c"
    )
    out = run_linked(main, {"processor2": helper})
    assert out.printed == ["1", "null", "null"]
