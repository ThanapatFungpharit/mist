"""Placement: which processor runs each function (CALLS.md C8).

``#[parallel(…)]`` gives a program processors of three speeds. The entry
program runs on one of the fastest; any other function that touches nothing
but its arguments may run on a helper (C7). Where each goes is chosen by an
estimate of the **ticks** one run of the program takes, which models each
processor as the game runs it:

- each processor has its own instruction pointer and variables, and runs
  ``IPT[kind]`` instructions per tick (2, 8 or 25), all of them every tick;
- a helper runs one call at a time: a call to a busy helper starts when the
  helper is done with the last;
- within a block, a remote call starts where the schedule puts it
  (``remote.schedule``: as early as its arguments allow) and the program
  waits where it needs a result; meanwhile both processors run, and a
  local call to a function that touches nothing but its arguments moves
  before the wait (``remote.movable``);
- the program, while it waits, spends its ticks on the wait.

Instructions are counted per IR instruction, weighed by the static block
frequencies of CODEGEN.md G11, and a function's cost per call is its
instructions so weighed, its callees' included. The estimate only has to
rank placements; the emulator measures them (``run_linked``).
"""

from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass

from mist.calls.graph import call_graph
from mist.calls.remote import (
    CALL,
    WAIT,
    Remote,
    movable,
    protocol,
    scheduled,
)
from mist.ir.nodes import (
    Block,
    Branch,
    Call,
    Const,
    Copy,
    Effect,
    Function,
    Instr,
    Mindustry,
    Program,
    Return,
    Value,
)
from mist.opt.freq import LOOP_TRIPS, block_frequencies
from mist.processors import Helper

IMPROVEMENT = 0.02
"""How much a move must cut the estimate to be taken: below it, the
estimate's error could make the move a loss."""


def numbered(assignment: dict[str, Helper], order: Sequence[str]) -> dict[str, Remote]:
    """Each function's helper and its number there, numbered in ``order``."""
    count: dict[str, int] = {}
    out: dict[str, Remote] = {}
    for name in order:
        if name in assignment:
            helper = assignment[name]
            count[helper.name] = count.get(helper.name, 0) + 1
            out[name] = Remote(helper.name, count[helper.name])
    return out


@dataclass
class Estimator:
    """Estimates the ticks per run of ``program`` with functions placed on
    helpers, the program on a processor running ``ipt`` per tick."""

    program: Program
    ipt: int

    def __post_init__(self) -> None:
        program = self.program
        self.functions: dict[str, Function] = {"": program.main, **program.functions}
        self.freq = {n: block_frequencies(f)[0] for n, f in self.functions.items()}
        self.graph = call_graph(program)
        self.cost: dict[str, float] = {}
        for name in self.graph.postorder:
            self.cost[name] = self._cost(name)
        self.free = movable(program)
        """Functions whose calls the schedule moves past waits, as
        ``compiler._planned`` does before inlining."""

    def _cost(self, name: str) -> float:
        """Instructions per call of ``name``, its callees' included; a
        recursive one as a loop of ``LOOP_TRIPS`` trips, as G11 takes it."""
        f = self.functions[name]
        total = 0.0
        for b in f.blocks:
            w = self.freq[name].get(b, 0.0)
            total += w * _lines(b)
            for i in b.instrs:
                if isinstance(i, Call):
                    total += w * (self.cost.get(i.function, 0.0) + _call_lines(i))
        return total * (LOOP_TRIPS if name in self.graph.recursive else 1)

    def ticks(self, assignment: dict[str, Helper]) -> float:
        """The estimated ticks of one run with ``assignment``."""
        remotes = numbered(assignment, sorted(assignment))
        helpers = {h.name: h for h in assignment.values()}
        by_number = {(r.processor, r.number): n for n, r in remotes.items()}
        local: dict[str, float] = {}
        for name in [*self.graph.postorder, ""]:
            if name in remotes:
                continue
            total = 0.0
            for b in self.functions[name].blocks:
                w = self.freq[name].get(b, 0.0)
                if w > 0.0:
                    total += w * self._block(b, remotes, helpers, by_number, local)
            recursive = name in self.graph.recursive
            local[name] = total * (LOOP_TRIPS if recursive else 1)
        return local[""] / self.ipt

    def _block(
        self,
        b: Block,
        remotes: dict[str, Remote],
        helpers: dict[str, Helper],
        by_number: dict[tuple[str, int], str],
        local: dict[str, float],
    ) -> float:
        """The block's time in the program's instructions, waits included,
        with each local call taking ``local[function]`` (callees are done
        first; a call within a recursive cycle counts once, as in
        ``_cost``)."""
        instrs: list[Instr] = []
        for i in b.instrs:
            if isinstance(i, Call) and i.function in remotes:
                instrs += protocol(i, remotes[i.function], False)
            else:
                instrs.append(i)
        if len(instrs) != len(b.instrs):
            instrs = scheduled(instrs, self.free)
        t = 0.0
        processors: dict[Value, str] = {}
        busy: dict[str, float] = {}
        for i in instrs:
            match i:
                case Mindustry(name="link", dests=[d], args=[Const(value=block)]):
                    processors[d] = str(block)
                case Mindustry(name=name, args=[p, _]) if name == WAIT:
                    assert isinstance(p, Value)
                    t = max(t, busy.get(processors[p], 0.0)) + 2
                case Mindustry(
                    name="Building.write_var",
                    args=[p, Const(value=var), Const(value=n)],
                ) if var == CALL and isinstance(p, Value) and p in processors:
                    t += 1
                    helper = helpers[processors[p]]
                    function = by_number[(helper.name, int(float(str(n))))]
                    work = self.cost[function] + _overhead(self.functions[function])
                    start = max(t, busy.get(helper.name, 0.0))
                    busy[helper.name] = start + work * self.ipt / helper.ipt
                case Call():
                    t += _call_lines(i) + local.get(i.function, 0.0)
                case _:
                    t += _line(i)
        return t + _end(b)


def _line(i: Instr) -> float:
    """MLOG lines an IR instruction takes, about: a copy is mostly
    coalesced away, a link is its block's name."""
    if isinstance(i, Copy):
        return 0.0
    if isinstance(i, Mindustry) and i.effect is Effect.PURE:
        return 0.0
    return 1.0


def _lines(b: Block) -> float:
    return sum(_line(i) for i in b.instrs if not isinstance(i, Call)) + _end(b)


def _end(b: Block) -> float:
    """A branch is a jump; a jump mostly falls through or is duplicated."""
    return 1.0 if isinstance(b.terminator, (Branch, Return)) else 0.0


def _call_lines(call: Call) -> float:
    """A call by address: its argument copies, the return address, the
    jump, the return."""
    return len(call.args) + 3.0


def _overhead(f: Function) -> float:
    """What a helper runs around a call: its idle test, reading the
    arguments, writing the results and 0."""
    return 2.0 + len(f.params) + len(f.results) + 1.0


def fastest(
    estimator: Estimator, candidates: Sequence[str], helpers: Sequence[Helper]
) -> dict[str, Helper]:
    """Move functions to helpers while the estimate improves: each round
    takes the single move (an unplaced function to a helper, or a placed
    one to another) that cuts the most ticks, if it cuts at least
    ``IMPROVEMENT``. Of moves that tie, the one to the helper with the least
    work wins: spread out, later moves can still overlap."""
    assignment: dict[str, Helper] = {}
    current = estimator.ticks(assignment)
    while True:
        best: tuple[float, float, str, Helper] | None = None
        for name in candidates:
            for helper in helpers:
                if assignment.get(name) == helper:
                    continue
                t = estimator.ticks({**assignment, name: helper})
                work = sum(
                    estimator.cost[n] for n, h in assignment.items() if h == helper
                )
                if best is None or (t, work) < best[:2]:
                    best = (t, work, name, helper)
        if best is None or best[0] > current * (1 - IMPROVEMENT):
            return assignment
        current, _, name, helper = best
        assignment[name] = helper


def cheapest_helper(
    estimator: Estimator,
    assignment: dict[str, Helper],
    name: str,
    helpers: Sequence[Helper],
) -> Helper:
    """The helper that adds the fewest ticks for ``name``."""
    return min(
        helpers,
        key=lambda h: (estimator.ticks({**assignment, name: h}), helpers.index(h)),
    )
