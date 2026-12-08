"""Control-flow simplification (OPTIMIZE.md §6, O9)."""

from __future__ import annotations

from mist.ir.nodes import Block, Branch, Function, Jump, Value
from mist.opt.util import predecessors, reorder, substitute


def _same_edges(t: Branch) -> bool:
    return t.then.target is t.otherwise.target and t.then.args == t.otherwise.args


def simplify_cfg(f: Function) -> bool:
    changed = False

    # A branch whose two edges are identical is a jump.
    for b in f.blocks:
        t = b.terminator
        if isinstance(t, Branch) and _same_edges(t):
            b.terminator = Jump(t.then)
            changed = True

    # Jump threading: skip blocks that only jump on. A skipped block may
    # have parameters if they are used only in its own jump: the edge then
    # passes on what the block would have.
    entry = f.blocks[0]
    used_elsewhere = _params_used_elsewhere(f)
    for b in f.blocks:
        assert b.terminator is not None
        for e in b.terminator.edges():
            seen: set[Block] = set()
            while True:
                t = e.target
                term = t.terminator
                if (
                    t is entry
                    or t in seen
                    or t.instrs
                    or not isinstance(term, Jump)
                    or term.edge.target is t
                    or any(p in used_elsewhere for p in t.params)
                ):
                    break
                seen.add(t)
                mapping = dict(zip(t.params, e.args, strict=True))
                e.target = term.edge.target
                e.args = [
                    mapping.get(a, a) if isinstance(a, Value) else a
                    for a in term.edge.args
                ]
                changed = True

    # Merge a block into its only predecessor when that one only jumps to it.
    merged = True
    while merged:
        merged = False
        preds = predecessors(f)
        for c in f.blocks:
            if c is entry or len(preds[c]) != 1:
                continue
            (p,) = preds[c]
            pt = p.terminator
            if p is c or not isinstance(pt, Jump) or pt.edge.target is not c:
                continue
            substitute(f, dict(zip(c.params, pt.edge.args, strict=True)))
            p.instrs.extend(c.instrs)
            p.terminator = c.terminator
            c.params, c.instrs, c.terminator = [], [], None
            f.blocks.remove(c)
            merged = changed = True
            break

    if reorder(f):
        changed = True
    return changed


def _params_used_elsewhere(f: Function) -> set[Value]:
    """Block parameters used anywhere but their own block's ``jump``."""
    params = {p for b in f.blocks for p in b.params}
    used: set[Value] = set()
    for b in f.blocks:
        for i in b.instrs:
            used.update(u for u in i.uses() if isinstance(u, Value) and u in params)
        t = b.terminator
        assert t is not None
        own = set(b.params) if isinstance(t, Jump) and not b.instrs else set()
        used.update(
            u for u in t.uses() if isinstance(u, Value) and u in params and u not in own
        )
    return used
