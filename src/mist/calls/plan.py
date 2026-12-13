"""Call planning (CALLS.md §5, §6; C4–C6).

After storage selection, every function is marked ``address`` or ``stack``,
tail calls are marked, and each call that can re-enter an active function
gets ``save`` and ``restore`` around it, for the values live after it and
the return address. The stack goes in a memory block given by ``--stack``
or in keyed variables.
"""

from __future__ import annotations

from mist.calls.bound import covered_saves, unchecked_saves
from mist.calls.graph import call_graph
from mist.calls.tail import tail_call
from mist.ir.nodes import (
    ELEM_REF,
    Address,
    Array,
    Block,
    Call,
    CopyArray,
    Function,
    Instr,
    Key,
    Keyed,
    Load,
    Memory,
    Mindustry,
    Program,
    Restore,
    Return,
    Save,
    Slot,
    Stack,
    Store,
    Text,
    Value,
)
from mist.opt.dom import Dominators
from mist.semantics.types import BOOL, NUMBER, EnumType
from mist.storage.names import _live_after, liveness
from mist.storage.select import StorageError, block_capacity


def _arrays_used(f: Function, i: Instr, of: dict[Value, Array]) -> set[Array]:
    """The arrays instruction ``i`` reads or writes, after storage
    selection: through an element reference, or whole."""
    match i:
        case Slot(array=a):
            return {a}
        case Address(array=a) | Key(array=a):
            return {a} if a is not None else set()
        case Load(elem=e) | Store(elem=e):
            return {of[e]} if e in of else set()
        case CopyArray(dest=d, src=s):
            return {d, s}
        case Call(dests=dests, args=args):
            # A constant string is never written, so it needs no saving.
            return {
                a
                for a in [*dests, *args]
                if isinstance(a, Array) and not isinstance(a.layout, Text)
            }
    return set()


def _local_arrays_live(f: Function) -> dict[tuple[int, int], list[Array]]:
    """For each instruction (by ``id`` of its block and index), the arrays
    local to ``f`` that may be used after it: whole arrays have no SSA
    liveness, so this is reachability of a later use (CALLS.md §6)."""
    of: dict[Value, Array] = {}
    for b in f.blocks:
        for i in b.instrs:
            match i:
                case Slot(dest=d, array=a):
                    of[d] = a
                case (
                    Address(dest=d, array=Array() as a)
                    | Key(dest=d, array=Array() as a)
                ):
                    of[d] = a
    params = {p for p in f.params if isinstance(p, Array)}
    uses = {b: [_arrays_used(f, i, of) - params for i in b.instrs] for b in f.blocks}
    for b in f.blocks:
        t = b.terminator
        if isinstance(t, Return):
            uses[b].append({v for v in t.values if isinstance(v, Array)} - params)
    used_from: dict[Block, set[Array]] = {}
    for b in f.blocks:
        seen: set[Block] = set()
        work = list(b.successors())
        found: set[Array] = set()
        while work:
            s = work.pop()
            if s in seen:
                continue
            seen.add(s)
            for u in uses[s]:
                found |= u
            work.extend(s.successors())
        used_from[b] = found
    live: dict[tuple[int, int], list[Array]] = {}
    for b in f.blocks:
        later = set(used_from[b])
        for k in range(len(b.instrs) - 1, -1, -1):
            live[(id(b), k)] = sorted(
                (a for a in later if a.layout is not None), key=lambda a: id(a)
            )
            later |= uses[b][k]
    return live


def _saves(f: Function, re_entering: set[int]) -> int:
    """Put ``save``/``restore`` around each call in ``re_entering`` (by
    ``id``). Returns the most slots one call saves."""
    dom = Dominators(f)
    live = liveness(f, dom)
    arrays_live = _local_arrays_live(f)
    # A link is its block's name in MLOG: nothing to save (MINDUSTRY.md W1).
    links = {
        i.dests[0]
        for b in f.blocks
        for i in b.instrs
        if isinstance(i, Mindustry) and i.name == "link"
    }
    most = 0
    for b in dom.rpo:
        after_each = _live_after(b, live.live_out[b], live.carriers)
        out: list[Instr] = []
        for k, (i, after) in enumerate(zip(b.instrs, after_each, strict=True)):
            if id(i) not in re_entering:
                out.append(i)
                continue
            assert isinstance(i, Call)
            dests = set(i.defs())
            keep = sorted(
                (
                    v
                    for v in after
                    if v not in dests and v.type != ELEM_REF and v not in links
                ),
                key=lambda v: (v.hint, id(v)),
            )
            arrays = arrays_live[(id(b), k)]
            passed = [a for a in arrays if a in i.args or a in i.dests]
            if passed:
                raise StorageError(
                    f"function '{f.name}' passes its local array "
                    f"'{passed[0].hint or 'array'}' to a recursive call, "
                    "which isn't supported"
                )
            save = Save(keep, ret=True, arrays=arrays)
            most = max(most, save.slots)
            out.extend([save, i, Restore(keep, ret=True, arrays=arrays)])
        b.instrs = out
    return most


def _non_null(v: Value) -> bool:
    return v.type in (BOOL,) or isinstance(v.type, EnumType) or v.range is not None


def _array_in_memory(a: Array, keeps_object: bool) -> bool:
    """Whether every element of ``a`` can be saved in a memory block."""
    if a.element == BOOL or isinstance(a.element, EnumType) or keeps_object:
        return True
    if a.element != NUMBER:
        return False
    # Storage selection put a number array in memory only if no element can
    # be null (STORAGE.md §5.2).
    return keeps_object or isinstance(a.layout, Memory)


def _stack(
    program: Program,
    saved: list[Value],
    stack_block: str | None,
    arrays: list[Array] | None = None,
) -> Stack:
    storage = program.storage
    assert storage is not None
    recursive = ", ".join(
        sorted(n for n, f in program.functions.items() if f.strategy == "stack")
    )
    # Memory that keeps null keeps every value (STORAGE.md §8.4).
    numbers = storage.keeps_object or all(
        v.type == NUMBER or v.type == BOOL or isinstance(v.type, EnumType)
        for v in saved
    )
    non_null = storage.keeps_object or all(_non_null(v) for v in saved)
    in_memory = all(_array_in_memory(a, storage.keeps_object) for a in arrays or [])
    if stack_block is not None and numbers and non_null and in_memory:
        if stack_block in storage.memory:
            raise StorageError(
                f"--stack {stack_block} is also used for arrays (--memory)"
            )
        # What memory holding numbers only would have refused.
        plain = (
            all(
                v.type == NUMBER or v.type == BOOL or isinstance(v.type, EnumType)
                for v in saved
            )
            and all(_non_null(v) for v in saved)
            and all(_array_in_memory(a, False) for a in arrays or [])
        )
        return Stack(
            Memory(stack_block, 0), block_capacity(stack_block), objects=not plain
        )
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
    if stack is not None and stack in program.links:
        raise StorageError(
            f"'{stack}' is linked in the program, so it can't also hold the "
            "stack (MINDUSTRY.md W1)"
        )
    graph = call_graph(program)
    saved: list[Value] = []
    saved_arrays: list[Array] = []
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
            saved_arrays += [
                a
                for b in f.blocks
                for i in b.instrs
                if isinstance(i, Save)
                for a in i.arrays
            ]
    if any(
        isinstance(i, Save)
        for f in program.functions.values()
        for b in f.blocks
        for i in b.instrs
    ):
        program.stack = _stack(program, saved, stack, saved_arrays)
        unchecked_saves(program) or covered_saves(program)
    return program
