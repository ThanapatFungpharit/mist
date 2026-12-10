"""Running independent pieces of the compiler on threads (DECISIONS.md V8).

On a free-threaded build of Python (3.14t), threads run Python code at the
same time, so the compiler spreads work that doesn't depend on itself over
them: the speed levels, the two loop layouts and the successors of tail
duplication's beam search. With the GIL they would only take turns, so the
work runs in order instead. Either way the result is the same: callers
combine what comes back in a fixed order, never in the order it finishes.

The calls nest (a speed level generates two layouts, each runs a beam
search), so the threads they start share one budget for the whole process:
one thread per core, counting the one that started the compile. A call
takes the spare threads it can use without waiting, and the thread that
made it works through the items too. When none are spare, it runs its items
in order on its own thread.
"""

from __future__ import annotations

import os
import sys
import threading
from collections.abc import Callable, Iterable
from typing import cast

_lock = threading.Lock()
_spare = max((os.process_cpu_count() or 1) - 1, 0)
"""Threads that may still be started: one per core, less the caller's."""


def threaded() -> bool:
    """Whether threads run Python code in parallel: the GIL is off."""
    return not sys._is_gil_enabled()


def _take(wanted: int) -> int:
    """Takes up to ``wanted`` spare threads from the budget, never waiting."""
    global _spare
    with _lock:
        got = min(wanted, _spare)
        _spare -= got
    return got


def _give() -> None:
    global _spare
    with _lock:
        _spare += 1


def parallel_map[T, R](fn: Callable[[T], R], items: Iterable[T]) -> list[R]:
    """``[fn(x) for x in items]``, on threads when that runs faster. Raises
    the first exception in the order of ``items``.

    It starts as many threads as the budget spares, up to one fewer than
    the items, and runs items on the calling thread as well; each thread
    takes the next item not yet taken, and gives its place back to the
    budget when no items are left. No thread ever waits for the budget,
    and every item taken is run by the thread that took it, so calls nested
    to any depth can't deadlock: the only wait is for threads that are
    running items, and the caller runs the rest itself."""
    work = list(items)
    if len(work) <= 1 or not threaded():
        return [fn(x) for x in work]
    helpers = _take(len(work) - 1)
    if not helpers:
        return [fn(x) for x in work]
    results: list[R | None] = [None] * len(work)
    errors: dict[int, BaseException] = {}
    claim = threading.Lock()
    state = [0, len(work)]  # the next item to take; items from here on are skipped

    def run() -> None:
        while True:
            with claim:
                i = state[0]
                if i >= state[1]:
                    return
                state[0] = i + 1
            try:
                results[i] = fn(work[i])
            except BaseException as e:  # noqa: BLE001 (raised again, in order)
                with claim:
                    errors[i] = e
                    state[1] = min(state[1], i + 1)

    def helper() -> None:
        try:
            run()
        finally:
            _give()

    started: list[threading.Thread] = []
    for _ in range(helpers):
        t = threading.Thread(target=helper)
        try:
            t.start()
        except RuntimeError:  # no thread to be had: the caller runs the rest
            break
        started.append(t)
    for _ in range(helpers - len(started)):
        _give()
    run()
    for t in started:
        t.join()
    if errors:
        raise errors[min(errors)]
    return cast("list[R]", results)


__all__ = ("parallel_map", "threaded")
