"""The static estimate of how often blocks run (CODEGEN.md G11)."""

from __future__ import annotations

import random

import pytest
from test_behavior import PROGRAMS
from test_codegen import JOINS, generate, planned

from mist.instructions.operands import Label
from mist.ir import lower_source
from mist.ir.nodes import Block, Branch, Call, Program
from mist.opt import optimize
from mist.opt.freq import (
    LOOP_EXIT_STAY,
    LOOP_TRIPS,
    program_frequencies,
    solve_linear,
)


def optimized(source: str) -> Program:
    program = lower_source(source)
    optimize(program)
    return program


def headers(program: Program, name: str = "") -> list[tuple[Block, float]]:
    """The blocks of a function that end in a branch, with their frequency."""
    f = program.main if name == "" else program.functions[name]
    _, per = program_frequencies(program)
    freq, _ = per[name]
    return [(b, freq[b]) for b in f.blocks if isinstance(b.terminator, Branch)]


def test_a_loop_of_known_trips_runs_its_header_once_more() -> None:
    program = optimized("let t = @tick; for i in 0..4 do { print(i * t); }")
    ((_, header),) = headers(program)
    assert header == pytest.approx(5)


def test_a_loop_of_unknown_trips_runs_ten_times() -> None:
    program = optimized("for i in 0..@links do { print(i); }")
    ((_, header),) = headers(program)
    assert header == pytest.approx(LOOP_TRIPS + 1)


def test_an_if_takes_each_side_half_the_time() -> None:
    program = optimized(
        "let x = rand(1); if x < 0.5 then { print(1); } else { print(2); }"
    )
    _, per = program_frequencies(program)
    freq, probs = per[""]
    (b,) = [b for b in program.main.blocks if isinstance(b.terminator, Branch)]
    assert sorted(probs[b].values()) == pytest.approx([0.5, 0.5])
    t = b.terminator
    assert isinstance(t, Branch)
    assert freq[t.then.target] == pytest.approx(0.5)


def test_a_break_leaves_less_often_than_the_test() -> None:
    program = optimized(
        "let mut i = 0; while i < @links do { if rand(1) < 0.1 then { break; } i += 1; }"
    )
    _, per = program_frequencies(program)
    _, probs = per[""]
    chances = sorted(p for b in program.main.blocks for p in probs[b].values())
    assert pytest.approx(1 - LOOP_EXIT_STAY) in chances


def test_a_function_runs_as_often_as_its_calls() -> None:
    program = optimized(
        "func f(x: number) { print(x); print(x * 2); } "
        "let t = @tick; for i in 0..4 do { f(i * t); }"
    )
    runs, _ = program_frequencies(program)
    calls = [i for b in program.main.blocks for i in b.instrs if isinstance(i, Call)]
    assert calls
    assert runs["f"] == pytest.approx(4)


def test_a_recursive_function_runs_ten_times_its_outside_calls() -> None:
    program = optimized(
        "func fib(n: number) -> number { if n < 2 then { n } else "
        "{ fib(n - 1) + fib(n - 2) } } print(fib(@links));"
    )
    runs, _ = program_frequencies(program)
    assert runs["fib"] == pytest.approx(LOOP_TRIPS)


@pytest.mark.parametrize("source", [JOINS, *PROGRAMS[:12]])
def test_a_copy_never_raises_the_estimate(
    source: str, monkeypatch: pytest.MonkeyPatch
) -> None:
    # Tail duplication keeps the weights true (G11): a copy saves its jump
    # or nothing, however the weights were made.
    from mist.codegen import post

    real = post._apply
    steps: list[tuple[float, float]] = []

    def checked(
        view: post._View,
        chosen: tuple[post._Candidate, ...],
        weights: dict[Label, float],
    ) -> list[post.Item]:
        before = post._score(view.items, weights)[0]
        new = real(view, chosen, weights)
        steps.append((before, post._score(new, weights)[0]))
        return new

    monkeypatch.setattr(post, "_apply", checked)
    generate(planned(source))
    assert all(after <= before + 1e-9 for before, after in steps)


def _dense(inner: list[list[float]], outside: list[float]) -> list[float]:
    """Elimination on full rows, which ``solve_sparse`` must match exactly."""
    k = len(outside)
    a = [
        [(1.0 if i == j else 0.0) - inner[j][i] for j in range(k)] + [outside[i]]
        for i in range(k)
    ]
    for c in range(k):
        pivot = max(range(c, k), key=lambda i: abs(a[i][c]))
        a[c], a[pivot] = a[pivot], a[c]
        if abs(a[c][c]) < 1e-12:
            continue
        for i in range(k):
            if i != c and a[i][c]:
                f = a[i][c] / a[c][c]
                a[i] = [x - f * y for x, y in zip(a[i], a[c], strict=True)]
    return [
        max(a[i][k] / a[i][i], 0.0) if abs(a[i][i]) >= 1e-12 else 0.0 for i in range(k)
    ]


def test_skipping_zeros_solves_to_the_same_bits() -> None:
    rng = random.Random(5)
    for n in range(400):
        k = rng.randrange(1, 30)
        inner = [[0.0] * k for _ in range(k)]
        for row in inner:
            for _ in range(rng.randrange(4)):
                # Whole shares too: they make pivots that swap, tie or vanish.
                row[rng.randrange(k)] += rng.choice([1.0, 0.5, -0.5, rng.random()])
        outside = [rng.choice([0.0, 1.0, rng.random() * 100]) for _ in range(k)]
        assert solve_linear(inner, outside) == _dense(inner, outside), n
