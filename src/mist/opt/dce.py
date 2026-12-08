"""Copy propagation and dead-code elimination (OPTIMIZE.md §3)."""

from __future__ import annotations

from mist.ir.nodes import (
    Array,
    Branch,
    Call,
    Const,
    Copy,
    Effect,
    Elem,
    Function,
    Instr,
    Load,
    Mindustry,
    Op,
    Operand,
    Return,
    Value,
)
from mist.opt.util import incoming, remove_trivial_params, substitute


def copy_propagation(f: Function) -> bool:
    """Replace each ``v = copy x`` by ``x``, and drop trivial parameters."""
    sub: dict[Value, Operand] = {}
    for b in f.blocks:
        kept = []
        for i in b.instrs:
            if isinstance(i, Copy):
                sub[i.dest] = i.src
            else:
                kept.append(i)
        b.instrs = kept
    substitute(f, sub)
    return remove_trivial_params(f) or bool(sub)


def _in_bounds(i: Elem) -> bool:
    """Whether an ``elem``'s indices are known to be in range, so removing
    it can't remove a bounds-check failure (IR.md §4.2)."""
    for index, size in zip(i.indices, i.array.dims, strict=True):
        if isinstance(index, Const) and isinstance(index.value, (int, float)):
            if not 0 <= int(index.value) < size:
                return False
        elif isinstance(index, Value) and index.range is not None:
            if not (0 <= index.range.lo and index.range.hi < size):
                return False
        else:
            return False
    return True


def _removable(i: Instr) -> bool:
    """Whether ``i`` may be removed when its results are unused."""
    match i:
        case Op() | Copy() | Load():
            return True
        case Elem():
            return _in_bounds(i)
        case Mindustry(effect=effect):
            return effect is not Effect.WRITES
        case Call():
            # Until call summaries (O6) say which arrays a callee writes.
            return False
    return False


def dead_code(f: Function) -> bool:
    """Remove unused results of removable instructions, and unused block
    parameters with their jump arguments."""
    live: set[Value] = set()
    work: list[Value] = []

    def use(x: Operand | Array) -> None:
        if isinstance(x, Value) and x not in live:
            live.add(x)
            work.append(x)

    definer: dict[Value, Instr] = {}
    param_at: dict[Value, tuple[int, list]] = {}
    edges = incoming(f)
    for b in f.blocks:
        for idx, p in enumerate(b.params):
            param_at[p] = (idx, edges[b])
        for i in b.instrs:
            for d in i.defs():
                definer[d] = i
            if not _removable(i):
                for u in i.uses():
                    use(u)
        assert b.terminator is not None
        # Branch conditions; jump arguments become live with their parameter.
        t = b.terminator
        if isinstance(t, Branch):
            use(t.left)
            use(t.right)
        elif isinstance(t, Return):
            for v in t.uses():
                use(v)

    while work:
        v = work.pop()
        if v in definer:
            for u in definer[v].uses():
                use(u)
        elif v in param_at:
            idx, in_edges = param_at[v]
            for e in in_edges:
                use(e.args[idx])

    changed = False
    for b in f.blocks:
        kept = []
        for i in b.instrs:
            if _removable(i) and not any(d in live for d in i.defs()):
                changed = True
                continue
            kept.append(i)
        b.instrs = kept
        for idx in range(len(b.params) - 1, -1, -1):
            if b.params[idx] not in live:
                del b.params[idx]
                for e in edges[b]:
                    del e.args[idx]
                changed = True
    return changed
