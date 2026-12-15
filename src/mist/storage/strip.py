"""Strip-mining loops over spanned and packed arrays (STORAGE.md §5.6).

A spanned access ``a[i]`` finds its part with ``shr i, s``, the part's block
with a table read (``bank``), and its offset with ``and i, C - 1``. A packed
one finds its word with ``idiv i, 53`` and its bit with ``mod i, 53``. In a
loop whose counter ``i`` steps by 1, the part stays the same for ``C`` (or
53) iterations in a row. Splitting the loop at those boundaries makes the
part an invariant of an inner loop:

```text
entry:  ... outer(i0, ...)       ; every edge into the loop
outer(i', ...):   branch lessThan i', n ? chunk : exit(...)
chunk:  part = shr i', s        ; idiv i', K
        off0 = and i', C - 1    ; mod i', K
        end  = min (shl (part + 1), s), n      ; mul (part + 1), K
        jump inner(i', ..., off0)
inner(i, ..., off): branch lessThan i, end ? body : outer(i, ...)
body:   ... shr i, s is part, and i, C - 1 is off ...
latch:  jump inner(i + 1, ..., off + 1)
```

Loop-invariant code motion then moves the ``bank`` out of the inner loop,
into ``chunk``: an access in the loop costs nothing over memory but the
``off`` counter, shared by every access at ``i``.

**When.** The loop's header has no instructions and is its only exit; it
tests ``lessThan i, n`` with ``n`` defined outside the loop; its one latch
passes ``i + 1``; and ``i`` has a range from 0 up, so truncation, ``shr``,
``and``, ``idiv`` and ``mod`` all agree on it. Inside a chunk, ``i`` lies in
``[part · K, (part + 1) · K)``, so ``shr i, s`` (or ``idiv i, K``) is
``part``, and ``and i, C - 1`` (or ``mod i, K``) is ``i - part · K``,
which starts at ``off0`` and steps by 1 with ``i``. The loop must run at
least ``MIN_TRIPS`` times by its counter's range, so the outer loop's
instructions are paid back. The loop may have any number of edges in, as
when an ``if`` with no ``else`` falls into it: each goes to the outer
header with its own arguments.
"""

from __future__ import annotations

from dataclasses import dataclass

from mist.ir.nodes import (
    Bank,
    Block,
    Branch,
    Cmp,
    Const,
    Edge,
    Function,
    Jump,
    Op,
    Operand,
    OpKind,
    Program,
    Range,
    Value,
)
from mist.opt.dom import Dominators, Loop, loops
from mist.semantics.types import NUMBER

MIN_TRIPS = 8
"""The fewest iterations, by the counter's range, worth a split."""


@dataclass(frozen=True)
class _Chunk:
    """How an index splits into a part and an offset."""

    part: OpKind
    offset: OpKind
    part_arg: float
    offset_arg: float
    size: int

    def matches(self, op: Op, i: Value) -> str | None:
        """``"part"`` or ``"offset"`` if ``op`` computes that of ``i``."""
        if len(op.args) != 2 or op.args[0] is not i:
            return None
        k = op.args[1]
        if not isinstance(k, Const) or isinstance(k.value, (bool, str)):
            return None
        if op.kind is self.part and k.value == self.part_arg:
            return "part"
        if op.kind is self.offset and k.value == self.offset_arg:
            return "offset"
        return None


def _spanned(capacity: int) -> _Chunk:
    s = capacity.bit_length() - 1
    return _Chunk(OpKind.SHR, OpKind.BIT_AND, s, capacity - 1, capacity)


def _packed(per_word: int) -> _Chunk:
    return _Chunk(OpKind.IDIV, OpKind.MOD, per_word, per_word, per_word)


def strip_mine(program: Program, per_word: int) -> bool:
    """Split the loops over spanned and packed arrays at their parts'
    boundaries. Returns whether any loop was split."""
    changed = False
    for f in [program.main, *program.functions.values()]:
        split: set[Block] = set()
        while _split_one(f, per_word, split):
            changed = True
    return changed


def _split_one(f: Function, per_word: int, split: set[Block]) -> bool:
    dom = Dominators(f)
    for loop in loops(dom):
        if loop.header in split:
            continue
        shape = _shape(loop, dom)
        if shape is None:
            continue
        i, n, entries = shape
        chunks = _candidates(loop, i, per_word)
        if chunks:
            best = max(chunks, key=lambda c: chunks[c])
            _split(f, loop, i, n, entries, best)
            split.add(loop.header)
            return True
    return False


def _shape(loop: Loop, dom: Dominators) -> tuple[Value, Operand, list[Edge]] | None:
    """The counter, its bound and the edges into a loop that can be split."""
    h = loop.header
    t = h.terminator
    if (
        h.instrs
        or len(loop.latches) != 1
        or loop.exits() != [h]
        or not isinstance(t, Branch)
        or t.cmp is not Cmp.LESS_THAN
        or t.then.target not in loop.blocks
        or t.otherwise.target in loop.blocks
    ):
        return None
    i, n = t.left, t.right
    if not isinstance(i, Value) or i not in h.params:
        return None
    r = i.range
    if r is None or r.lo < 0 or r.hi - r.lo < MIN_TRIPS or r.hi > 2**31:
        return None
    if isinstance(n, Value) and any(
        n in b.params or _defines(b, n) for b in loop.blocks
    ):
        return None
    # Every edge into the loop, from a jump or either side of a branch. A
    # block that reaches the header twice is listed once among its preds.
    entries = [
        e
        for p in dict.fromkeys(dom.preds[h])
        if p not in loop.blocks and p.terminator is not None
        for e in p.terminator.edges()
        if e.target is h
    ]
    if not entries:
        return None
    (latch,) = loop.latches
    back = latch.terminator
    if not isinstance(back, Jump) or back.edge.target is not h:
        return None
    k = h.params.index(i)
    if not _is_increment(back.edge.args[k], i, loop):
        return None
    return i, n, entries


def _defines(b: Block, v: Value) -> bool:
    return any(v in x.defs() for x in b.instrs)


def _is_increment(v: Operand, i: Value, loop: Loop) -> bool:
    for b in loop.blocks:
        for x in b.instrs:
            if isinstance(x, Op) and x.dest is v:
                return (
                    x.kind is OpKind.ADD
                    and len(x.args) == 2
                    and i in x.args
                    and any(
                        isinstance(a, Const) and a.value == 1 and a.type == NUMBER
                        for a in x.args
                    )
                )
    return False


def _candidates(loop: Loop, i: Value, per_word: int) -> dict[_Chunk, int]:
    """Each way of splitting worth doing, with how many instructions in the
    loop it removes or makes invariant."""
    banks: dict[Value, int] = {}
    for b in loop.blocks:
        for x in b.instrs:
            if isinstance(x, Bank) and isinstance(x.part, Value):
                banks[x.part] = x.layout.capacity
    found: dict[_Chunk, int] = {}
    for b in loop.blocks:
        for x in b.instrs:
            if not isinstance(x, Op):
                continue
            if x.dest in banks:
                c = _spanned(banks[x.dest])
                if c.matches(x, i) == "part":
                    found[c] = found.get(c, 0) + 2  # shr and bank
            if x.kind is OpKind.IDIV:
                c = _packed(per_word)
                if c.matches(x, i) == "part":
                    found[c] = found.get(c, 0) + 1
    # A split needs the offsets too: count them.
    for c in list(found):
        found[c] += sum(
            1
            for b in loop.blocks
            for x in b.instrs
            if isinstance(x, Op) and c.matches(x, i) == "offset"
        )
    return found


def _split(
    f: Function, loop: Loop, i: Value, n: Operand, entries: list[Edge], c: _Chunk
) -> None:
    h = loop.header
    t = h.terminator
    assert isinstance(t, Branch)
    (latch,) = loop.latches
    back = latch.terminator
    assert isinstance(back, Jump)
    k = h.params.index(i)

    # The outer header: a copy of the header's parameters.
    params = [Value(p.type, p.hint, p.range) for p in h.params]
    outer = Block(params)
    ii = params[k]
    exit_edge = Edge(t.otherwise.target, list(t.otherwise.args))
    sub_out: dict[Value, Operand] = dict(zip(h.params, params, strict=True))
    chunk = Block()
    outer.terminator = Branch(Cmp.LESS_THAN, ii, n, Edge(chunk, []), exit_edge)
    exit_edge.args = [_sub(a, sub_out) for a in exit_edge.args]

    # The chunk: part, first offset and end.
    part = Value(NUMBER, "part", _part_range(i.range, c))
    # mod keeps a fraction of i: below size, not size - 1.
    integer = c.offset is OpKind.BIT_AND
    off0 = Value(NUMBER, "off", Range(0, c.size - 1 if integer else c.size, integer))
    nxt = Value(NUMBER)
    limit = Value(NUMBER)
    end = Value(NUMBER, "end")
    grow = OpKind.SHL if c.part is OpKind.SHR else OpKind.MUL
    chunk.instrs = [
        Op(part, c.part, [ii, Const(c.part_arg, NUMBER)]),
        Op(off0, c.offset, [ii, Const(c.offset_arg, NUMBER)]),
        Op(nxt, OpKind.ADD, [part, Const(1, NUMBER)]),
        Op(limit, grow, [nxt, Const(c.part_arg, NUMBER)]),
        Op(end, OpKind.MIN, [limit, n]),
    ]
    # The header sees one past the chunk's last offset, as the test fails.
    off = Value(NUMBER, "off", Range(0, c.size, integer))
    chunk.terminator = Jump(Edge(h, [*params, off0]))

    # The inner loop: the header tests the chunk's end and goes back out.
    h.params.append(off)
    h.terminator = Branch(
        Cmp.LESS_THAN, i, end, t.then, Edge(outer, list(h.params[:-1]))
    )
    step = Value(NUMBER, "off", Range(1, c.size, integer))
    latch.instrs.append(Op(step, OpKind.ADD, [off, Const(1, NUMBER)]))
    back.edge.args.append(step)
    for entry in entries:
        entry.target = outer

    # Inside: the part and the offset of i are the chunk's.
    sub_in: dict[Value, Operand] = {}
    for b in loop.blocks:
        kept = []
        for x in b.instrs:
            if isinstance(x, Op):
                which = c.matches(x, i)
                if which is not None:
                    sub_in[x.dest] = part if which == "part" else off
                    continue
            kept.append(x)
        b.instrs = kept
    for b in loop.blocks:
        for x in b.instrs:
            x.replace_uses(sub_in)
        assert b.terminator is not None
        b.terminator.replace_uses(sub_in)
    # Outside: the header's parameters are the outer header's.
    for b in f.blocks:
        if b in loop.blocks:
            continue
        for x in b.instrs:
            x.replace_uses(sub_out)
        assert b.terminator is not None
        b.terminator.replace_uses(sub_out)
    at = f.blocks.index(h)
    f.blocks[at:at] = [outer, chunk]


def _part_range(r: Range | None, c: _Chunk) -> Range | None:
    if r is None:
        return None
    return Range(int(r.lo) // c.size, int(r.hi) // c.size, True)


def _sub(a: Operand, sub: dict[Value, Operand]) -> Operand:
    return sub.get(a, a) if isinstance(a, Value) else a


__all__ = ("strip_mine",)
