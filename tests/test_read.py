"""Uses of build 160's ``read``: constant strings (STORAGE.md §5.8), jump
tables for small arrays (§5.9), dispatch (CODEGEN.md G4) and tabulated
expressions (OPTIMIZE.md O15).

The other suites check that the interpreter and the emulator agree, and both
run what lowering made. Here the printed text of each program is given by
itself: written out, or computed by the same loop in Python."""

import math
from collections.abc import Callable

import pytest
from test_codegen import emulated, generate, planned, reference, same

from mist.codegen import CodegenError, emit
from mist.codegen.emulate import Emulator
from mist.compiler import CompileOptions, compile_program, compile_source
from mist.ir.interp import Outcome
from mist.storage import Options

X = "let x = floor(@thisx); "
"""``@thisx`` is 1 in the emulator, and unknown to the compiler."""
READ = ' "\\u'
DISPATCH = 'read @counter "'


def ran(source: str, options: CompileOptions | None = None) -> tuple[str, Outcome]:
    """The MLOG of ``source``, and what it does in the emulator."""
    program, output = compile_program(source, options)
    return output.text, emulated(program, output.text)


def loop(
    n: int, step: Callable[[float, int], float], start: float = 0
) -> Callable[[], str]:
    def expected() -> str:
        s = start
        for k in range(n):
            s = step(s, k)
        return f"{s:.10g}"

    return expected


def classified(s: float, k: int) -> float:
    q = k * 13 % 40 - 20
    return s * 3 % 997 + {-3: 1, -2: 20, -1: 300, 0: 4, 1: 50}.get(q, 6)


def banded(s: float, k: int) -> float:
    h = k * 37 % 100 + 0.5
    return s * 3 % 997 + (1 if h < 10 else 2 if h < 25 else 3 if h < 50 else 4)


WEIGHTS = [3, 1, 4, 1, 5, 9, 2, 6]
HALVES = [0.5, 1.5, -2, 3, 4.5, 0, 1, 2]
FLAGS = [1, 0, 0, 1, 1]

LOOPS: dict[str, tuple[str, Callable[[], str], str | None]] = {
    # name: (source, what it prints, something its MLOG has)
    "a table of numbers": (
        (
            "let a = [3, 1, 4, 1, 5, 9, 2, 6]; let mut s = 0; "
            "for k in 0..500 do { s = s * 3 % 997 + a[(k * 3) % 8]; } print(s);"
        ),
        loop(500, lambda s, k: s * 3 % 997 + WEIGHTS[k * 3 % 8]),
        READ,
    ),
    "a table of fractions, some negative": (
        (
            "let a = [0.5, 1.5, -2, 3, 4.5, 0, 1, 2]; let mut s = 0; "
            "for k in 0..500 do { s = s * 3 % 997 + a[(k * 3) % 8]; } print(s);"
        ),
        loop(500, lambda s, k: math.fmod(s * 3, 997) + HALVES[k * 3 % 8]),
        None,
    ),
    "a table of bools": (
        (
            "let a = [true, false, false, true, true]; let mut s = 0; "
            "for k in 0..500 do { if a[(k * 3) % 5] then { s += k; } else { s -= 1; } } "
            "print(s);"
        ),
        loop(500, lambda s, k: s + k if FLAGS[k * 3 % 5] else s - 1),
        None,
    ),
    "a table in two dimensions": (
        (
            "let a = [[1, 2, 3], [40, 50, 60]]; let mut s = 0; "
            "for k in 0..300 do { s = s * 3 % 997 + a[k % 2][(k * 2) % 3]; } print(s);"
        ),
        loop(
            300,
            lambda s, k: s * 3 % 997 + [[1, 2, 3], [40, 50, 60]][k % 2][k * 2 % 3],
        ),
        READ,
    ),
    "a match with negative cases": (
        (
            "let mut s = 0; for k in 0..500 do { let q = (k * 13) % 40 - 20; "
            "s = s * 3 % 997; "
            "match q { -3 => { s += 1; }, -2 => { s += 20; }, -1 => { s += 300; }, "
            "0 => { s += 4; }, 1 => { s += 50; }, _ => { s += 6; }, } } print(s);"
        ),
        loop(500, classified),
        None,
    ),
    "bands of a fraction": (
        (
            "let mut s = 0; for k in 0..500 do { let h = (k * 37) % 100 + 0.5; "
            "s = s * 3 % 997; "
            "if h < 10 then { s += 1; } else if h < 25 then { s += 2; } "
            "else if h < 50 then { s += 3; } else { s += 4; } } print(s);"
        ),
        loop(500, banded),
        DISPATCH,
    ),
    "a counted array": (
        (
            "let mut a = [0, 0, 0, 0, 0]; "
            "for k in 0..500 do { a[(k * k) % 5] += k; } "
            'for i in 0..5 do { print(a[i]); print(" "); }'
        ),
        lambda: "".join(
            f"{sum(k for k in range(500) if k * k % 5 == i)} " for i in range(5)
        ),
        DISPATCH,
    ),
    "small arithmetic": (
        (
            "let mut s = 0; for k in 0..500 do { let b = (k * 7) % 16; "
            "s = s * 3 % 997 + (b * b + 3) % 11; } print(s);"
        ),
        loop(500, lambda s, k: s * 3 % 997 + ((k * 7 % 16) ** 2 + 3) % 11),
        READ,
    ),
}


@pytest.mark.parametrize("speed", [True, False])
@pytest.mark.parametrize("name", LOOPS)
def test_loops_print_what_the_same_loop_does_in_python(name: str, speed: bool) -> None:
    source, expected, has = LOOPS[name]
    text, got = ran(source, CompileOptions(speed=speed))
    assert "".join(got.printed) == expected()
    assert got.ending == "end"
    if speed and has is not None:
        assert has in text


@pytest.mark.parametrize("name", LOOPS)
def test_before_build_160_nothing_reads_a_string(name: str) -> None:
    source, expected, _ = LOOPS[name]
    options = CompileOptions(memory=("cell1",), memory_keeps_object=False)
    text, got = ran(source, options)
    assert "".join(got.printed) == expected()
    assert READ not in text and DISPATCH not in text
    assert "@blockCount" not in text


@pytest.mark.parametrize(
    ("index", "printed", "ending"),
    [
        ("x - 1", "a3b", "end"),
        ("x + 2", "a1b", "end"),
        ("x - 1.5", "a3b", "end"),  # truncated to 0 (STORAGE.md M3)
        ("x + 2.5", "a1b", "end"),
        ("x - 2", "a", "stop"),
        ("x + 3", "a", "stop"),
        ("x + 1000000", "a", "stop"),
    ],
)
def test_a_string_checks_its_index_with_one_jump(
    index: str, printed: str, ending: str
) -> None:
    source = f'{X}let a = [3, 1, 4, 1]; print("a"); print(a[{index}]); print("b");'
    text, got = ran(source)
    assert ("".join(got.printed), got.ending) == (printed, ending)
    assert "strictEqual" in text
    assert "lessThanEq" not in text


def test_a_string_of_content() -> None:
    source = X + "let a = [@copper, @lead, @titanium, @coal]; print(a[x + 1]);"
    text, got = ran(source)
    assert "lookup item" in text
    assert READ in text
    assert "".join(got.printed) == "@titanium"


def test_a_string_of_an_enum() -> None:
    source = (
        "enum E { A, B, C } "
        + X
        + "let a = [E::C, E::A, E::B, E::C]; "
        + 'match a[x + 1] { E::A => { print("A"); } E::B => { print("B"); } '
        + 'E::C => { print("C"); } }'
    )
    text, got = ran(source)
    assert READ in text
    assert "".join(got.printed) == "B"


def test_an_array_that_changes_is_no_string() -> None:
    source = X + "let mut a = [3, 1, 4, 1]; a[2] = x; print(a[x + 1]); print(a[x]);"
    _, got = ran(source)
    assert "".join(got.printed) == "11"


def test_a_constant_string_is_held_when_read_in_several_places() -> None:
    cells = ", ".join(str(k * k % 101) for k in range(80))
    source = (
        X
        + f"let a = [{cells}]; print(a[x + 5]); print(' '); ".replace("'", '"')
        + 'if x > 0 then { print(a[x + 40]); } print(" "); print(a[x + 78]);'
    )
    text, got = ran(source)
    assert "".join(got.printed) == f"36 {41 * 41 % 101} {79 * 79 % 101}"
    assert text.count("\\u0024") <= 2 * text.count("set _s0")


MATCHES = [
    # What x is, and which arm runs.
    ("x - 1", "zero"),
    ("x", "one"),
    ("x + 2", "three"),
    ("x + 3", "other"),
    ("x - 2", "other"),
    ("x - 3000", "other"),
    ("x + 90000", "other"),
]


@pytest.mark.parametrize(("value", "arm"), MATCHES)
def test_a_match_on_an_unproven_integer(value: str, arm: str) -> None:
    source = (
        f'{X}match {value} {{ 0 => {{ print("zero"); }} 1 => {{ print("one"); }} '
        '2 => { print("two"); } 3 => { print("three"); } _ => { print("other"); } }'
    )
    text, got = ran(source)
    assert DISPATCH in text
    assert "".join(got.printed) == arm


def test_a_match_on_a_fraction_is_no_dispatch() -> None:
    # 1.5 equals no case, but ``read`` would truncate it to 1.
    source = (
        'let x = @thisx * 1.5; match x { 0 => { print("zero"); } '
        '1 => { print("one"); } 2 => { print("two"); } 3 => { print("three"); } '
        '_ => { print("other"); } }'
    )
    text, got = ran(source)
    assert DISPATCH not in text
    assert "".join(got.printed) == "other"


# A loop's test copied to its bottom jumps past a test already settled: into
# the middle of a dispatch, which has no lines. The compiler once printed 4001
# here.
STATES = """
let mut x = 1; let mut n = 0; let mut s = 0; let mut seed = 7;
while x != 0 do {
    if x == 1 then { s += 1; } else if x == 2 then { s += 10; }
    else if x == 3 then { s += 100; } else { s += 1000; }
    n += 1;
    seed = (seed * 31 + 11) % 101;
    x = seed % 5;
}
print(n); print(" "); print(s);
"""


@pytest.mark.parametrize("speed", [True, False])
def test_a_loop_test_on_the_dispatched_value(speed: bool) -> None:
    _, got = ran(STATES, CompileOptions(speed=speed))
    assert "".join(got.printed) == "5 1112"


def test_split_arrays_keep_what_is_used_after_the_arms() -> None:
    # ``old`` leaves its arm, and two arrays share an index.
    source = (
        "let mut a = [0, 0, 0, 0]; let mut b = [1, 1, 1, 1]; let mut s = 0; "
        "for k in 0..400 do { let i = (k * k + k) % 4; let old = a[i]; "
        "a[i] = old + b[i]; b[i] = (b[i] * 3 + k) % 50; s = (s + old * k) % 9973; } "
        'print(s); for i in 0..4 do { print(" "); print(a[i]); }'
    )
    a, b, s = [0] * 4, [1] * 4, 0
    for k in range(400):
        i = (k * k + k) % 4
        old = a[i]
        a[i] = old + b[i]
        b[i] = (b[i] * 3 + k) % 50
        s = (s + old * k) % 9973
    for memory in ((), ("cell1",)):
        _, got = ran(source, CompileOptions(memory=memory))
        assert "".join(got.printed) == " ".join(map(str, [s, *a]))


def test_an_unproven_index_is_not_split() -> None:
    source = (
        X + "let mut a = [0, 0, 0, 0]; a[x] += 5; a[x + 1] += 6; "
        "for i in 0..4 do { print(a[i]); } a[x + 3] += 1; print(9);"
    )
    _, got = ran(source)
    assert ("".join(got.printed), got.ending) == ("0560", "stop")


def test_a_key_known_at_compile_time_is_its_variable() -> None:
    # research/MINDCODE-TECHNIQUES.md A5.
    source = X + "let mut a = [x, 2, 3, 4, 5, 6, 7, 8, 9]; a[x + 3] = 7; print(a[0]);"
    program = planned(source, Options(prefer="keyed"))
    text = generate(program).text
    assert "print graphite-press" in text
    assert '@this "graphite-press"' not in text.split("set _decl 1")[1]
    got = emulated(program, text)
    assert got.printed == ["1"]
    assert same(got, reference(program))


def test_a_table_element_is_not_taken_for_a_variable_of_its_own() -> None:
    # A table call reaches ``_a0_<k>`` by name (STORAGE.md §5.7).
    source = (
        "func walk(n: number) -> number { let mut a = [n, n * 2, n * 3]; "
        "if n <= 0 then { 0 } else { let r = walk(n - 1); a[n % 3] += r; "
        "a[0] + a[1] + a[2] } } print(walk(4));"
    )
    for tables in ("full", "hybrid"):
        options = CompileOptions(tables=tables, speed=False)
        _, got = ran(source, options)
        assert "".join(got.printed) == "60"


def test_a_key_is_read_before_a_store_by_a_run_time_key() -> None:
    source = (
        X + "let mut a = [4, 2, 3, 4, 5, 6, 7, 8, 9]; a[0] = x * 4; let old = a[0]; "
        "a[x - 1] = 7; print(old); print(a[0]);"
    )
    program = planned(source, Options(prefer="keyed"))
    got = emulated(program, generate(program).text)
    assert "".join(got.printed) == "47"


def test_code_longer_than_the_game_takes_is_an_error(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    cells = ", ".join(str(k * k % 101) for k in range(300))
    source = f"{X}let a = [{cells}]; print(a[x + 5]);"
    assert len(compile_source(source).text) > 1000
    monkeypatch.setattr(emit, "CODE_MAX", 1000)
    with pytest.raises(CodegenError, match="characters of code"):
        compile_source(source)


@pytest.mark.parametrize(
    ("lines", "printed"),
    [
        (['read r "\\u0005\\u0007" 1', "print r"], "7"),
        (
            ['read r "\\u0005" 4', "jump 3 strictEqual r null", "print 1", "print 2"],
            "2",
        ),
        (["set r 0", "jump 3 strictEqual r null", "print 1", "print 2"], "12"),
        (["lookup item r 6", "sensor r r @id", "print r"], "6"),
        (["sensor r null @id", "jump 3 strictEqual r null", "print 1", "print 2"], "2"),
        (['read @counter "\\u0002\\u0003" 9', "stop", "print 1", "print 2"], ""),
        (['read @counter "\\u0002\\u0003" 1', "stop", "print 1", "print 2"], "2"),
    ],
)
def test_the_emulator_reads_strings_as_the_game_does(
    lines: list[str], printed: str
) -> None:
    program = planned("let a = 1;")
    assert program.storage is not None
    em = Emulator("\n".join(lines), content=program.storage.content)
    assert "".join(em.run().printed) == printed
