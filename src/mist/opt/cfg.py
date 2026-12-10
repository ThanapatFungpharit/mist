"""Control-flow simplification (OPTIMIZE.md §6, O9)."""

from __future__ import annotations

from mist.ir.nodes import (
    Block,
    Branch,
    Cmp,
    Const,
    Edge,
    Function,
    Jump,
    Operand,
    Value,
)
from mist.opt.dom import Dominators
from mist.opt.util import predecessors, reorder, substitute

_MIRRORED = {
    Cmp.EQUAL: Cmp.EQUAL,
    Cmp.NOT_EQUAL: Cmp.NOT_EQUAL,
    Cmp.LESS_THAN: Cmp.GREATER_THAN,
    Cmp.LESS_THAN_EQ: Cmp.GREATER_THAN_EQ,
    Cmp.GREATER_THAN: Cmp.LESS_THAN,
    Cmp.GREATER_THAN_EQ: Cmp.LESS_THAN_EQ,
}


def _same(a: Operand, b: Operand) -> bool:
    if isinstance(a, Const) and isinstance(b, Const):
        return a == b and type(a.value) is type(b.value)
    return a is b


def _implies(t: Branch, u: Branch) -> bool | None:
    """What ``t``'s condition being true says about ``u``'s: true, false, or
    ``None`` for nothing. Comparisons in MLOG never see NaN (an invalid
    number is ``null``), so a negated comparison is the opposite one."""
    forms = [(t.cmp, t.left, t.right), (_MIRRORED[t.cmp], t.right, t.left)]
    for cmp, left, right in forms:
        if _same(left, u.left) and _same(right, u.right):
            if cmp is u.cmp:
                return True
            if cmp.negate() is u.cmp:
                return False
    return None


def _distinct(t: Branch) -> bool:
    return t.then.target is not t.otherwise.target


def _known(
    p: Block,
    e: Edge,
    u: Branch,
    dom: Dominators,
    preds: dict[Block, list[Block]],
) -> bool | None:
    """Whether ``u``'s condition holds whenever edge ``e`` leaves ``p``,
    if that is known: ``e`` is an arm of a branch on the same condition, or
    ``p`` is dominated by an arm of one (a block reached only from that arm).
    In SSA a condition on values defined before the branch holds wherever
    the arm dominates."""
    t = p.terminator
    if isinstance(t, Branch) and _distinct(t):
        o = _implies(t, u)
        if o is not None:
            return o if e is t.then else not o
    x: Block | None = p
    while x is not None:
        d = dom.idom.get(x)
        if d is None or d is x:
            break
        td = d.terminator
        if isinstance(td, Branch) and _distinct(td):
            o = _implies(td, u)
            if o is not None:
                for arm, holds in ((td.then, o), (td.otherwise, not o)):
                    if preds[arm.target] == [d] and dom.dominates(arm.target, p):
                        return holds
        x = d
    return None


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

    # Branch threading: an edge into a block that only branches, on a
    # condition already settled where the edge leaves, goes straight to the
    # side the branch would take (OPTIMIZE.md O9).
    dom = Dominators(f)
    preds = predecessors(f)
    for b in list(f.blocks):
        if not dom.reachable(b):
            continue
        assert b.terminator is not None
        for e in b.terminator.edges():
            j = e.target
            u = j.terminator
            if (
                j is entry
                or j.instrs
                or not isinstance(u, Branch)
                or not _distinct(u)
                or any(p in used_elsewhere for p in j.params)
                or any(
                    isinstance(x, Value) and x in j.params for x in (u.left, u.right)
                )
            ):
                continue
            holds = _known(b, e, u, dom, preds)
            if holds is None:
                continue
            side = u.then if holds else u.otherwise
            if side.target is j:
                continue
            mapping = dict(zip(j.params, e.args, strict=True))
            e.target = side.target
            e.args = [
                mapping.get(a, a) if isinstance(a, Value) else a for a in side.args
            ]
            changed = True
            # Predecessors and dominators changed: the next edge's facts
            # must come from the graph as it is now.
            dom = Dominators(f)
            preds = predecessors(f)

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
