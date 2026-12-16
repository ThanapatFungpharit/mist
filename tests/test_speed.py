"""Size-for-speed trades (DOCS §8.1): inlining every function, unrolling
loops with a constant trip count and duplicating joins that receive
constants. Each must keep what the program does, and run fewer
instructions."""

from pathlib import Path

import pytest
from test_behavior import PROGRAMS
from test_codegen import emulated, generate, planned, reference, same

from mist.calls import plan_calls, prepare_calls
from mist.codegen import LIMIT
from mist.codegen.emulate import Emulator
from mist.compiler import CompileOptions, compile_program
from mist.ir import lower_source
from mist.ir.nodes import Branch, Function, Program
from mist.ir.verify import verify
from mist.opt import optimize
from mist.opt.dom import Dominators, Loop, loops
from mist.opt.unroll import trip_count
from mist.storage import Options, StorageError, select_storage

ROOT = Path(__file__).parent.parent
EXAMPLES = sorted((ROOT / "examples").glob("*.mist")) + sorted(
    (ROOT / "bench").glob("*.mist")
)
MEMORY = {"08_primes": ("bank1",)}
STACKS = {"fib": "bank2"}


def fast(
    source: str, options: Options | None = None, stack: str | None = None
) -> Program:
    program = lower_source(source)
    optimize(program, check=True)
    prepare_calls(program, speed=True, unroll_budget=4000)
    verify(program)
    select_storage(program, options or Options())
    plan_calls(program, stack)
    return program


SOURCES = [*PROGRAMS, *(p.read_text() for p in EXAMPLES)]
NAMES = [f"p{n}" for n in range(len(PROGRAMS))] + [p.stem for p in EXAMPLES]


@pytest.mark.parametrize("source", SOURCES, ids=NAMES)
def test_trades_keep_what_the_program_does(source: str) -> None:
    name = NAMES[SOURCES.index(source)]
    options = Options(memory=MEMORY.get(name, ()))
    stack = STACKS.get(name)
    try:
        slow = planned(source, options, stack)
    except StorageError:
        pytest.skip("needs other storage")
    program = fast(source, options, stack)
    assert same(reference(program), reference(slow))
    output = generate(program, check_limit=False)
    if output.lines <= LIMIT:
        assert same(emulated(program, output.text), reference(slow))


def _main_loops(source: str) -> tuple[Function, Dominators, list[Loop]]:
    program = lower_source(source)
    optimize(program)
    f = program.main
    dom = Dominators(f)
    return f, dom, loops(dom)


@pytest.mark.parametrize(
    ("source", "trips"),
    [
        ("for i in 0..8 do { print(i); }", 8),
        ("for i in 3..1 do { print(i); }", None),
        ("for i in 0..2.5 do { print(i); }", 3),
        ("let mut i = 10; while i >= 0 do { print(i + 0); i -= 3; }", 4),
        ("let n = @tick; for i in 0..n do { print(i); }", None),
        ("for i in 0..1000 do { print(i); }", None),
    ],
)
def test_trip_counts(source: str, trips: int | None) -> None:
    f, dom, found = _main_loops(source)
    got = [trip_count(loop, dom, f) for loop in found]
    assert (got[0] if got else None) == trips


def test_unrolling_folds_a_loop_over_an_array() -> None:
    source = (
        "let mut a = [0; 8]; for i in 0..8 do { a[i] = i * 3 + 1; } "
        "let mut t = 0; for r in 0..5 do { for i in 0..8 do { t += a[i] * r; } } "
        "print(t);"
    )
    program = fast(source)
    output = generate(program)
    assert output.text == "print 920\n"


def test_unrolling_keeps_break_and_continue() -> None:
    source = (
        "let x = @tick; let mut s = 0; for i in 0..10 do { "
        "if i == x + 5 then { break; } if i % 2 == 0 then { continue; } s += i; } "
        "print(s);"
    )
    program = fast(source)
    assert not any(
        isinstance(b.terminator, Branch) and b in loop.blocks
        for loop in loops(Dominators(program.main))
        for b in program.main.blocks
    )
    slow = planned(source)
    assert same(reference(program), reference(slow))
    output = generate(program)
    assert same(emulated(program, output.text), reference(slow))


@pytest.mark.parametrize(
    ("source", "printed"),
    [
        # Used past the block right after the loop (OPTIMIZE.md O12).
        (
            (
                "let mut a = [0; 4]; let n = @links + 35; let mut at = -1; "
                "for i in 0..4 do { a[i] = (n * (i + 3)) % 11; } "
                "for i in 0..4 do { if a[i] == 1 then { at = i; } } "
                'if at >= 0 then { print("at "); print(at); } else { print("none"); } '
                'print(" "); print(at * 2);'
            ),
            "at 1 2",
        ),
        # A break that does something first joins the loop's normal end.
        (
            (
                "let n = @links + 35; let mut at = -1; let mut t = 0; "
                "for i in 0..6 do { t += i * n; if t > 100 then { at = i; break; } } "
                "if n > 5 then { print(t); } print(at);"
            ),
            "1082",
        ),
        # The same, with a value of each kind of exit used in a later loop.
        (
            (
                "let n = @links + 35; let mut s = 0; for r in 0..n do { let mut t = r; "
                "for i in 0..5 do { t += i; if t == 20 then { t = 1; break; } "
                "if t > 30 then { t -= 30; break; } } "
                "if t % 2 == 0 then { s += t; } else { s -= 1; } } print(s);"
            ),
            "140",
        ),
    ],
)
def test_values_leave_an_unrolled_loop(source: str, printed: str) -> None:
    program = fast(source)
    assert len(loops(Dominators(program.main))) == source.count("0..n")
    assert "".join(reference(program).printed) == printed
    assert "".join(emulated(program, generate(program).text).printed) == printed


def test_duplicated_joins_make_indices_constant() -> None:
    source = (
        "func pick(x: number) -> number { if x % 3 == 0 then { 2 } "
        "else if x % 2 == 0 then { 1 } else { 0 } } "
        "let mut c = [0; 3]; let n = @tick + 20; let mut i = 0; "
        "while i < n do { c[pick(i)] += 1; i += 1; } "
        "print(c[0]); print(c[1]); print(c[2]);"
    )
    program = fast(source)
    output = generate(program)
    # Each element is a variable of its own: no lookup, no memory.
    assert "lookup" not in output.text and "read" not in output.text
    slow = planned(source)
    assert same(emulated(program, output.text), reference(slow))


def test_the_compiler_backs_off_to_fit() -> None:
    # Unrolled fully this would need some 4000 lines.
    source = (
        "let x = @tick; let mut s = 0; "
        "for i in 0..200 do { s += (x + i) * (x - i) % 7 + i / (x + 1); } print(s);"
    )
    program, output = compile_program(source)
    assert output.lines <= LIMIT
    slow = planned(source)
    assert same(emulated(program, output.text), reference(slow))


def test_speed_runs_fewer_instructions() -> None:
    source = (ROOT / "bench" / "calls.mist").read_text()
    counts = []
    for speed in (False, True):
        program, output = compile_program(source, CompileOptions(speed=speed))
        from test_codegen import builtins

        from mist.codegen.emulate import Emulator

        assert program.storage is not None
        em = Emulator(
            output.text,
            content=program.storage.content,
            builtins=builtins(program),
            keeps_object=program.storage.keeps_object,
            restarts_at_zero=output.restarts_at_zero,
        )
        em.run()
        counts.append(em.executed)
    assert counts[1] < counts[0]


def test_strip_mining_splits_a_loop_entered_by_an_unrolled_if() -> None:
    """The sieve's last unrolled iteration is an ``if`` with no ``else``
    that falls into the print loop, which then has two edges in. Each goes
    to the outer header, so the loop is split and its ``idiv`` runs once a
    word, not once an element (STORAGE.md §5.6)."""
    from dataclasses import replace

    from test_codegen import executed_lines

    source = (
        "let mut a = [false; 600]; "
        "for i in 2..sqrt(600) do { if a[i] then { continue; } "
        "let mut j = i * i; while j < 600 do { a[j] = true; j += i; } } "
        'for i in 2..600 do { if not a[i] then { print(i); print(" "); } }'
    )
    primes = [n for n in range(2, 600) if all(n % d for d in range(2, n))]
    expected = "".join(f"{n} " for n in primes)
    idiv_counts = []
    for strip in (True, False):
        program = fast(source, replace(Options(pack=True), strip_mine=strip))
        text = generate(program).text
        assert "".join(map(str, emulated(program, text).printed)) == expected
        idiv_counts.append(executed_lines(program, text)["op idiv"])
    # The print loop's 598 elements share 12 words.
    assert idiv_counts[0] < idiv_counts[1] - 500


@pytest.mark.parametrize(
    ("source", "printed"),
    [
        # gcd(3600, 96): two names that trade places (OPTIMIZE.md O19).
        (
            (
                "let n = @links; let mut a = n * 3600; let mut b = n * 96; "
                "while b != 0 do { let t = a % b; a = b; b = t; } print(a);"
            ),
            "48",
        ),
        # Three in turn; the loop may end in any of the copies.
        (
            (
                "let n = @links + 10; let mut a = 0; let mut b = 0; let mut c = 1; "
                "for i in 0..n do { let t = a + b + c; a = b; b = c; c = t; } "
                'print(a); print(" "); print(b); print(" "); print(c);'
            ),
            "149 274 504",
        ),
        # A swap, with a way out in the middle.
        (
            (
                "let n = @links * 7; let mut a = n; let mut b = n + 1; let mut s = 0; "
                "while true do { s = s * 2 + a; if s > 500 then { break; } "
                'let t = a; a = b; b = t; } print(s); print(" "); print(a);'
            ),
            "931 7",
        ),
    ],
)
def test_a_loop_that_shifts_its_values_copies_none(source: str, printed: str) -> None:
    program = fast(source)
    output = generate(program)
    assert "".join(reference(program).printed) == printed
    moved = 0

    class Counting(Emulator):
        def execute(self, t: list[str]) -> str | None:
            nonlocal moved
            moved += t[0] == "set" and t[2].startswith("_v")
            return super().execute(t)

    counting = Counting(output.text, builtins={"links": 1.0})
    assert "".join(counting.run().printed) == printed
    # At most the copies of one way out, whatever the number of passes.
    assert moved <= 3
