"""Per-function summaries (OPTIMIZE.md §4.2, O6).

A call reads and writes only what its arguments give it (IR.md §6). The IR
passes an array to a call without saying whether the callee writes it, so
each function gets a summary computed from its body, bottom-up over the call
graph and to a fixed point for recursive functions:

- ``writes``: the positions of the array parameters it may write, by a
  ``store``, a ``copy_array`` into it, or by passing it to a call that may
  write it;
- ``may_stop``: whether a call to it might not come back normally. It might
  ``stop`` on an unproven index (IR.md §4.2), run forever in a loop, or call
  a function that might. Such a call can't be removed even when its results
  are unused, because what follows it would then run.

World effects are already recorded on the function (IR.md I6).
"""

from __future__ import annotations

from dataclasses import dataclass

from mist.ir.nodes import (
    Array,
    Call,
    Check,
    CopyArray,
    Elem,
    Function,
    Program,
    Store,
    Value,
)
from mist.opt.dom import Dominators, loops
from mist.opt.util import copy_in_bounds, known_in_bounds


@dataclass(frozen=True)
class Summary:
    writes: frozenset[int] = frozenset()
    may_stop: bool = False
    world_effects: bool = False

    def removable(self) -> bool:
        """Whether a call whose results are unused can be removed: it changes
        nothing the caller or the world can see, and always comes back."""
        return not (self.writes or self.may_stop or self.world_effects)


UNKNOWN = Summary(frozenset(range(1 << 16)), True, True)
"""What to assume of a function without a summary."""


def written_arrays(call: Call, summaries: dict[str, Summary] | None) -> list[Array]:
    """The caller's arrays that ``call`` may write."""
    summary = (summaries or {}).get(call.function, UNKNOWN)
    arrays = [d for d in call.dests if isinstance(d, Array)]
    arrays += [
        a
        for n, a in enumerate(call.args)
        if isinstance(a, Array) and n in summary.writes
    ]
    return arrays


def _summarize(f: Function, summaries: dict[str, Summary]) -> Summary:
    elems: dict[Value, Array] = {}
    for b in f.blocks:
        for i in b.instrs:
            if isinstance(i, Elem):
                elems[i.dest] = i.array
    written: set[Array] = set()
    unknown_store = False
    may_stop = False
    for b in f.blocks:
        for i in b.instrs:
            match i:
                case Store(elem=e):
                    if e in elems:
                        written.add(elems[e])
                    else:
                        unknown_store = True
                case CopyArray(dest=d):
                    written.add(d)
                    if not copy_in_bounds(i):
                        may_stop = True
                case Call():
                    written.update(written_arrays(i, summaries))
                    if summaries.get(i.function, UNKNOWN).may_stop:
                        may_stop = True
                case Elem() if not known_in_bounds(i):
                    may_stop = True
                case Check():
                    may_stop = True
    if loops(Dominators(f)):
        may_stop = True
    positions = frozenset(
        n
        for n, p in enumerate(f.params)
        if isinstance(p, Array) and (unknown_store or p in written)
    )
    return Summary(positions, may_stop, f.world_effects)


def summarize(program: Program) -> dict[str, Summary]:
    """The summary of every function of ``program``.

    ``writes`` starts empty and grows to the least fixed point. ``may_stop``
    starts true and shrinks to the greatest one, so a function on a cycle of
    the call graph keeps it: recursion might never end.
    """
    summaries = {
        name: Summary(frozenset(), True, f.world_effects)
        for name, f in program.functions.items()
    }
    for field in ("writes", "may_stop"):
        changed = True
        while changed:
            changed = False
            for name, f in program.functions.items():
                new = _summarize(f, summaries)
                old = summaries[name]
                if field == "writes":
                    new = Summary(new.writes, old.may_stop, old.world_effects)
                else:
                    new = Summary(old.writes, new.may_stop, old.world_effects)
                if new != old:
                    summaries[name] = new
                    changed = True
    return summaries
