"""MLOG variable names for IR values (STORAGE.md §7, M7; DOCS §5.1).

Source names are never emitted. Each SSA value gets a generated name
``_v<slot>``, and within a function two values share a slot when
they are never live at the same time. Values are named in a preorder walk of
the dominator tree, each taking the lowest slot not held by a value live
just after its definition. On SSA this colors the interference graph with
as few slots as the most values live at once.

A block parameter prefers the slot of an argument passed to it, and an
argument the slot of its parameter, so the copy that leaving SSA puts on
that edge disappears. Element references get no
name: at run time a ``load`` or ``store`` reads the offset or key operand of
the ``address`` or ``key`` that made the reference, so a use of a reference
counts as a use of that operand, which stays live until the last use.

Across functions, slots are shared by functions that can't be active at the
same time (``name_values``).
"""

from __future__ import annotations

from dataclasses import dataclass

from mist.ir.nodes import (
    ELEM_REF,
    Address,
    Block,
    Branch,
    Function,
    Instr,
    Key,
    Mindustry,
    Program,
    Scalar,
    Terminator,
    Value,
)
from mist.opt.dom import Dominators, loops
from mist.semantics.mindustry import OPERATIONS

PREFIX = "_"
"""No content name, no MLOG built-in (they start with ``@``) and no number
starts with an underscore."""


_STARTS = frozenset(o.name for o in OPERATIONS.values() if o.starts)
"""Operations that set their result before they read their operands."""


def element_name(layout: Scalar, index: int) -> str:
    """The variable of element ``index`` of a scalarized array."""
    return f"{PREFIX}a{layout.id}_{index}"


def _named(v: Value) -> bool:
    return v.type != ELEM_REF


@dataclass
class Liveness:
    live_in: dict[Block, set[Value]]
    """Values live on entry to a block, not counting its parameters."""
    live_out: dict[Block, set[Value]]
    carriers: dict[Value, list[Value]]


def _carriers(f: Function) -> dict[Value, list[Value]]:
    """For each element reference, the values MLOG reads when it is used: the
    offset of an ``address`` and the block holding it, if a value, or the key
    of a ``key``. A ``load`` or ``store`` keeps those values live."""
    found: dict[Value, list[Value]] = {}
    for b in f.blocks:
        for i in b.instrs:
            match i:
                case Address(dest=d, offset=o, block=block):
                    found[d] = [x for x in (o, block) if isinstance(x, Value)]
                case Key(dest=d, name=Value() as n):
                    found[d] = [n]
    return found


def liveness(f: Function, dom: Dominators) -> Liveness:
    carriers = _carriers(f)
    live_in: dict[Block, set[Value]] = {b: set() for b in dom.rpo}
    live_out: dict[Block, set[Value]] = {b: set() for b in dom.rpo}
    changed = True
    while changed:
        changed = False
        for b in reversed(dom.rpo):
            out: set[Value] = set()
            t = b.terminator
            assert t is not None
            for e in t.edges():
                out |= live_in[e.target]
                out.update(a for a in e.args if isinstance(a, Value) and _named(a))
            live = _live_before(b, out, carriers)
            if out != live_out[b] or live != live_in[b]:
                live_out[b], live_in[b] = out, live
                changed = True
    return Liveness(live_in, live_out, carriers)


def _uses(x: Instr | Terminator, carriers: dict[Value, list[Value]]) -> list[Value]:
    found = []
    for u in x.uses():
        if not isinstance(u, Value):
            continue
        if _named(u):
            found.append(u)
        elif u in carriers:
            found.extend(carriers[u])
    return found


def _terminator_uses(b: Block) -> list[Value]:
    t = b.terminator
    if isinstance(t, Branch):
        return [u for u in (t.left, t.right) if isinstance(u, Value) and _named(u)]
    if t is None or t.edges():
        return []
    return _uses(t, {})  # return values


def _live_before(
    b: Block, out: set[Value], carriers: dict[Value, list[Value]]
) -> set[Value]:
    live = set(out) | set(_terminator_uses(b))
    for i in reversed(b.instrs):
        live -= set(i.defs())
        live |= set(_uses(i, carriers))
    return live - set(b.params)


def _live_after(
    b: Block, out: set[Value], carriers: dict[Value, list[Value]]
) -> list[set[Value]]:
    """The values live just after each instruction of ``b``."""
    after: list[set[Value]] = []
    live = set(out) | set(_terminator_uses(b))
    for i in reversed(b.instrs):
        after.append(set(live))
        live -= set(i.defs())
        live |= set(_uses(i, carriers))
    return after[::-1]


def _lowest(taken: set[int]) -> int:
    n = 0
    while n in taken:
        n += 1
    return n


def color(f: Function) -> dict[Value, int]:
    """A slot for every named value of ``f``; values live at the same time
    get different slots."""
    dom = Dominators(f)
    live = liveness(f, dom)
    slot: dict[Value, int] = {}
    depth = dict.fromkeys(dom.rpo, 0)
    for loop in loops(dom):
        for b in loop.blocks:
            depth[b] += 1
    # Each argument of a parameter, and each parameter of an argument, with
    # the weight of the copy that sharing a slot saves: ten times more for
    # each loop the edge is in.
    incoming: dict[Value, list[tuple[Value, int]]] = {}
    outgoing: dict[Value, list[tuple[Value, int]]] = {}
    siblings: dict[Value, list[Value]] = {}
    """For each argument, the other parameters of the edges it is passed on:
    holding one of their slots would make the edge's copies a cycle."""
    for b in dom.rpo:
        t = b.terminator
        assert t is not None
        for e in t.edges():
            weight = 10 ** min(depth[b], depth[e.target])
            for p, a in zip(e.target.params, e.args, strict=True):
                if isinstance(a, Value):
                    incoming.setdefault(p, []).append((a, weight))
                    outgoing.setdefault(a, []).append((p, weight))
                    siblings.setdefault(a, []).extend(
                        q for q in e.target.params if q is not p
                    )

    def preferred(v: Value) -> list[int]:
        """The slots that would save copies into or out of ``v``, the most
        saved first: in ``if x > best then { best = x; }`` in a loop, the
        value after the ``if`` takes ``best``'s slot, not ``x``'s, which
        would be copied back on every pass. A parameter without a slot yet
        will prefer those of its other arguments, so they count too, after
        the known ones: ``if c then { x = f(); }`` writes ``x``'s own name."""
        known: dict[int, int] = {}
        likely: dict[int, int] = {}
        for a, weight in incoming.get(v, []):
            if a in slot:
                known[slot[a]] = known.get(slot[a], 0) + weight
        for p, weight in outgoing.get(v, []):
            if p in slot:
                known[slot[p]] = known.get(slot[p], 0) + weight
                continue
            for a, w in incoming[p]:
                if a in slot:
                    likely[slot[a]] = likely.get(slot[a], 0) + min(weight, w)
        return [
            *sorted(known, key=lambda k: -known[k]),
            *sorted(likely, key=lambda k: -likely[k]),
        ]

    # Function parameters are all defined on entry.
    taken: set[int] = set()
    for p in f.params:
        if isinstance(p, Value) and _named(p):
            slot[p] = _lowest(taken)
            taken.add(slot[p])
    # A parameter that keeps its value across recursion has no save, so no
    # other value may take its slot (CALLS.md C9).
    reserved = {slot[p] for p in f.unchanged_params if p in slot}

    for b in dom.preorder():
        taken = {slot[v] for v in live.live_in[b] if v in slot} | reserved
        if b is f.entry:
            taken |= {slot[p] for p in f.params if isinstance(p, Value) and _named(p)}
        # Parameters whose preferred slot is free take it first, so that
        # one with no free preference doesn't take a sibling's.
        named = [p for p in b.params if _named(p)]
        for p in named:
            free = [x for x in preferred(p) if x not in taken]
            if free:
                slot[p] = free[0]
                taken.add(slot[p])
        for p in named:
            if p not in slot:
                slot[p] = _lowest(taken)
                taken.add(slot[p])
        after_each = _live_after(b, live.live_out[b], live.carriers)
        for i, after in zip(b.instrs, after_each, strict=True):
            if isinstance(i, Mindustry) and i.name == "link":
                continue  # written as the block's name (MINDUSTRY.md W1)
            defs = [d for d in i.defs() if _named(d)]
            if not defs:
                continue
            held = {slot[v] for v in after if v in slot and v not in defs} | reserved
            if isinstance(i, Mindustry) and i.name in _STARTS:
                # Its result is set before the operands are read
                # (MINDUSTRY.md §5.4): it can't share a name with one.
                held |= {slot[a] for a in i.args if isinstance(a, Value) and a in slot}
            # Results whose preferred slot is free take it first, as for
            # parameters: the others then can't take it.
            wanted: list[Value] = []
            for d in defs:
                free = [x for x in preferred(d) if x not in held]
                if free:
                    slot[d] = free[0]
                    held.add(slot[d])
                else:
                    wanted.append(d)
            for d in wanted:
                # Its parameter's slot is busy: don't take a slot that
                # another parameter of the same edge receives into, or the
                # copies would form a cycle (`t = x % y; (x, y) = (y, t)`
                # would swap through a temporary).
                avoid = {slot[q] for q in siblings.get(d, []) if q in slot}
                slot[d] = _lowest(held | avoid)
                held.add(slot[d])
    return slot


@dataclass
class Names:
    values: dict[Value, str]

    def __getitem__(self, v: Value) -> str:
        return self.values[v]


def _active_with(program: Program) -> dict[str, set[str]]:
    """For each function, the functions that can be active while it runs:
    those it can be reached from in the call graph. The entry function is
    ``""``."""
    from mist.calls.graph import call_graph

    edges = call_graph(program).edges
    reached: dict[str, set[str]] = {}
    for root in edges:
        seen: set[str] = set()
        work = list(edges[root])
        while work:
            g = work.pop()
            if g not in seen:
                seen.add(g)
                work.extend(edges[g])
        reached[root] = seen
    return {f: {a for a in edges if f in reached[a] and a != f} for f in edges}


def name_values(program: Program) -> Names:
    """A generated MLOG name ``_v<k>`` for every named value of ``program``.

    Within a function, values share a slot when they are never live at the
    same time (``color``). Across functions, two functions share slots when
    neither can be active while the other runs, because neither can be
    reached from the other in the call graph (STORAGE.md M7). Each function
    gets a base above every function that can be active with it; callers are
    placed before callees, and a recursive function's cycle is placed one
    function after another, since each can be active with the others."""
    from mist.calls.graph import call_graph

    functions = {"": program.main, **program.functions}
    colors = {name: color(f) for name, f in functions.items()}
    count = {name: max(c.values(), default=-1) + 1 for name, c in colors.items()}
    active = _active_with(program)
    base: dict[str, int] = {}
    for name in ["", *reversed(call_graph(program).postorder)]:
        base[name] = max(
            (base[a] + count[a] for a in active[name] if a in base), default=0
        )
    names: dict[Value, str] = {}
    for name, c in colors.items():
        for v, s in c.items():
            names[v] = f"{PREFIX}v{base[name] + s}"
    return Names(names)


__all__ = ("PREFIX", "Names", "color", "element_name", "liveness", "name_values")
