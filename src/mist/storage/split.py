"""Small arrays updated through a jump table (STORAGE.md §5.9).

``a[i] += x`` on a keyed array runs five instructions: ``lookup``,
``sensor``, ``read``, ``op`` and ``write``. With ``i`` proven in range and
few elements, the block can instead split at the access into one arm for
each element:

```text
b:      ... branch equal i, 0 ? arm0 : test1
test1:  branch equal i, 1 ? arm1 : ...
arm0:   a[0] += x; jump rest
arm1:   a[1] += x; jump rest
rest:   ...
```

The tests become one ``read @counter`` (CODEGEN.md G4), and every index of
the array is now a constant, so its elements are variables of their own
(§5.1): ``read @counter``, ``op``, ``jump``.

An array is split only whole: if one access at a run-time index stays, the
elements can't be variables. The program grows by every arm: when it then
doesn't fit a processor, the compiler tries the same speed level without any
split (DECISIONS.md V8).
"""

from __future__ import annotations

from collections.abc import Mapping
from dataclasses import dataclass

from mist.ir.nodes import (
    Array,
    Block,
    Branch,
    Call,
    Cmp,
    Const,
    CopyArray,
    Edge,
    Elem,
    Function,
    Instr,
    Jump,
    Load,
    Op,
    Operand,
    Program,
    Return,
    Store,
    Symbol,
    Value,
)
from mist.opt.dom import Loop
from mist.opt.unroll import _clone
from mist.semantics.types import NUMBER

SIZE_MAX = 8
"""The largest array split: each access is copied once an element."""
REGION_MAX = 8
"""The most instructions an arm copies."""
GROWTH_MAX = 400
"""The most IR instructions the copies add to a program."""
DISPATCH = 2.0
"""Steps to reach an arm and to leave it."""
INDEX_KEYED = 2.0
"""Steps to find an element at run time: ``lookup`` and ``sensor``."""
INDEX_MEMORY = 0.0
"""The same in a memory block, at base 0."""


@dataclass
class _Site:
    """An access at a run-time index: ``block.instrs[start:end]`` is what
    each arm copies."""

    block: Block
    start: int
    end: int
    index: Value
    first: int
    last: int


def _instrs(f: Function) -> list[tuple[Block, int, Instr]]:
    return [(b, k, i) for b in f.blocks for k, i in enumerate(b.instrs)]


def _uses(f: Function) -> dict[Value, list[tuple[Block, int]]]:
    """Where each value is used: the block, and the instruction's position,
    the terminator's being past the last."""
    found: dict[Value, list[tuple[Block, int]]] = {}
    for b in f.blocks:
        used = [i.uses() for i in b.instrs]
        used.append(b.terminator.uses() if b.terminator is not None else [])
        for k, xs in enumerate(used):
            for x in xs:
                if isinstance(x, Value):
                    found.setdefault(x, []).append((b, k))
    return found


def _candidates(program: Program, f: Function) -> list[Array]:
    """The arrays of ``f`` that only its ``elem`` instructions touch, that a
    run-time index selects from and that are small enough."""
    shared = {p for p in f.params if isinstance(p, Array)}
    found: dict[Array, None] = {}
    for _, _, i in _instrs(f):
        match i:
            case CopyArray(dest=d, src=s):
                shared.update((d, s))
            case Call(dests=dests, args=args):
                shared.update(a for a in [*dests, *args] if isinstance(a, Array))
            case Elem(array=a, indices=[Value()]) if 2 <= a.size <= SIZE_MAX:
                found[a] = None
            case _:
                pass
    for b in f.blocks:
        if isinstance(t := b.terminator, Return):
            shared.update(v for v in t.values if isinstance(v, Array))
    for g in [*program.functions.values(), program.main]:
        if g is not f:
            shared.update(i.array for _, _, i in _instrs(g) if isinstance(i, Elem))
    return [a for a in found if a not in shared]


def _site(
    b: Block, at: int, e: Elem, uses: Mapping[Value, list[tuple[Block, int]]]
) -> _Site | None:
    """What to copy for ``e``, instruction ``at`` of ``b``: up to the last
    use of every element selected there, and the one instruction that takes a
    loaded value, so it needs no copy of its own."""
    x = e.indices[0]
    if e.checked or len(e.indices) != 1 or not isinstance(x, Value):
        return None
    r = x.range
    if r is None or not r.integer or r.lo < 0:
        return None
    end, k = at + 1, at
    while k < end:
        i = b.instrs[k]
        if isinstance(i, Elem):
            for where, n in uses.get(i.dest, []):
                if where is not b or n >= len(b.instrs):
                    return None
                end = max(end, n + 1)
        elif isinstance(i, Load):
            # An instruction that takes the loaded value reads the variable.
            rest = uses.get(i.dest, [])
            if len(rest) == 1 and rest[0][0] is b and rest[0][1] < len(b.instrs):
                n = rest[0][1]
                if not isinstance(b.instrs[n], Call) and n < at + REGION_MAX:
                    end = max(end, n + 1)
        k += 1
        if end - at > REGION_MAX:
            return None
    # Unchecked: the index is proven below the size where it is used, even if
    # the value's own range, from where it is computed, reaches further.
    return _Site(b, at, end, x, int(r.lo), int(min(r.hi, e.array.size - 1)))


def _gain(
    f: Function,
    a: Array,
    weights: Mapping[Block, float],
    index_cost: float,
) -> tuple[float, int] | None:
    """The steps a run that splitting ``a`` is expected to save, and the
    instructions it adds, or ``None`` if an access can't be split."""
    uses = _uses(f)
    refs = {i.dest: i for _, _, i in _instrs(f) if isinstance(i, Elem) and i.array is a}
    stores = [i for _, _, i in _instrs(f) if isinstance(i, Store) and i.elem in refs]
    if not any(isinstance(refs[i.elem].indices[0], Value) for i in stores) and all(
        isinstance(i.value, (Const, Symbol)) for i in stores
    ):
        return None  # a constant string is better (§5.8)
    steps, growth = 0.0, 0
    for b in f.blocks:
        covered = 0
        for k, i in enumerate(b.instrs):
            w = weights[b]
            if isinstance(i, (Load, Store)) and i.elem in refs:
                # An access to memory or a key is an instruction; one to a
                # variable is often part of the operation beside it.
                steps += w
                alone = isinstance(i, Store) and not (
                    isinstance(i.value, Value)
                    and any(isinstance(d, Op) and i.value is d.dest for d in b.instrs)
                )
                if alone:
                    steps -= w
            if not (isinstance(i, Elem) and i.array is a):
                continue
            if not isinstance(i.indices[0], Value):
                continue
            site = _site(b, k, i, uses)
            if site is None:
                return None
            steps += w * index_cost
            if k >= covered:
                steps -= w * DISPATCH
                covered = site.end
                for n in range(site.start, site.end):
                    d = b.instrs[n]
                    if isinstance(d, Load) and any(
                        where is not b or at >= site.end
                        for where, at in uses.get(d.dest, [])
                    ):
                        steps -= w  # copied, for the code after the arms
                growth += (site.last - site.first) * (site.end - site.start + 2)
    return steps, growth


def _split(f: Function, s: _Site) -> None:
    """Split ``s.block`` into the tests, the arms and the rest."""
    b = s.block
    uses = _uses(f)
    region = Block(instrs=b.instrs[s.start : s.end])
    rest = Block(instrs=b.instrs[s.end :], terminator=b.terminator)
    # The values computed in the arms and used later become parameters.
    out = [
        d
        for i in region.instrs
        for d in i.defs()
        if any(where is not b or n >= s.end for where, n in uses.get(d, []))
    ]
    sub: dict[Value, Operand] = {}
    for d in out:
        p = Value(d.type, d.hint, d.range)
        rest.params.append(p)
        sub[d] = p
    region.terminator = Jump(Edge(rest, list[Operand](out)))
    for other in [rest, *(x for x in f.blocks if x is not b)]:
        for i in other.instrs:
            i.replace_uses(sub)
        if other.terminator is not None:
            other.terminator.replace_uses(sub)
    arms: list[Block] = []
    for k in range(s.first, s.last + 1):
        arm = _clone(Loop(region, {region}), [region])[0][region]
        index: dict[Value, Operand] = {s.index: Const(k, NUMBER)}
        for i in arm.instrs:
            i.replace_uses(index)
        assert arm.terminator is not None
        arm.terminator.replace_uses(index)
        arms.append(arm)
    b.instrs = b.instrs[: s.start]
    tests = [b, *(Block() for _ in arms[2:])]
    for k, test in enumerate(tests[: len(arms) - 1]):
        last = k == len(arms) - 2
        test.terminator = Branch(
            Cmp.EQUAL,
            s.index,
            Const(s.first + k, NUMBER),
            Edge(arms[k]),
            Edge(arms[k + 1] if last else tests[k + 1]),
        )
    if len(arms) == 1:
        b.terminator = Jump(Edge(arms[0]))
    at = f.blocks.index(b) + 1
    f.blocks[at:at] = [*tests[1:], *arms, rest]


def split_arrays(program: Program, memory: bool) -> int:
    """Split the accesses to every small array where that is expected to run
    fewer instructions, by the weights storage selection compares strategies
    with (STORAGE.md M6). ``memory``: whether a memory block is given, which
    the array could use instead. Returns the accesses split."""
    from mist.storage.select import _recursive, _weights

    recursive = _recursive(program)
    room = GROWTH_MAX
    count = 0
    for f in [*program.functions.values(), program.main]:
        if f.name in recursive:
            continue  # its variables are saved at each call
        for a in _candidates(program, f):
            found = _gain(f, a, _weights(f), INDEX_MEMORY if memory else INDEX_KEYED)
            if found is None or found[0] <= 0 or found[1] > room:
                continue
            room -= found[1]
            while (site := _next(f, a)) is not None:
                _split(f, site)
                count += 1
    return count


def _next(f: Function, a: Array) -> _Site | None:
    """The first access to ``a`` at a run-time index."""
    uses = _uses(f)
    for b, k, i in _instrs(f):
        if isinstance(i, Elem) and i.array is a and isinstance(i.indices[0], Value):
            site = _site(b, k, i, uses)
            assert site is not None  # ``_gain`` found one for each
            return site
    return None


__all__ = ("split_arrays",)
