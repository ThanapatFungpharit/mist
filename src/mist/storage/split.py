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
    ELEM_REF,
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
    OpKind,
    Program,
    Return,
    Store,
    Symbol,
    Unreachable,
    Value,
)
from mist.opt.dom import Loop
from mist.opt.ranges import Passed, Ranges, integral_values, passed
from mist.opt.unroll import _clone
from mist.semantics.types import NUMBER

SIZE_MIN = 2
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
TABLE_MAX = 256
"""The largest array an access of which gets a jump table of its own."""
GAIN_MIN = 1.0
"""The fewest steps an execution such a table must save."""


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
    stops: bool = False
    """Whether there is one more arm, which stops the program, for an index
    out of range."""
    branches: bool = False
    """Whether each arm also copies the block's branch, which tests a loaded
    value: nothing is left of the block after the arms."""

    @property
    def reach(self) -> int:
        """The position after the last thing copied, the branch's being the
        one past the instructions."""
        return self.end + self.branches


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


def _branches(
    b: Block, at: int, end: int, uses: Mapping[Value, list[tuple[Block, int]]]
) -> bool:
    """Whether the arms for the access ``b.instrs[at:end]`` can each end with
    the block's branch, which then tests the element's variable itself: the
    branch takes a value loaded there, and nothing the arms would compute is
    used in another block."""
    t, size = b.terminator, len(b.instrs)
    if not isinstance(t, Branch) or size - at > REGION_MAX:
        return False
    loaded = {i.dest for i in b.instrs[at:end] if isinstance(i, Load)}
    if t.left not in loaded and t.right not in loaded:
        return False
    for i in b.instrs[end:]:
        if isinstance(i, (Call, CopyArray)):
            return False
        if isinstance(i, Elem) and any(isinstance(x, Value) for x in i.indices):
            return False
    return all(
        where is b
        for i in b.instrs[at:]
        for d in i.defs()
        for where, _ in uses.get(d, [])
    )


def _site(
    b: Block,
    at: int,
    e: Elem,
    uses: Mapping[Value, list[tuple[Block, int]]],
    branching: bool,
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
    branches = branching and _branches(b, at, end, uses)
    if branches:
        end = len(b.instrs)
    # Unchecked: the index is proven below the size where it is used, even if
    # the value's own range, from where it is computed, reaches further.
    last = int(min(r.hi, e.array.size - 1))
    return _Site(b, at, end, x, int(r.lo), last, branches=branches)


def _gain(
    f: Function,
    a: Array,
    weights: Mapping[Block, float],
    index_cost: float,
    branching: bool,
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
            site = _site(b, k, i, uses, branching)
            if site is None:
                return None
            steps += w * index_cost
            if k >= covered:
                steps -= w * DISPATCH
                covered = site.end
                for n in range(site.start, site.end):
                    d = b.instrs[n]
                    if isinstance(d, Load) and any(
                        where is not b or at >= site.reach
                        for where, at in uses.get(d.dest, [])
                    ):
                        steps -= w  # copied, for the code after the arms
                growth += (site.last - site.first) * (site.end - site.start + 2)
    return steps, growth


def _split(f: Function, s: _Site) -> None:
    """Split ``s.block`` into the tests, the arms and the rest."""
    b = s.block
    if s.stops or s.last - s.first >= SIZE_MAX:
        _truncate(f, s)
    uses = _uses(f)
    region = Block(instrs=b.instrs[s.start : s.end], terminator=b.terminator)
    rest = Block(instrs=b.instrs[s.end :], terminator=b.terminator)
    after = [] if s.branches else [rest]
    # The values computed in the arms and used later become parameters.
    out = [
        d
        for i in region.instrs
        for d in i.defs()
        if any(where is not b or n >= s.reach for where, n in uses.get(d, []))
    ]
    sub: dict[Value, Operand] = {}
    for d in out:
        p = Value(d.type, d.hint, d.range)
        rest.params.append(p)
        sub[d] = p
    if not s.branches:
        region.terminator = Jump(Edge(rest, list[Operand](out)))
    for other in [*after, *(x for x in f.blocks if x is not b)] if out else []:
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
    if s.stops or len(arms) > SIZE_MAX:
        tested = _tree(b, s, arms)
        at = f.blocks.index(b) + 1
        f.blocks[at:at] = [*tested, *arms, *after]
        return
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
    f.blocks[at:at] = [*tests[1:], *arms, *after]


def _truncate(f: Function, s: _Site) -> None:
    """Truncate the index as the access would (STORAGE.md M3), unless it is
    an integer: the tests compare it. Only the elements take the truncated
    number: in ``a[i] += i``, what is added keeps its fraction."""
    if s.index in integral_values(f):
        return
    whole = Value(NUMBER, "index")
    s.block.instrs.insert(
        s.start, Op(whole, OpKind.BIT_OR, [s.index, Const(0, NUMBER)])
    )
    s.start, s.end = s.start + 1, s.end + 1
    for i in s.block.instrs[s.start : s.end]:
        if isinstance(i, Elem):
            i.replace_uses({s.index: whole})
    s.index = whole


def _tree(b: Block, s: _Site, arms: list[Block]) -> list[Block]:
    """Tests from ``b`` that halve the arms, so that the estimate (CODEGEN.md
    G11) takes each arm to run as often as another: they become one ``read
    @counter`` whatever their shape. Returns the blocks made."""
    made: list[Block] = []

    def new() -> Block:
        made.append(Block())
        return made[-1]

    def halve(test: Block, lo: int, hi: int) -> None:
        """``test`` goes to the arm of an index in ``lo..hi``."""
        mid = (lo + hi) // 2
        sides = [
            arms[n - s.first] if n == m else new()
            for n, m in ((lo, mid), (mid + 1, hi))
        ]
        test.terminator = Branch(
            Cmp.LESS_THAN,
            s.index,
            Const(mid + 1, NUMBER),
            Edge(sides[0]),
            Edge(sides[1]),
        )
        for side, (n, m) in zip(sides, ((lo, mid), (mid + 1, hi)), strict=True):
            if n != m:
                halve(side, n, m)

    if s.stops:
        # An element out of range: storage selection makes it stop there.
        out = new()
        e = next(i for i in arms[0].instrs if isinstance(i, Elem))
        out.instrs = [Elem(Value(ELEM_REF), e.array, [Const(-1, NUMBER)])]
        out.terminator = Unreachable()
        for cmp, bound in ((Cmp.LESS_THAN, s.first), (Cmp.GREATER_THAN, s.last)):
            inside = new()
            b.terminator = Branch(
                cmp, s.index, Const(bound, NUMBER), Edge(out), Edge(inside)
            )
            b = inside
    if len(arms) == 1:
        b.terminator = Jump(Edge(arms[0]))
    else:
        halve(b, s.first, s.last)
    return made


@dataclass
class _Table:
    """An access that may get a jump table of its own."""

    site: _Site
    array: Array
    gain: float
    """The steps a run it is expected to save."""
    growth: int


def _region(
    b: Block, at: int, uses: Mapping[Value, list[tuple[Block, int]]]
) -> int | None:
    """Where the instructions each arm copies for the access ``b.instrs[at]``
    end, as for ``_site``, whatever is known of the index; ``None`` where the
    element leaves the block, or another run-time index is used on the way."""
    e = b.instrs[at]
    assert isinstance(e, Elem)
    end, k = at + 1, at
    while k < end:
        i = b.instrs[k]
        if isinstance(i, (Call, CopyArray)):
            return None
        if isinstance(i, Elem):
            if any(isinstance(x, Value) for x in i.indices) and i.indices != e.indices:
                return None
            for where, n in uses.get(i.dest, []):
                if where is not b or n >= len(b.instrs):
                    return None
                end = max(end, n + 1)
        elif isinstance(i, Load):
            rest = uses.get(i.dest, [])
            if len(rest) == 1 and rest[0][0] is b and rest[0][1] < len(b.instrs):
                n = rest[0][1]
                if n < at + REGION_MAX and not isinstance(
                    b.instrs[n], (Call, CopyArray, Elem)
                ):
                    end = max(end, n + 1)
        k += 1
        if end - at > REGION_MAX:
            return None
    return end


def _tables(
    f: Function, weights: Mapping[Block, float], branching: bool
) -> list[_Table]:
    """The accesses of ``f`` at a run-time index that a jump table would run
    in fewer steps than a ``lookup``, a ``sensor`` and the bounds checks."""
    uses = _uses(f)
    written = {i.elem for _, _, i in _instrs(f) if isinstance(i, Store)}
    # A constant string is better for an array nothing writes (§5.8).
    changing = {
        i.array
        for _, _, i in _instrs(f)
        if isinstance(i, Elem)
        and i.dest in written
        and any(isinstance(x, Value) for x in i.indices)
    }
    if not changing:
        return []
    ranges = Ranges(f)
    integral = integral_values(f)
    found: list[_Table] = []
    for b in ranges.dom.rpo:
        checked: list[Passed] = []
        covered = 0
        for at, e in enumerate(b.instrs):
            before = list(checked)
            checked.extend(passed(e))
            if at < covered or not isinstance(e, Elem) or len(e.indices) != 1:
                continue
            (x,), n = e.indices, e.array.size
            if not isinstance(x, Value) or e.array not in changing:
                continue
            if not SIZE_MIN <= n <= TABLE_MAX:
                continue
            end = _region(b, at, uses)
            if end is None:
                continue
            branches = branching and _branches(b, at, end, uses)
            if branches:
                end = len(b.instrs)
            copied = b.instrs[at:end]
            own = [i for i in copied if isinstance(i, Elem) and i.indices == e.indices]
            refs = {i.dest for i in own}
            first, last = 0, n - 1
            if any(i.array.size != n for i in own):
                continue
            gain = INDEX_KEYED * len({i.array for i in own}) - DISPATCH
            if any(i.checked for i in own):
                low, high = ranges.sides(x, n, b, before)
                gain += (not low) + (not high)
            r = ranges.at(x, b)
            if r is not None and r.integer:
                first, last = max(first, int(r.lo)), min(last, int(r.hi))
            if first > last:
                continue
            if x not in integral:
                gain -= 1
            # The tests need an arm for an index the range of the value
            # doesn't rule out, even one proven in range some other way, or
            # promised to be (S20). It costs no step.
            r = x.range
            stops = not (r is not None and r.integer and r.lo >= first and r.hi <= last)
            site = _Site(b, at, end, x, first, last, stops, branches)
            kept = int(branches)
            for i in copied:
                if isinstance(i, Elem):
                    continue
                kept += 1
                if isinstance(i, Load) and i.elem in refs:
                    if any(
                        where is not b or k >= site.reach
                        for where, k in uses.get(i.dest, [])
                    ):
                        continue  # copied, for the code after the arms
                    gain += 1
                    kept -= 1
                elif (
                    isinstance(i, Store)
                    and i.elem in refs
                    and any(isinstance(d, Op) and d.dest is i.value for d in copied)
                ):
                    gain += 1  # the operation writes the variable itself
                    kept -= 1
            covered = end
            if gain < GAIN_MIN:
                continue
            found.append(
                _Table(
                    site, e.array, gain * weights[b], (last - first + 1) * (kept + 1)
                )
            )
    return found


def split_accesses(program: Program, room: int, branching: bool) -> int:
    """Give the accesses to arrays by name a jump table each where that runs
    fewer steps, those that save the most for their lines first, while the
    copies add at most ``room`` instructions (STORAGE.md M10). With
    ``branching``, an arm may end with the block's branch. Returns how many
    got one."""
    from mist.storage.select import _recursive, _weights

    recursive = _recursive(program)
    functions = [
        f
        for f in [*program.functions.values(), program.main]
        if f.name not in recursive
    ]
    found = [(f, t) for f in functions for t in _tables(f, _weights(f), branching)]
    found.sort(key=lambda x: -x[1].gain / x[1].growth)
    chosen: list[tuple[Function, _Table]] = []
    for f, t in found:
        if t.growth <= room:
            room -= t.growth
            chosen.append((f, t))
    # The last of a block first: the others' positions stay right.
    for f, t in sorted(chosen, key=lambda x: -x[1].site.start):
        # An access split before this one may have renamed its index, which
        # it passes on as a parameter.
        e = t.site.block.instrs[t.site.start]
        assert isinstance(e, Elem)
        assert isinstance(e.indices[0], Value)
        t.site.index = e.indices[0]
        _split(f, t.site)
        program.branched += t.site.branches
    return len(chosen)


def split_arrays(program: Program, memory: bool, branching: bool) -> int:
    """Split the accesses to every small array where that is expected to run
    fewer instructions, by the weights storage selection compares strategies
    with (STORAGE.md M6). ``memory``: whether a memory block is given, which
    the array could use instead. ``branching``: as for ``split_accesses``. Returns the accesses split."""
    from mist.storage.select import _recursive, _weights

    recursive = _recursive(program)
    room = GROWTH_MAX
    count = 0
    for f in [*program.functions.values(), program.main]:
        if f.name in recursive:
            continue  # its variables are saved at each call
        for a in _candidates(program, f):
            found = _gain(
                f,
                a,
                _weights(f),
                INDEX_MEMORY if memory else INDEX_KEYED,
                branching,
            )
            if found is None or found[0] <= 0 or found[1] > room:
                continue
            room -= found[1]
            while (site := _next(f, a, branching)) is not None:
                _split(f, site)
                program.branched += site.branches
                count += 1
    return count


def _next(f: Function, a: Array, branching: bool) -> _Site | None:
    """The first access to ``a`` at a run-time index."""
    uses = _uses(f)
    for b, k, i in _instrs(f):
        if isinstance(i, Elem) and i.array is a and isinstance(i.indices[0], Value):
            site = _site(b, k, i, uses, branching)
            assert site is not None  # ``_gain`` found one for each
            return site
    return None


__all__ = ("split_accesses", "split_arrays")
