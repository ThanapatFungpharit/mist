"""The programs in examples/ compile, and run as planned."""

import re
from math import isqrt
from pathlib import Path

import pytest
from test_codegen import SETUPS, emulated, generate, planned, reference, same

from mist.codegen import LIMIT
from mist.codegen.emulate import Emulator, run_linked
from mist.compiler import compile_source
from mist.ir import lower_source
from mist.ir.interp import run
from mist.processors import IPT, Kind
from mist.storage.content import load

EXAMPLES = sorted((Path(__file__).parent.parent / "examples").glob("*.mist"))
# Programs on several processors (GRAMMAR.md D17) are checked apart, and so
# is the inter-processor pair in examples/11_inter_processor/, which only
# works with its other half.
PAIR_FOLDER = Path(__file__).parent.parent / "examples" / "11_inter_processor"
HELPERS = [p for p in EXAMPLES if "#[parallel(" in p.read_text()]
ONE = [p for p in EXAMPLES if p not in HELPERS]


def test_there_are_examples() -> None:
    assert len(EXAMPLES) == 10
    assert [p.stem for p in HELPERS] == ["10_helper_processors"]
    assert sorted(p.name for p in PAIR_FOLDER.glob("*.mist")) == [
        "boss.mist",
        "worker.mist",
    ]


@pytest.mark.parametrize("setup", range(len(SETUPS)))
@pytest.mark.parametrize("path", ONE, ids=lambda p: p.stem)
def test_an_example_behaves_as_planned(path: Path, setup: int) -> None:
    options, stack = SETUPS[setup]
    program = planned(path.read_text(), options, stack)
    output = generate(program)
    assert len(output.instructions) <= LIMIT
    assert same(emulated(program, output.text), reference(program))


@pytest.mark.parametrize("path", HELPERS, ids=lambda p: p.stem)
def test_an_example_on_helper_processors_prints_what_it_computes(path: Path) -> None:
    source = path.read_text()
    output = compile_source(source)
    assert output.helpers, "the example should move work to its helpers"
    content = dict(load("v8").categories)
    main = Emulator(
        output.text,
        content=content,
        restarts_at_zero=output.restarts_at_zero,
        ipt=IPT[output.processor or Kind.LOGIC],
    )
    helpers = {
        h.name: Emulator(
            o.text, content=content, restarts_at_zero=o.restarts_at_zero, ipt=h.ipt
        )
        for h, o in output.helpers
    }
    got = run_linked(main, helpers, steps=300_000)
    want = run(lower_source(source), mlog_print=True)
    assert same(got, want)
    assert got.ending == "end"
    if path.stem == "10_helper_processors":
        # The workloads, for limit 120 (checked against plain Python).
        assert "".join(got.printed) == (
            "Primes below 120: 30\nCollatz steps 1..40: 701"
            "\ngcd sum: 780\nDigit sums: 1988"
        )


def test_a_boss_and_a_worker_share_variables() -> None:
    """examples/11_inter_processor: the boss asks the worker, through exported and
    remote variables (MINDUSTRY.md W6, W7), and prints the answers."""
    boss = compile_source((PAIR_FOLDER / "boss.mist").read_text()).text
    worker = compile_source((PAIR_FOLDER / "worker.mist").read_text()).text
    content = dict(load("v8").categories)
    got = run_linked(
        Emulator(boss, content=content),
        {"processor2": Emulator(worker, content=content)},
        steps=300_000,
    )
    assert got.ending == "end"
    assert "".join(got.printed) == (
        "Primes below 100: 25\nBelow 300: 62\nBelow 1000: 168"
    )


def test_the_prime_sum_is_right() -> None:
    source = next(p for p in EXAMPLES if p.stem == "08_primes").read_text()
    # The example's own limit, so that it may be changed (keeping it odd).
    match = re.search(r"^let limit = (\d+);", source, re.MULTILINE)
    assert match is not None
    limit = int(match[1])
    primes = [
        n for n in range(2, limit + 1) if all(n % d for d in range(2, isqrt(n) + 1))
    ]
    program = planned(source)
    printed = "".join(reference(program).printed)
    assert printed == f"Primes up to {limit}: {len(primes)}\nSum: {sum(primes)}"


MATH = """
let x = @tick;
print(sin(x * 30)); print(cos(x * 90)); print(tan(x * 45)); print(sqrt(x * 16));
print(floor(x + 0.5)); print(ceil(x + 0.5)); print(abs(0 - x)); print(min(x, 3));
print(max(x, 3)); print(angle(0 - x, 0 - x)); print(hypot(x * 3, x * 4));
print(asin(x / 2)); print(acos(x / 2)); print(atan(x)); print(log(x)); print(log10(x * 100));
print(sqrt(0 - x)); print(floor(2.5) + ceil(2.5) + abs(-3) + min(1, 2) + max(1, 2));
"""


def test_math_functions_run_as_mlog_computes_them() -> None:
    program = planned(MATH)
    got = emulated(program, generate(program).text)
    assert same(got, reference(program))
    # Angles in degrees; within 1e-5 of an integer prints the integer.
    assert got.printed == (
        [
            "0.49999999999999994",
            "0",
            "1",
            "4",
            "1",
            "2",
            "1",
            "1",
            "3",
            "225",
            "5",
            "30",
            "60",
            "45",
            "0",
            "2",
            "null",
            "11",
        ]
    )
