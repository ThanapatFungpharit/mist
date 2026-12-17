"""Array move elimination (STORAGE.md §2, M1; IR.md §4.3).

``let b = a;``, an array returned from a call, and ``g[i] = [5, 6]`` lower to
``copy_array``. A copy costs a read and a write per element in every
strategy, so a copy is removed by making the two arrays one where nothing can
tell them apart.
"""

from __future__ import annotations

from mist.ir.nodes import (
    Array,
    Block,
    Call,
    CopyArray,
    Elem,
    Function,
    Instr,
    Load,
    Mindustry,
    Return,
    Store,
    Value,
)
from mist.opt.dom import Dominators
from mist.opt.util import indices_in_bounds


def _arrays(i: Instr | object, elem_array: dict[Value, Array]) -> list[Array]:
    """The arrays ``i`` reads or writes."""
    match i:
        case Elem(array=a):
            return [a]
        case Load(elem=e) | Store(elem=e):
            return [elem_array[e]] if e in elem_array else []
        case CopyArray(dest=d, src=s):
            return [d, s]
        case Call(dests=dests, args=args):
            return [a for a in [*dests, *args] if isinstance(a, Array)]
        case Return(values=values):
            return [v for v in values if isinstance(v, Array)]
    return []


def replace_array(i: Instr | object, old: Array, new: Array) -> None:
    match i:
        case Elem():
            if i.array is old:
                i.array = new
        case CopyArray():
            if i.dest is old:
                i.dest = new
            if i.src is old:
                i.src = new
        case Call():
            i.dests = [new if d is old else d for d in i.dests]
            i.args = [new if a is old else a for a in i.args]
        case Return():
            i.values = [new if v is old else v for v in i.values]


def _unknown_refs(f: Function, elem_array: dict[Value, Array]) -> bool:
    """Whether a load or store uses an element reference not made by an
    ``elem``: then accesses can't be attributed to arrays."""
    for b in f.blocks:
        for i in b.instrs:
            if isinstance(i, (Load, Store)) and i.elem not in elem_array:
                return True
    return False


class _Moves:
    def __init__(self, f: Function):
        self.f = f
        self.dom = Dominators(f)
        self.elem_array = {
            i.dest: i.array for b in f.blocks for i in b.instrs if isinstance(i, Elem)
        }
        self.params = {p for p in f.params if isinstance(p, Array)}

    def items(self, b: Block) -> list[Instr | object]:
        return [*b.instrs, b.terminator]

    def accesses(self, a: Array) -> list[tuple[Block, int]]:
        found = []
        for b in self.dom.rpo:
            for n, i in enumerate(self.items(b)):
                if a in _arrays(i, self.elem_array):
                    found.append((b, n))
        return found

    def reachable_after(self, b: Block) -> set[Block]:
        seen: set[Block] = set()
        work = list(b.successors())
        while work:
            x = work.pop()
            if x not in seen:
                seen.add(x)
                work.extend(x.successors())
        return seen

    def merge_whole(self, b: Block, n: int, c: CopyArray) -> bool:
        dst, src = c.dest, c.src
        if dst is src or dst in self.params or src in self.params:
            return False
        after = self.reachable_after(b)
        if b in after:  # the copy is in a loop: it runs again
            return False
        for x, m in self.accesses(dst):
            if (x is b and m < n) or (x is not b and not self.dom.dominates(b, x)):
                return False
        for x, m in self.accesses(src):
            if x in after or (x is b and m > n):
                return False
        del b.instrs[n]
        for x in self.f.blocks:
            for i in self.items(x):
                replace_array(i, dst, src)
        return True

    def retarget(self, b: Block, n: int, c: CopyArray) -> bool:
        dst, src = c.dest, c.src
        if src in self.params or src is dst:
            return False
        uses = self.accesses(src)
        if any(x is not b or m > n for x, m in uses):
            return False
        first = min(m for _, m in uses)
        between = b.instrs[first:n]
        for i in between:
            if isinstance(i, (Call, Mindustry, CopyArray)):
                return False
            if dst in _arrays(i, self.elem_array):
                return False
        # The destination indices must be defined before the first access.
        defined_late = {d for i in between for d in i.defs()}
        if any(isinstance(x, Value) and x in defined_late for x in c.dest_indices):
            return False
        prefix_checked = not indices_in_bounds(c.dest_indices, dst.dims)
        for i in between:
            if isinstance(i, Elem) and i.array is src:
                i.array = dst
                i.indices = [*c.dest_indices, *i.indices]
                # Unchecked only if neither part needs a check (S20).
                i.unsafe = (i.unsafe or (c.unsafe and prefix_checked)) and not (
                    i.checked or (prefix_checked and not c.unsafe)
                )
                i.checked = not i.unsafe and (i.checked or prefix_checked)
        del b.instrs[n]
        return True

    def run(self) -> bool:
        if _unknown_refs(self.f, self.elem_array):
            return False
        for b in self.dom.rpo:
            for n, i in enumerate(b.instrs):
                if not isinstance(i, CopyArray) or i.src_indices:
                    continue
                if not i.dest_indices and self.merge_whole(b, n, i):
                    return True
                if i.dest_indices and self.retarget(b, n, i):
                    return True
        return False


def eliminate_moves(f: Function) -> bool:
    """Remove ``copy_array``s by merging arrays. Returns whether ``f``
    changed."""
    changed = False
    while _Moves(f).run():
        changed = True
    return changed
