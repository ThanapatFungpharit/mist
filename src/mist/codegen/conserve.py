"""Checks that line weights conserve flow (CODEGEN.md G11).

The weights say how often each line runs (``mist.opt.freq``, kept true by
code generation and the MLOG rewrites). Whatever the branch probabilities,
flow that is conserved satisfies, for each line ``L`` of weight ``w(L)``:

- **out**: ``L``'s successors together run at least ``w(L)`` times: every
  run of ``L`` goes on to one of them. A line that may go anywhere (a
  return, ``@counter``) or nowhere (``stop``) is left out.
- **in**: ``w(L)`` is at most what could reach it: the weights of all its
  predecessors, plus one run for line 0. A line that something may reach
  from anywhere (a return address, a table entry) is left out.
- **sole**: ``w(L)`` is at least the weights of the predecessors that can
  only go to ``L`` (a ``jump … always``, a line that falls through).

The first line of a recursive function is left out of **in** and **sole**:
its calls from within come to more than it runs by any finite count, so
the estimate settles how often it runs instead (``mist.opt.freq``).
``recursive_entries`` names them.

A check fails only past ``TOLERANCE``.
"""

from __future__ import annotations

from collections.abc import Collection
from dataclasses import dataclass
from typing import TYPE_CHECKING, override

from mist.instructions.operands import Label
from mist.opt.freq import MAX_CYCLIC

if TYPE_CHECKING:
    from mist.codegen.post import Item
    from mist.ir.nodes import Program

TOLERANCE = 2 * (1 - MAX_CYCLIC)
"""The relative error a check allows: a loop that never leaves loses
``1 - MAX_CYCLIC`` of its flow on each trip, by the estimate, so that it
runs a finite number of times; rounding is far below it."""


@dataclass(frozen=True)
class Violation:
    kind: str
    """``"out"``, ``"in"`` or ``"sole"``."""
    line: int
    weight: float
    bound: float
    text: str

    @override
    def __str__(self) -> str:
        return f"{self.kind} at line {self.line} ({self.text}): {self.weight:g} vs {self.bound:g}"


def _exceeds(a: float, b: float) -> bool:
    return a > b * (1 + TOLERANCE) + TOLERANCE


def recursive_entries(program: Program) -> set[Label]:
    """The labels of the first lines of recursive functions."""
    from mist.calls.graph import call_graph
    from mist.codegen.emit import function_label

    graph = call_graph(program)
    return {
        function_label(program, n) for n in program.functions if n in graph.recursive
    }


def violations(
    items: list[Item], weights: dict[Label, float], exempt: Collection[Label] = ()
) -> list[Violation]:
    """Where the weights of ``items`` (instructions and labels, as the MLOG
    rewrites see them) don't conserve flow. Lines at the labels ``exempt``
    are left out of **in** and **sole** (``recursive_entries``)."""
    from mist.codegen.post import _line_weights, _View

    view = _View(items)
    w = _line_weights(view, weights)
    size = len(view.lines)
    if not size:
        return []
    inflow = [0.0] * size
    sole = [0.0] * size
    unknown = [False] * size
    inflow[0] += 1.0
    exempted = [False] * size
    for label in exempt:
        if view.at.get(label, size) < size:
            exempted[view.at[label]] = True
    out: list[Violation] = []
    for n, line in enumerate(view.lines):
        succ = view.successors(n)
        if line.jumps_anywhere:
            for s in succ:
                unknown[s] = True
            continue
        if line.targets:  # a dispatch: each entry gets some of it
            for s in set(succ):
                unknown[s] = True
            continue
        distinct = list(dict.fromkeys(succ))
        for s in distinct:
            inflow[s] += w[n]
        if len(distinct) == 1:
            sole[distinct[0]] += w[n]
        if distinct and _exceeds(w[n], sum(w[s] for s in distinct)):
            out.append(
                Violation(
                    "out", n, w[n], sum(w[s] for s in distinct), " ".join(line.toks)
                )
            )
    for n, line in enumerate(view.lines):
        text = " ".join(line.toks)
        if not unknown[n] and not exempted[n] and _exceeds(w[n], inflow[n]):
            out.append(Violation("in", n, w[n], inflow[n], text))
        if not exempted[n] and _exceeds(sole[n], w[n]):
            out.append(Violation("sole", n, w[n], sole[n], text))
    return out


__all__ = ("TOLERANCE", "Violation", "recursive_entries", "violations")
