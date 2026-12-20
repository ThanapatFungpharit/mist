"""Bounds checks: left out in ``unsafe`` blocks (SEMANTICS.md S20), proven one
side at a time (OPTIMIZE.md O20), done by jump tables (STORAGE.md M10); and
``select`` (CODEGEN.md G17). What each program prints is written out or worked
out in Python, as the interpreter and the compiler share their lowering."""

import random
import re
from pathlib import Path

import pytest
from test_checker import errors
from test_codegen import emulated, generate, planned
from test_remote import chain

from mist.codegen import emit, post
from mist.codegen.emulate import Emulator
from mist.compiler import CompileOptions, compile_program
from mist.diagnostics import SourceErrors
from mist.ir import lower_source
from mist.ir.interp import Outcome, run
from mist.ir.nodes import Elem, Value
from mist.ir.printer import print_program
from mist.opt import optimize
from mist.syntax import parse
from mist.syntax.ast import ExprStmt
from mist.syntax.printer import sexpr
from mist.syntax.tokens import MistSyntaxError

CHECK = re.compile(r"jump \d+ (lessThanEq \S+ -1|greaterThanEq \S+ \d+)$")


def text_of(source: str) -> str:
    return generate(planned(source)).text


def checks(source: str) -> list[str]:
    """The sides of bounds checks ``source`` runs, in order."""
    return checks_in(text_of(source))


def checks_in(text: str) -> list[str]:
    lines = text.splitlines()
    found = [x.split() for x in lines if CHECK.match(x)]
    return [x[2] for x in found if lines[int(x[1])] == "stop"]


def behaves(
    source: str, time: float = 1.0, options: CompileOptions | None = None
) -> Outcome:
    """The run of the compiled program with ``@time`` as given."""
    program, output = compile_program(source, options)
    assert program.storage is not None
    return Emulator(
        output.text,
        content=program.storage.content,
        builtins={"time": time},
        keeps_object=program.storage.keeps_object,
        restarts_at_zero=output.restarts_at_zero,
    ).run()


def printed(source: str, time: float = 1.0) -> str:
    out = behaves(source, time)
    assert out.ending == "end"
    return "".join(out.printed)


# unsafe blocks (GRAMMAR.md D18, SEMANTICS.md S20).

UNKNOWN = "let mut a = [10, 20, 30]; let i = @time; "


def test_an_unsafe_block_checks_no_index() -> None:
    assert checks(UNKNOWN + "a[i] = 7; print(a[0]);") != []
    source = UNKNOWN + "unsafe { a[i] = 7; } print(a[0]); print(a[1]);"
    assert checks(source) == []
    assert printed(source) == "107"


def test_an_unsafe_block_has_a_value() -> None:
    assert printed(UNKNOWN + "let x = unsafe { a[i] }; print(x + 1);") == "21"
    assert printed(UNKNOWN + "print(1 + unsafe { let j = i + 1; a[j] });") == "31"


def test_blocks_inside_an_unsafe_block_are_unsafe() -> None:
    source = UNKNOWN + (
        "let mut s = 0; unsafe { while s < 40 do { if s >= 0 then "
        "{ s += a[i]; } } } print(s);"
    )
    assert checks(source) == []
    assert printed(source) == "40"


def test_checks_outside_an_unsafe_block_stay() -> None:
    # Before it, after it, and in a function it calls.
    after = UNKNOWN + "unsafe { a[i] = 1; } a[i] += 2; print(a[1]);"
    assert len(checks(after)) >= 1
    assert printed(after) == "3"
    assert behaves(after, 3).ending == "stop"
    called = (
        "func at(a: &Array<number, 3>, i: number) -> number { a[i] } "
        + UNKNOWN
        + "a[i % 3] = 5; print(unsafe { at(&a, i) });"
    )
    assert printed(called) == "5"
    assert behaves(called, 5).ending == "stop"


def test_an_unsafe_access_is_not_a_proof() -> None:
    # GVN may not let the unsafe element stand for the checked one.
    source = UNKNOWN + "let x = unsafe { a[i] }; let y = a[i]; print(x + y);"
    assert len(checks(source)) == 2
    assert behaves(source, 4).ending == "stop"
    assert printed(source) == "40"


def test_an_unsafe_block_still_checks_everything_else() -> None:
    assert errors("let a = [1, 2]; print(unsafe { a[2] });") == [
        "index 2 is out of range for Array<number, 2> (valid: 0 to 1)"
    ]
    assert errors("let x = unsafe { 1 }; unsafe { x = 2; }") != []
    assert errors('let mut x = 1; unsafe { x = "a"; }') != []


def test_unsafe_is_a_keyword_before_a_block_only() -> None:
    for source in ("let unsafe = 1;", "unsafe print(1);", "unsafe func f() { }"):
        with pytest.raises(MistSyntaxError):
            parse(source)
    statement = parse("unsafe { print(1); }").body[0]
    assert isinstance(statement, ExprStmt)
    assert sexpr(statement.expr).startswith("(unsafe")


def test_the_ir_marks_unsafe_elements() -> None:
    program = lower_source(UNKNOWN + "print(unsafe { a[i] }); print(a[i]);")
    marks = [
        i.unsafe
        for b in program.main.blocks
        for i in b.instrs
        if isinstance(i, Elem) and isinstance(i.indices[0], Value)
    ]
    assert marks == [True, False]
    assert print_program(program).count(" unsafe") == 1


def test_an_unsafe_sub_array_is_copied_without_checks() -> None:
    source = (
        "func last(r: &Array<number, 2>) -> number {{ r[1] }} "
        "let mut m = [[1, 2], [3, 4]]; let i = @time; m[@links % 2][0] = 9; {}"
    )
    assert printed(source.format("print(unsafe { last(&m[i]) });")) == "4"
    assert behaves(source.format("print(last(&m[i]));"), 2).ending == "stop"


# The whole program, with --unsafe (SEMANTICS.md S20).

EVERYWHERE = (
    "func at(a: &Array<number, 3>, i: number) -> number { a[i] } "
    + UNKNOWN
    + "a[i] += 5; print(at(&a, i)); print(a[0]);"
)


def test_the_unsafe_option_covers_the_program_and_its_functions() -> None:
    program = lower_source(EVERYWHERE, unsafe=True)
    for f in (program.main, program.functions["at"]):
        found = [
            i
            for b in f.blocks
            for i in b.instrs
            if isinstance(i, Elem) and isinstance(i.indices[0], Value)
        ]
        assert found and all(i.unsafe and not i.checked for i in found)
    for speed in (True, False):
        safe = CompileOptions(speed=speed)
        unsafe = CompileOptions(speed=speed, unsafe=True)
        assert behaves(EVERYWHERE, 3, safe).ending == "stop"
        assert checks_in(compile_program(EVERYWHERE, unsafe)[1].text) == []
        out = behaves(EVERYWHERE, 1, unsafe)
        assert (out.ending, "".join(out.printed)) == ("end", "2510")


def test_the_unsafe_option_covers_helper_processors(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    # Two functions that don't fit one processor together.
    monkeypatch.setattr(emit, "LIMIT", 180)
    source = "#[parallel(logic = 2)]\n" + chain(2).replace(
        "a }", "let mut t = [1, 2, 3]; t[a % 5] = a; t[a * 7 % 4] }"
    )
    for unsafe in (False, True):
        options = CompileOptions(speed=False, unsafe=unsafe)
        output = compile_program(source, options)[1]
        assert output.helpers
        # A failed check there tells the program before it stops.
        for _, o in output.helpers:
            assert ("set mistcall -1\nstop" in o.text) != unsafe


def test_the_unsafe_option_still_checks_everything_else() -> None:
    with pytest.raises(SourceErrors, match="index 2 is out of range"):
        compile_program("let a = [1, 2]; print(a[2]);", CompileOptions(unsafe=True))


def test_the_unsafe_flag(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    from mist import main

    source = tmp_path / "a.mist"
    source.write_text(EVERYWHERE)
    # Without speed trades: a jump table would test the index for nothing (M10).
    assert main([str(source), "--no-speed-trades"]) == 0
    assert checks_in(capsys.readouterr().out) != []
    assert main([str(source), "--no-speed-trades", "--unsafe"]) == 0
    assert checks_in(capsys.readouterr().out) == []


# One side at a time (OPTIMIZE.md O20).


@pytest.mark.parametrize(
    ("body", "sides"),
    [
        ("print(a[i]);", ["lessThanEq", "greaterThanEq"]),
        ("if i >= 0 then { print(a[i]); }", ["greaterThanEq"]),
        ("if i < 3 then { print(a[i]); }", ["lessThanEq"]),
        ("if i >= 0 and i < 3 then { print(a[i]); }", []),
        ("if i <= 3 and i >= 0 then { print(a[i]); }", ["greaterThanEq"]),
        ("print(a[abs(i) % 3]);", []),
        ("if i >= j then { print(a[i - j]); }", ["greaterThanEq"]),
        ("if i > j then { print(a[j - i]); }", ["lessThanEq", "greaterThanEq"]),
    ],
)
def test_only_unproven_sides_are_tested(body: str, sides: list[str]) -> None:
    # Values loaded from an array may be null: no range, yet the tests hold
    # for the number each reads as.
    setup = (
        "let mut a = [1, 2, 3]; a[@links % 3] = 4; let mut v = [0; 4]; v[@links % 4] = 2; "
        "let i = v[@links * 3 % 4]; let j = v[@links * 7 % 4]; "
    )
    assert checks(setup + body) == sides


def test_a_later_check_stands_for_an_earlier_one() -> None:
    both = UNKNOWN + "a[@links % 3] = 4; let s = a[i - 1] + a[i]; print(s);"
    # 0 <= i - 1 and i < 3: the other two follow.
    assert sorted(checks(both)) == ["greaterThanEq", "lessThanEq"]
    for time, ending in [(0, "stop"), (1, "end"), (2, "end"), (3, "stop")]:
        assert behaves(both, time).ending == ending
    # Something seen in between keeps the first check where it is.
    seen = UNKNOWN + 'print(a[i - 1]); print(" "); print(a[i]);'
    assert "".join(behaves(seen, 3).printed) == "30 "
    assert behaves(seen, 3).ending == "stop"


def test_checks_of_the_same_index_dont_both_go() -> None:
    # Each implies the other, so one of them has to stay.
    for other in ("a[i]", "b[i]", "a[i + 0]"):
        source = (
            UNKNOWN
            + f"let mut b = [4, 5, 6]; b[i % 3] = 8; let s = a[i] + {other}; print(s);"
        )
        assert behaves(source, 3).ending == "stop"
        assert behaves(source, -1).ending == "stop"
        assert behaves(source, 1).ending == "end"


def test_a_function_of_one_value_bounds_itself() -> None:
    # `abs(w) < 3` after a test of `floor(w)`: facts about one-argument
    # operations once crashed range analysis.
    source = (
        "let mut a = [0; 9]; let w = @time * 0.5; let x = floor(w); "
        "if x <= 4 then { if abs(w) < 3 then { a[w] = 1; } } print(a[x % 9]);"
    )
    assert printed(source, 5) == "1"


# Jump tables that check the bounds (STORAGE.md M10).

TALLY = (
    "let mut a = [0; {n}]; for k in 0..{n} do {{ a[k] = k * k % 7; }} "
    "let mut i = @time; let mut t = 0; "
    "while t < 200 do {{ a[i] += t; i = (i * 5 + 3) % {n}; t += 1; }} "
    'for k in 0..{n} do {{ print(a[k]); print(" "); }}'
)


@pytest.mark.parametrize("n", [12, 20])
@pytest.mark.parametrize("time", [0.0, 3.0, 7.5])
def test_a_table_updates_the_right_element(n: int, time: float) -> None:
    source = TALLY.format(n=n)
    a = [k * k % 7 for k in range(n)]
    i: float = time
    for t in range(200):
        a[int(i)] += t
        i = (i * 5 + 3) % n
    _, output = compile_program(source)
    assert "read @counter" in output.text
    assert printed(source, time) == "".join(f"{x} " for x in a)


@pytest.mark.parametrize("time", [-1.0, -7.0, 12.0, 13.5, 4000.0])
def test_a_table_stops_out_of_range(time: float) -> None:
    out = behaves(TALLY.format(n=12), time)
    assert (out.ending, out.printed) == ("stop", [])


def test_a_table_truncates_a_small_negative_index_to_zero() -> None:
    # (IR.md §4.2)
    first = "let mut a = [5; 12]; let i = @time; let mut t = 0; " + (
        "while t < 50 do { a[i] += t; t += 1; } print(a[0]);"
    )
    assert printed(first, -0.5) == printed(first, 0) == str(5 + sum(range(50)))


def test_a_table_truncates_the_index_and_nothing_else() -> None:
    source = (
        "let mut a = [4; 5]; let w = @time * 0.5; "
        "for q in 0..5 do { a[q] = (q * 7 + @time) % 11; } a[w] += w; print(a[2]);"
    )
    assert printed(source, 5) == str((2 * 7 + 5) % 11 + 2.5)


def test_the_index_of_a_table_may_come_out_of_another() -> None:
    # Splitting the first access renames what it loads: the second's index.
    source = (
        "let mut a = [0; 12]; let mut b = [0; 12]; "
        "for k in 0..12 do { b[k] = k; } let i = @time; let mut t = 0; "
        "while t < i * 10 do { let x = t * 3 + i; a[(x + 1) % 12] += 1; "
        "let j = a[(x + 1) % 12]; if t % 2 == 0 then { b[j] += t; } t += 1; } "
        'for k in 0..12 do { print(b[k]); print(" "); }'
    )
    a, b = [0] * 12, list(range(12))
    for t in range(40):
        k = (t * 3 + 4 + 1) % 12
        a[k] += 1
        if t % 2 == 0:
            b[a[k]] += t
    assert compile_program(source)[1].text.count("read @counter") >= 1
    assert printed(source, 4) == "".join(f"{x} " for x in b)


def test_a_table_makes_the_program_faster() -> None:
    source = TALLY.format(n=12)
    fast = compile_program(source)[1].estimate
    plain = compile_program(source, CompileOptions(speed=False))[1].estimate
    assert fast < plain


# Each arm of a table can end with the block's branch (STORAGE.md M10).

EXTREMES = (
    "let mut a = [0; {n}]; for k in 0..{n} do {{ a[k] = (k * 37 + @time) % 23; }} "
    "let mut t = 0; while t < 40 do {{ let mut most = 0; let mut least = 0; "
    "for k in 1..{n} do {{ if a[k] > a[most] then {{ most = k; }} "
    "if a[k] < a[least] then {{ least = k; }} }} "
    "a[most] -= 2; a[least] += 1; t += 1; }} "
    'for k in 0..{n} do {{ print(a[k]); print(" "); }}'
)


@pytest.mark.parametrize("n", [3, 6, 10])
@pytest.mark.parametrize("time", [0.0, 5.0])
def test_the_arms_of_a_table_test_the_element(n: int, time: float) -> None:
    a = [(k * 37 + int(time)) % 23 for k in range(n)]
    for _ in range(40):
        most, least = a.index(max(a)), a.index(min(a))
        a[most] -= 2
        a[least] += 1
    source = EXTREMES.format(n=n)
    _, output = compile_program(source)
    # With 3 elements, copies of the code know each index instead.
    assert n == 3 or "read @counter" in output.text
    assert printed(source, time) == "".join(f"{x} " for x in a)


def test_the_arms_of_a_table_branch_to_different_blocks() -> None:
    # The loaded value, the index and a fraction go on past the branch.
    source = (
        "let mut a = [0; 12]; for k in 0..12 do { a[k] = k * 5 % 12; } "
        "let mut i = @time; let mut s = 0; let mut t = 0; while t < 60 do { "
        "if a[i] > 6 then { a[i] -= 3; s += i; } else { a[i] += 2; s -= t; } "
        'i = (i * 5 + 3) % 12; t += 1; } print(s); print(" "); '
        'for k in 0..12 do { print(a[k]); print(" "); }'
    )
    for time in (0.0, 3.0, 7.5):
        a, s = [k * 5 % 12 for k in range(12)], 0.0
        i = time
        for t in range(60):
            if a[int(i)] > 6:
                a[int(i)] -= 3
                s += i
            else:
                a[int(i)] += 2
                s -= t
            i = (i * 5 + 3) % 12
        want = " ".join(f"{x:g}" for x in [s, *a]) + " "
        assert printed(source, time) == want


@pytest.mark.parametrize("time", [-1.0, 12.0, 4000.0])
def test_a_table_that_branches_stops_out_of_range(time: float) -> None:
    source = (
        "let mut a = [4; 12]; let mut i = @time; let mut s = 0; let mut t = 0; "
        "while t < 50 do { if a[i] > t then { s += 1; } a[(t * 5) % 12] = t; "
        "i = (i * 5 + 3) % 12; t += 1; } print(s);"
    )
    out = behaves(source, time)
    assert (out.ending, out.printed) == ("stop", [])


# select (CODEGEN.md G17).

LOOP = "let mut s = 0; for i in 0..floor(@time) * 9 do {{ {} }} print(s);"


@pytest.mark.parametrize(
    ("body", "time", "want"),
    [
        ("if i % 4 > s % 5 then { s = i; }", 3.0, None),
        ("let v = if s > i * 3 then { i } else { s }; s = v + 2;", 2.0, None),
    ],
)
def test_select_chooses_a_value(body: str, time: float, want: int | None) -> None:
    source = LOOP.format(body)
    program, output = compile_program(source)
    assert "select " in output.text
    # Only build 160 has it, so the program is guarded (G9).
    assert "@blockCount" in output.text.splitlines()[1]
    assert printed(source, time) == str(
        _worked_out(body, time) if want is None else want
    )
    assert program.storage is not None


def _worked_out(body: str, time: float) -> int:
    s = 0
    for i in range(int(time) * 9):
        if body.startswith("if"):
            s = i if i % 4 > s % 5 else s
        else:
            s = (i if s > i * 3 else s) + 2
    return s


def test_a_program_that_runs_straight_through_gets_no_guard() -> None:
    # One `select` saves at most a step; the guard costs one.
    text = text_of("let x = @time; let y = if x > 3 then { 1 } else { x }; print(y);")
    assert "@blockCount" not in text and "select" not in text


def test_arms_that_do_more_than_set_variables_keep_their_jump() -> None:
    text = text_of(LOOP.format("if i > 4 then { print(i); s = i; }"))
    assert "select" not in text


CACHE = """
let mut key = [-1; 8];
let mut used = [0; 8];
let mut hits = 0;
let mut x = floor(@time);
for t in 1..400 do {
    x = (x * 1103 + 12345) % 65536;
    let k = x % 14;
    let mut at = -1;
    let mut oldest = 0;
    for i in 0..8 do {
        if key[i] == k then { at = i; }
        if used[i] < used[oldest] then { oldest = i; }
    }
    if at >= 0 then { hits += 1; } else { at = oldest; key[at] = k; }
    used[at] = t;
}
print(hits);
"""
"""An 8-entry cache, as `lru-cache` in research/mindcode-bench: worked out
in Python, it has 242 hits with a seed of 36."""


def test_both_ways_the_same_value_is_a_set() -> None:
    lines = text_of(CACHE).splitlines()
    same = [
        x for x in lines if x.startswith("select ") and len(set(x.split()[-2:])) == 1
    ]
    assert same == []
    assert printed(CACHE, 36) == "242"


def test_copies_are_read_through_past_jumps(monkeypatch: pytest.MonkeyPatch) -> None:
    # The cache loads `used[i]` before a table and reads it in each arm (G10).
    def steps() -> int:
        program, output = compile_program(CACHE)
        assert program.storage is not None
        e = Emulator(
            output.text,
            content=program.storage.content,
            builtins={"time": 36},
            keeps_object=program.storage.keeps_object,
            restarts_at_zero=output.restarts_at_zero,
        )
        assert "".join(e.run().printed) == "242"
        return e.executed

    fewer = steps()
    monkeypatch.setattr(post, "_global_copies", lambda view: False)
    assert fewer < steps() * 0.95


# Random programs: the unoptimized IR in the interpreter and the compiled MLOG
# print and stop alike. `@time` is 1 in both, hidden from the optimizer.


def _expr(r: random.Random, names: list[str], depth: int = 0) -> str:
    if depth > 2 or r.random() < 0.35:
        if r.random() < 0.75:
            return r.choice(names)
        return r.choice(["0", "1", "2", "3", "5", "7", "0.5"])
    a, b = _expr(r, names, depth + 1), _expr(r, names, depth + 1)
    return r.choice(
        [
            f"({a} + {b})",
            f"({a} - {b})",
            f"min({a}, {b})",
            f"max({a}, {b})",
            f"abs({a})",
            f"floor({a})",
            f"({a} % {r.choice(['3', '5', '2.5'])})",
        ]
    )


def _random_program(seed: int) -> str:
    r = random.Random(seed)
    names = ["u", "v", "w"]
    k = r.choice([1, 2, 3, 5, 8])
    setup = (
        f"let mut a = [1; {r.choice([3, 6, 9])}]; let mut b = [2; 12]; let mut s = 0; "
        f"let mut u = @time * {k}; let mut v = u - 2; let mut w = u * 0.5;"
    )
    out = [setup]
    for _ in range(r.randint(4, 8)):
        array, i, x = r.choice("ab"), _expr(r, names), _expr(r, names, 2)
        name, c = r.choice(names), r.choice(["<", "<=", ">", ">="])
        test = f"{_expr(r, names, 2)} {c} {_expr(r, names, 2)}"
        out.append(
            r.choice(
                [
                    f"{array}[{i}] += {x};",
                    f"s += {array}[{i}];",
                    f"if {test} then {{ {array}[{i}] = {x}; }}",
                    f"if {test} then {{ {name} = {x}; }}",
                    f"for q in 0..min({x}, 6) do {{ {array}[{i}] += q; s += b[q]; }}",
                    "print(s);",
                ]
            )
        )
    return (
        " ".join(out) + " print(s); print(a[0]); print(a[2]); print(b[1]); print(b[5]);"
    )


@pytest.mark.parametrize("start", range(0, 160, 20))
def test_random_indices_stop_where_they_should(start: int) -> None:
    endings = set()
    for seed in range(start, start + 20):
        source = _random_program(seed)
        try:
            program = lower_source(source)
        except SourceErrors:
            continue  # a constant index out of range
        want = run(program, mlog_print=True)
        got = behaves(source)
        assert got.ending == want.ending, source
        assert "".join(got.printed) == "".join(want.printed), source
        endings.add(want.ending)
    assert endings == {"end", "stop"}


def test_optimizing_twice_keeps_the_checks_left() -> None:
    program = lower_source(UNKNOWN + "print(a[i - 1] + a[i]);")
    optimize(program)
    once = print_program(program)
    optimize(program)
    assert print_program(program) == once


def test_unsafe_runs_fewer_instructions() -> None:
    source = UNKNOWN + "let mut t = 0; while t < 50 do { %s t += 1; } print(a[1]);"
    safe = planned(source % "a[(i + t) % 4 - 1] += 1;")
    quick = planned(source % "unsafe { a[(i + t) % 4 - 1] += 1; }")
    assert generate(quick).estimate < generate(safe).estimate
    assert emulated(safe, generate(safe).text).ending == "stop"
