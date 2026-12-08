"""Call planning (CALLS.md §5, §6; C4–C6).

After storage selection, every function is marked ``address`` or ``stack``,
tail calls are marked, and each call that can re-enter an active function
gets ``save`` and ``restore`` around it, for the values live after it and
the return address. The stack goes in a memory block given by ``--stack``
or in keyed variables.
"""

from __future__ import annotations

from mist.calls.graph import call_graph
from mist.calls.tail import tail_call
from mist.ir.nodes import (
    ELEM_REF,
    Call,
    Function,
    Instr,
    Keyed,
    Memory,
    Program,
    Restore,
    Save,
    Stack,
    Value,
)
from mist.opt.dom import Dominators
from mist.semantics.types import BOOL, NUMBER, EnumType
from mist.storage.names import _live_after, liveness
from mist.storage.select import StorageError, block_capacity


def _saves(f: Function, re_entering: set[int]) -> int:
    """Put ``save``/``restore`` around each call in ``re_entering`` (by
    ``id``). Returns the most slots one call saves."""
    dom = Dominators(f)
    live = liveness(f, dom)
    most = 0
    for b in dom.rpo:
        after_each = _live_after(b, live.live_out[b], live.carriers)
        out: list[Instr] = []
        for i, after in zip(b.instrs, after_each, strict=True):
            if id(i) not in re_entering:
                out.append(i)
                continue
            assert isinstance(i, Call)
            dests = set(i.defs())
            keep = sorted(
                (v for v in after if v not in dests and v.type != ELEM_REF),
                key=lambda v: (v.hint, id(v)),
            )
            save = Save(keep, ret=True)
            most = max(most, save.slots)
            out.extend([save, i, Restore(keep, ret=True)])
        b.instrs = out
    return most


def _non_null(v: Value) -> bool:
    return v.type in (BOOL,) or isinstance(v.type, EnumType) or v.range is not None


def _stack(program: Program, saved: list[Value], stack_block: str | None) -> Stack:
    storage = program.storage
    assert storage is not None
    recursive = ", ".join(
        sorted(n for n, f in program.functions.items() if f.strategy == "stack")
    )
    numbers = all(
        v.type == NUMBER or v.type == BOOL or isinstance(v.type, EnumType)
        for v in saved
    )
    non_null = storage.keeps_null or all(_non_null(v) for v in saved)
    if stack_block is not None and numbers and non_null:
        if stack_block in storage.memory:
            raise StorageError(
                f"--stack {stack_block} is also used for arrays (--memory)"
            )
        return Stack(Memory(stack_block, 0), block_capacity(stack_block))
    free = [c for c in storage.content if c not in storage.categories]
    if free:
        category = max(free, key=lambda c: len(storage.content[c]))
        names = storage.content[category]
        storage.declared = storage.declared | frozenset(names)
        return Stack(Keyed(category), len(names))
    raise StorageError(
        f"the recursive functions {recursive} need a stack, and none is available: "
        "give a memory block with --stack, or leave a content category free "
        "of keyed arrays"
    )


def plan_calls(program: Program, stack: str | None = None) -> Program:
    """Mark strategies and tail calls, and save around re-entering calls.
    Runs after storage selection, and nothing optimizes afterwards."""
    if program.storage is None:
        raise ValueError("call planning runs after storage selection")
    graph = call_graph(program)
    saved: list[Value] = []
    for name, f in program.functions.items():
        f.strategy = "stack" if name in graph.recursive else "address"
    for name, f in [("", program.main), *program.functions.items()]:
        re_entering: set[int] = set()
        for b in f.blocks:
            tail = tail_call(f, b)
            for i in b.instrs:
                if not isinstance(i, Call):
                    continue
                i.tail = i is tail
                if not i.tail and graph.same_cycle(name, i.function):
                    re_entering.add(id(i))
        if re_entering:
            _saves(f, re_entering)
            saved += [
                v
                for b in f.blocks
                for i in b.instrs
                if isinstance(i, Save)
                for v in i.values
            ]
    if any(
        isinstance(i, Save)
        for f in program.functions.values()
        for b in f.blocks
        for i in b.instrs
    ):
        program.stack = _stack(program, saved, stack)
    return program
