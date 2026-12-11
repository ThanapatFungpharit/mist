"""The programs in examples/ compile, and run as planned."""

import re
from math import isqrt
from pathlib import Path

import pytest
from test_codegen import SETUPS, emulated, generate, planned, reference, same

from mist.codegen import LIMIT

EXAMPLES = sorted((Path(__file__).parent.parent / "examples").glob("*.mist"))


def test_there_are_examples() -> None:
    assert len(EXAMPLES) == 9


@pytest.mark.parametrize("setup", range(len(SETUPS)))
@pytest.mark.parametrize("path", EXAMPLES, ids=lambda p: p.stem)
def test_an_example_behaves_as_planned(path: Path, setup: int) -> None:
    options, stack = SETUPS[setup]
    program = planned(path.read_text(), options, stack)
    output = generate(program)
    assert len(output.instructions) <= LIMIT
    assert same(emulated(program, output.text), reference(program))


def test_the_prime_sum_is_right() -> None:
    source = next(p for p in EXAMPLES if p.stem == "8_primes").read_text()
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
print(max(x, 3)); print(angle(0 - x, 0 - x)); print(len(x * 3, x * 4));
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
