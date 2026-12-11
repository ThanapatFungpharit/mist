"""`mist.parallel`: results in order, the first error in order, and nested
calls that stay within the process-wide thread budget (DECISIONS.md V8)."""

import threading
import time
from collections.abc import Iterator

import pytest

from mist import parallel


@pytest.fixture
def budget(monkeypatch: pytest.MonkeyPatch) -> Iterator[int]:
    """Runs with threads and a budget of 2 spare threads: 3 at most."""
    monkeypatch.setattr(parallel, "threaded", lambda: True)
    monkeypatch.setattr(parallel, "_spare", 2)
    yield 2
    assert parallel._spare == 2  # every thread gave its place back


class Peak:
    """Counts the threads inside ``enter``/``leave`` at once."""

    def __init__(self) -> None:
        self.lock = threading.Lock()
        self.now = 0
        self.peak = 0

    def __enter__(self) -> None:
        with self.lock:
            self.now += 1
            self.peak = max(self.peak, self.now)

    def __exit__(self, *_: object) -> None:
        with self.lock:
            self.now -= 1


def test_results_are_in_item_order(budget: int) -> None:
    def slow_first(x: int) -> int:
        time.sleep(0.002 * (20 - x))
        return x * x

    assert parallel.parallel_map(slow_first, range(20)) == [x * x for x in range(20)]


def test_the_first_error_in_item_order_is_raised(budget: int) -> None:
    def failing(x: int) -> int:
        # the later error is raised first in time
        time.sleep(0.05 if x == 3 else 0)
        if x in (3, 7):
            raise ValueError(x)
        return x

    with pytest.raises(ValueError, match="^3$"):
        parallel.parallel_map(failing, range(10))


def test_nested_calls_finish_within_the_budget(budget: int) -> None:
    peak = Peak()

    def leaf(x: int) -> int:
        with peak:
            time.sleep(0.002)
        return x

    def middle(x: int) -> list[int]:
        return parallel.parallel_map(leaf, range(x * 10, x * 10 + 8))

    def outer(x: int) -> list[list[int]]:
        return parallel.parallel_map(middle, range(x * 4, x * 4 + 4))

    got = parallel.parallel_map(outer, range(4))
    assert got == [
        [list(range(m * 10, m * 10 + 8)) for m in range(o * 4, o * 4 + 4)]
        for o in range(4)
    ]
    assert peak.peak <= budget + 1
    assert peak.peak > 1  # the threads were used


def test_the_real_budget_is_one_thread_per_core(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    import os

    monkeypatch.setattr(parallel, "threaded", lambda: True)
    cores = os.process_cpu_count() or 1
    spare = parallel._spare
    peak = Peak()

    def leaf(x: int) -> int:
        with peak:
            time.sleep(0.001)
        return x

    def nest(x: int) -> list[list[int]]:
        return [parallel.parallel_map(leaf, range(16)) for _ in range(2)]

    out = parallel.parallel_map(
        lambda x: parallel.parallel_map(nest, range(2)), range(4)
    )
    assert out == [[[list(range(16))] * 2] * 2] * 4
    assert peak.peak <= cores
    assert parallel._spare == spare


def test_without_spare_threads_the_caller_runs_every_item(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(parallel, "threaded", lambda: True)
    monkeypatch.setattr(parallel, "_spare", 0)
    seen: set[int] = set()

    def record(x: int) -> int:
        seen.add(threading.get_ident())
        return x

    assert parallel.parallel_map(record, range(5)) == list(range(5))
    assert seen == {threading.get_ident()}
