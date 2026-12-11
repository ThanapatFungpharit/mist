"""Remote calls: functions moved to helper processors (CALLS.md C7).

When ``#[parallel(…)]`` gives a program helper processors (CALLS.md C8),
a function that touches nothing but its arguments can run on a helper: the main program writes the arguments into the
helper's variables by name, then the function's number, and waits until the
helper sets that number back to 0; the results are then in the helper's
variables. The helper's program runs the function whose number it finds.

The protocol's variables are ordinary MLOG variables of the helper, read and
written by name, as exported variables are (MINDUSTRY.md W6). Their names
don't start with ``_``: code generation only treats ``_`` names as its own
(CODEGEN.md §2.2).
"""

from __future__ import annotations

import heapq
import re
from collections.abc import Collection, Iterable, Sequence
from dataclasses import dataclass

from mist.ir.nodes import (
    Array,
    Block,
    Branch,
    Call,
    Check,
    Cmp,
    Const,
    Copy,
    CopyArray,
    Edge,
    Effect,
    Elem,
    End,
    Function,
    Instr,
    Jump,
    Mindustry,
    Op,
    Operand,
    OpKind,
    Program,
    Symbol,
    Value,
)
from mist.opt.util import copy_in_bounds, known_in_bounds
from mist.semantics.mindustry import EXPORT_READ, EXPORT_WRITE
from mist.semantics.types import BOOL, BUILDING, NUMBER, STR, Type

CALL = "mistcall"
"""The helper's variable holding the number of the function to run, or 0
when it is idle."""

WAIT = "remote.wait"
"""``mindustry remote.wait(p, stops)``: wait until helper ``p`` sets its
``mistcall`` back to 0. Code generation writes it as a loop of two lines,
``read`` and ``jump``, and with ``stops`` a third that stops the program
when the helper stopped (CALLS.md C7)."""


def argument(k: int) -> str:
    return f"mista{k}"


def result(k: int) -> str:
    return f"mistr{k}"


@dataclass(frozen=True)
class Remote:
    """Where an offloaded function runs: a helper processor, and the
    function's number there (from 1)."""

    processor: str
    number: int


def callees(program: Program, roots: Iterable[str]) -> set[str]:
    """``roots`` and every function they call, directly or not."""
    seen: set[str] = set()
    work = list(roots)
    while work:
        name = work.pop()
        if name in seen:
            continue
        seen.add(name)
        for b in program.functions[name].blocks:
            work.extend(i.function for i in b.instrs if isinstance(i, Call))
    return seen


def self_contained(f: Function) -> bool:
    """Whether ``f`` could run on another processor: it neither reads nor
    changes the world, nor names anything that is the processor's own,
    which differs on a helper: a linked block, the text buffer (``print``),
    ``@time`` and the like (all ``mindustry`` operations), or ``@this``,
    ``@thisx``, ``@thisy`` and ``@ipt``."""
    if f.world_effects:
        return False
    for b in f.blocks:
        if any(isinstance(i, Mindustry) for i in b.instrs):
            return False
        uses = [x for i in b.instrs for x in i.uses()]
        if b.terminator is not None:
            uses += b.terminator.uses()
        if any(isinstance(x, Symbol) and x.name in _OWN for x in uses):
            return False
    return True


_OWN = frozenset({"this", "thisx", "thisy", "ipt"})
"""Built-ins that are a processor's own (``mist.ir.lower.is_fixed``)."""


def _callable(f: Function) -> bool:
    """Whether a remote call can reach ``f``: its parameters and results
    are scalars, which the protocol's variables hold, and it isn't marked
    ``inline``, which asks for it to be inlined."""
    return (
        not f.inline
        and all(isinstance(p, Value) for p in f.params)
        and all(isinstance(r, Type) for r in f.results)
    )


def offloadable(program: Program) -> list[str]:
    """The functions that could run on a helper, with everything they call,
    largest first (by IR instructions, theirs and their callees'): moving
    the largest frees the most room. Only functions the program calls
    count."""
    called = callees(program, _calls(program.main)) if program.functions else set()
    sizes: dict[str, int] = {}
    for name in sorted(called):
        group = callees(program, [name])
        if _callable(program.functions[name]) and all(
            self_contained(program.functions[g]) for g in group
        ):
            sizes[name] = sum(_size(program.functions[g]) for g in group)
    return sorted(sizes, key=lambda n: (-sizes[n], n))


def call_remotely(program: Program, remotes: dict[str, Remote]) -> None:
    """Replace every call to a function of ``remotes`` by the protocol, and
    drop the functions the program no longer calls."""
    from mist.ir.lower import mark_effects

    stops = {name: may_stop(program, name) for name in remotes}
    for f in [program.main, *program.functions.values()]:
        for b in f.blocks:
            instrs: list[Instr] = []
            for i in b.instrs:
                if isinstance(i, Call) and i.function in remotes:
                    instrs += protocol(i, remotes[i.function], stops[i.function])
                    f.world_effects = True
                else:
                    instrs.append(i)
            b.instrs = instrs
    keep = callees(program, _calls(program.main))
    program.functions = {n: f for n, f in program.functions.items() if n in keep}
    program.links = tuple(
        dict.fromkeys([*program.links, *(r.processor for r in remotes.values())])
    )
    mark_effects(program)


def may_stop(program: Program, name: str) -> bool:
    """Whether running ``name`` may execute ``stop``: an index or a
    whole-array copy not proved in range, or recursion, whose stack may
    overflow (CALLS.md C6). Looping forever needs no signal: the caller
    waits forever, as it would have run forever."""
    group = callees(program, [name])
    for g in group:
        for b in program.functions[g].blocks:
            for i in b.instrs:
                if isinstance(i, Check) or (
                    isinstance(i, Elem) and not known_in_bounds(i)
                ):
                    return True
                if isinstance(i, CopyArray) and not copy_in_bounds(i):
                    return True
    from mist.calls.graph import call_graph

    recursive = call_graph(program).recursive
    return any(g in recursive for g in group)


def protocol(call: Call, remote: Remote, stops: bool) -> list[Instr]:
    """``call``, run on its helper: write the arguments, then the function's
    number; wait for the helper to set it back to 0 (or -1 when it stopped,
    with ``stops``); read the results."""
    processor = Value(BUILDING, remote.processor)
    out: list[Instr] = [
        Mindustry([processor], "link", [Const(remote.processor, STR)], Effect.PURE)
    ]
    for k, a in enumerate(call.args):
        assert not isinstance(a, Array)
        out.append(_write(processor, argument(k), a))
    out.append(_write(processor, CALL, Const(remote.number, NUMBER)))
    out.append(Mindustry([], WAIT, [processor, Const(stops, BOOL)], Effect.WRITES))
    for k, d in enumerate(call.dests):
        assert isinstance(d, Value)
        if d.type == BOOL:
            # Written as 1 or 0 (IR.md I2): `!= 0` makes it a bool again.
            raw = Value(NUMBER)
            out.append(_read(processor, result(k), raw))
            out.append(Op(d, OpKind.NOT_EQUAL, [raw, Const(0, NUMBER)]))
        else:
            out.append(_read(processor, result(k), d))
    return out


def _write(processor: Value, name: str, value: Operand) -> Mindustry:
    args: list[Operand] = [processor, Const(name, STR), value]
    return Mindustry([], "Building.write_var", args, Effect.WRITES)


def _read(processor: Value, name: str, dest: Value) -> Mindustry:
    args: list[Operand] = [processor, Const(name, STR)]
    return Mindustry([dest], "Building.read_var", args, Effect.READS)


def helper(program: Program, functions: Sequence[str]) -> Program:
    """The program of a helper processor, made from a fresh copy of the
    whole program: the functions it runs, ``functions[k]`` as number
    ``k + 1``, with what they call, and an entry that runs the one asked
    for, if any, then starts over."""
    keep = callees(program, functions)
    program.functions = {n: f for n, f in program.functions.items() if n in keep}
    runs = [_run(program.functions[name]) for name in functions]
    idle = Block(terminator=End())
    for run in runs:
        run.terminator = Jump(Edge(idle))
    state = Value(NUMBER)
    # Tests for numbers 1 to n - 1; the last function needs none.
    tests: list[Block] = []
    target = runs[-1]
    for number in range(len(runs) - 1, 0, -1):
        test = Block()
        test.terminator = Branch(
            Cmp.EQUAL,
            state,
            Const(number, NUMBER),
            Edge(runs[number - 1]),
            Edge(target),
        )
        tests.insert(0, test)
        target = test
    entry = Block()
    entry.instrs = [Mindustry([state], EXPORT_READ, [Const(CALL, STR)], Effect.READS)]
    entry.terminator = Branch(
        Cmp.EQUAL, state, Const(0, NUMBER), Edge(idle), Edge(target)
    )
    main = Function("main", [], [], [entry, *tests, *runs, idle], world_effects=True)
    return Program(program.functions, main, program.enums, links=(), helper=True)


def _run(f: Function) -> Block:
    """Read the arguments, call ``f``, write its results, then 0 to say
    they are there."""
    run = Block()
    args: list[Operand] = []
    for k, p in enumerate(f.params):
        assert isinstance(p, Value)
        args.append(_read_own(run, argument(k), p.type))
    dests: list[Value | Array] = []
    for t in f.results:
        assert isinstance(t, Type)
        dests.append(Value(t))
    run.instrs.append(Call(dests, f.name, list(args)))
    for k, d in enumerate(dests):
        assert isinstance(d, Value)
        run.instrs.append(_write_own(result(k), d))
    run.instrs.append(_write_own(CALL, Const(0, NUMBER)))
    return run


def _read_own(block: Block, name: str, t: Type) -> Value:
    if t == BOOL:
        raw = Value(NUMBER)
        block.instrs.append(
            Mindustry([raw], EXPORT_READ, [Const(name, STR)], Effect.READS)
        )
        v = Value(BOOL)
        block.instrs.append(Op(v, OpKind.NOT_EQUAL, [raw, Const(0, NUMBER)]))
        return v
    v = Value(t)
    block.instrs.append(Mindustry([v], EXPORT_READ, [Const(name, STR)], Effect.READS))
    return v


def _write_own(name: str, value: Operand) -> Mindustry:
    return Mindustry([], EXPORT_WRITE, [Const(name, STR), value], Effect.WRITES)


def _calls(f: Function) -> list[str]:
    return [i.function for b in f.blocks for i in b.instrs if isinstance(i, Call)]


def _size(f: Function) -> int:
    return sum(len(b.instrs) + 1 for b in f.blocks)


def schedule(program: Program, free: Collection[str] = ()) -> None:
    """In each block, start every helper as early as the arguments allow and
    wait for it as late as its results allow, so helpers run at the same
    time as each other and as the program (CALLS.md C7). Calls to ``free``
    functions move too (``scheduled``): before inlining, so that what is
    inlined runs while the helpers do (C8)."""
    for f in [program.main, *program.functions.values()]:
        for b in f.blocks:
            if any(_role(i)[0] in (_START, _FINISH) for i in b.instrs):
                b.instrs = scheduled(b.instrs, free)


_START, _OTHER, _FINISH, _BARRIER = 0, 1, 2, 3
_PROTOCOL = re.compile(r"mist(call|a\d+|r\d+)")


def _role(i: Instr, free: Collection[str] = ()) -> tuple[int, Operand | None]:
    """What ``i`` is to the schedule, and the helper it talks to: a step of
    starting or finishing a remote call, a call (which may talk to any
    helper) unless its function is ``free``, or anything else."""
    if isinstance(i, Call):
        return (_OTHER if i.function in free else _BARRIER), None
    if isinstance(i, Mindustry) and i.name == WAIT:
        return _FINISH, i.args[0]
    if (
        isinstance(i, Mindustry)
        and i.name in ("Building.write_var", "Building.read_var")
        and isinstance(name := i.args[1], Const)
        and _PROTOCOL.fullmatch(str(name.value))
    ):
        return (_START if i.name == "Building.write_var" else _FINISH), i.args[0]
    return _OTHER, None


def _free(i: Instr) -> bool:
    """Whether ``i`` only computes its results, so it can go anywhere its
    operands are."""
    return isinstance(i, (Op, Copy)) or (
        isinstance(i, Mindustry) and i.effect is Effect.PURE
    )


_BUFFER = frozenset({"print", "format"})
"""Operations on the processor's own text buffer, which nothing sees until
``printflush`` (a ``free`` call may pass them)."""


def scheduled(instrs: list[Instr], free: Collection[str] = ()) -> list[Instr]:
    """``instrs`` in an order that keeps each value after its definition,
    every instruction that touches the world, an array or the stack in its
    order, and each helper's steps in their order; among the instructions
    that may come next, starts go first and finishes last.

    A call to a function in ``free`` (``movable``) computes only its
    results, but may run forever: it stays in order with the world, except
    for ``print`` and ``format``, which only fill the text buffer, and so
    it may run while a helper does, before a wait and what prints its
    result."""
    n = len(instrs)
    after: list[list[int]] = [[] for _ in range(n)]
    waiting = [0] * n
    defined: dict[Value, int] = {}
    last_ordered: int | None = None
    last_hard: int | None = None
    """The last ordered instruction a ``free`` call may not pass."""
    passing: list[int] = []
    """``free`` calls since then."""
    last_on: dict[int, int] = {}
    barrier: int | None = None
    roles = [_role(i, free) for i in instrs]

    def edge(a: int, b: int) -> None:
        after[a].append(b)
        waiting[b] += 1

    def hard(k: int) -> None:
        nonlocal last_hard
        for j in passing:
            edge(j, k)
        passing.clear()
        last_hard = k

    for k, i in enumerate(instrs):
        role, processor = roles[k]
        for x in i.uses():
            if isinstance(x, Value) and x in defined:
                edge(defined[x], k)
        if role == _BARRIER:
            before = set(last_on.values())
            if last_ordered is not None:
                before.add(last_ordered)
            for j in sorted(before):
                edge(j, k)
            last_on = dict.fromkeys(last_on, k)
            last_ordered = barrier = k
            hard(k)
        elif role in (_START, _FINISH):
            key = id(processor)
            if key in last_on:
                edge(last_on[key], k)
            elif barrier is not None:
                edge(barrier, k)
            last_on[key] = k
        elif isinstance(i, Call):  # free
            if last_hard is not None:
                edge(last_hard, k)
            passing.append(k)
        elif not _free(i):
            if last_ordered is not None:
                edge(last_ordered, k)
            last_ordered = k
            if not (isinstance(i, Mindustry) and i.name in _BUFFER):
                hard(k)
        for d in i.defs():
            defined[d] = k
    ready = [(_rank(roles[k][0]), k) for k in range(n) if waiting[k] == 0]
    heapq.heapify(ready)
    out: list[Instr] = []
    while ready:
        _, k = heapq.heappop(ready)
        out.append(instrs[k])
        for j in after[k]:
            waiting[j] -= 1
            if waiting[j] == 0:
                heapq.heappush(ready, (_rank(roles[j][0]), j))
    assert len(out) == n
    return out


def movable(program: Program) -> set[str]:
    """The functions whose calls ``scheduled`` may move past waits and
    prints: they touch nothing but their scalar arguments (as functions on
    helpers do, C7), through everything they call, and can't stop, so
    running one earlier changes nothing anyone sees (CALLS.md C8)."""
    out: set[str] = set()
    for name, f in program.functions.items():
        if (
            all(isinstance(p, Value) for p in f.params)
            and all(isinstance(r, Type) for r in f.results)
            and all(
                self_contained(program.functions[g]) for g in callees(program, [name])
            )
            and not may_stop(program, name)
        ):
            out.add(name)
    return out


def _rank(role: int) -> int:
    return _OTHER if role == _BARRIER else role
