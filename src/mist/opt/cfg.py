"""Control-flow simplification (OPTIMIZE.md §6, O9)."""

from __future__ import annotations

from collections import deque
from heapq import heappop, heappush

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


def _operand_key(x: Operand) -> object:
    """Equal for operands that ``_same`` takes to be the same."""
    if isinstance(x, Const):
        return (type(x.value), x.value, x.type)
    return id(x)


def _condition_key(cmp: Cmp, left: Operand, right: Operand) -> object:
    """Equal for two conditions exactly when one says something about the
    other (``_implies``): the same operands, compared the same way or the
    opposite way."""
    return (min(cmp, cmp.negate()), _operand_key(left), _operand_key(right))


class Conditions:
    """The blocks that end in a branch, found by condition, for the facts
    that their arms settle (``_dominating``). Each list is nearest first:
    of the blocks that dominate a given one, the deepest in the tree."""

    def __init__(self, dom: Dominators):
        self.dom = dom
        found: dict[object, list[Block]] = {}
        for b in dom.rpo:
            t = b.terminator
            if not isinstance(t, Branch):
                continue
            keys = {
                _condition_key(t.cmp, t.left, t.right),
                _condition_key(_MIRRORED[t.cmp], t.right, t.left),
            }
            for key in keys:
                found.setdefault(key, []).append(b)
        for blocks in found.values():
            blocks.sort(key=dom.number, reverse=True)
        self.found = found

    def about(self, u: Branch) -> list[Block]:
        """The blocks whose branch may say something about ``u``'s."""
        return self.found.get(_condition_key(u.cmp, u.left, u.right), [])


def _direct(p: Block, e: Edge, u: Branch) -> bool | None:
    """Whether ``u``'s condition holds whenever edge ``e`` leaves ``p``,
    when ``e`` is an arm of a branch on the same condition."""
    t = p.terminator
    if isinstance(t, Branch) and _distinct(t):
        o = _implies(t, u)
        if o is not None:
            return o if e is t.then else not o
    return None


def _dominating(
    p: Block, u: Branch, conditions: Conditions, preds: dict[Block, list[Block]]
) -> bool | None:
    """Whether ``u``'s condition holds in ``p``, when ``p`` is dominated by
    an arm of a branch on the same condition (a block reached only from that
    arm). In SSA a condition on values defined before the branch holds
    wherever the arm dominates. The nearest such branch above ``p`` in the
    dominator tree decides, as a walk up the tree would find it."""
    dom = conditions.dom
    for d in conditions.about(u):
        if d is p or not dom.dominates(d, p):
            continue
        td = d.terminator
        if not isinstance(td, Branch) or not _distinct(td):
            continue
        o = _implies(td, u)
        if o is None:
            continue
        for arm, holds in ((td.then, o), (td.otherwise, not o)):
            if preds[arm.target] == [d] and dom.dominates(arm.target, p):
                return holds
    return None


def _known(
    p: Block,
    e: Edge,
    u: Branch,
    conditions: Conditions,
    preds: dict[Block, list[Block]],
) -> bool | None:
    """Whether ``u``'s condition holds whenever edge ``e`` leaves ``p``,
    if that is known: ``e`` is an arm of a branch on the same condition, or
    ``p`` is dominated by an arm of one."""
    holds = _direct(p, e, u)
    if holds is None:
        holds = _dominating(p, u, conditions, preds)
    return holds


class _Threading:
    """What branch threading asks of the graph, kept current as it moves
    edges. Predecessors and the reachable blocks are updated as each edge
    moves; dominators are computed again only when asked after a change.
    Most edges are settled by their own branch (``_direct``), and a long
    `and` or `or` chain moves hundreds of edges in a row (OPTIMIZE.md O9)."""

    def __init__(self, f: Function):
        self.f = f
        self.preds = predecessors(f)
        self._reach = _Reach(f, self.preds)
        self._conditions: Conditions | None = None

    def reachable(self, b: Block) -> bool:
        return self._reach.reachable(b)

    def conditions(self) -> Conditions:
        if self._conditions is None:
            self._conditions = Conditions(Dominators(self.f))
        return self._conditions

    def moved(self, b: Block, old: Block, new: Block) -> None:
        """An edge out of ``b`` now goes to ``new`` instead of ``old``. Only
        an edge from a reachable block moves, to a block reachable from the
        old target, so no block becomes reachable."""
        if old in self.preds:
            self.preds[old].remove(b)
        if new in self.preds:
            self.preds[new].append(b)
        self._reach.cut(b, old)
        self._conditions = None


class _Reach:
    """The blocks reachable from the entry, kept exact as edges are cut.

    Each reachable block but the entry hangs from a predecessor at a lower
    level, so following them always leads back to the entry. Cutting an edge
    can only lose the blocks that hung from it: each looks for another
    predecessor at a lower level, lowest level first, so every block below it
    is already settled. A block with no reachable predecessor is lost, and so
    are those that hung from it unless they find another. When a block has
    reachable predecessors but none lower, the set is computed again."""

    def __init__(self, f: Function, preds: dict[Block, list[Block]]):
        self.f = f
        self.preds = preds
        self._compute()

    def _compute(self) -> None:
        entry = self.f.entry
        self.level: dict[Block, int] = {entry: 0}
        self.parent: dict[Block, Block] = {}
        self.children: dict[Block, dict[Block, None]] = {entry: {}}
        queue = deque([entry])
        while queue:
            b = queue.popleft()
            for s in b.successors():
                if s not in self.level:
                    self.level[s] = self.level[b] + 1
                    self.parent[s] = b
                    self.children[s] = {}
                    self.children[b][s] = None
                    queue.append(s)

    def reachable(self, b: Block) -> bool:
        return b in self.level

    def cut(self, b: Block, j: Block) -> None:
        """An edge from ``b`` to ``j`` is gone."""
        if self.parent.get(j) is not b or b in self.preds.get(j, ()):
            return
        del self.parent[j]
        del self.children[b][j]
        heap = [(self.level[j], 0, j)]
        pending = {j}
        count = 1
        while heap:
            _, _, x = heappop(heap)
            pending.discard(x)
            support: Block | None = None
            undecided = False
            for p in self.preds.get(x, ()):
                if p not in self.level:
                    continue
                if p not in pending and self.level[p] < self.level[x]:
                    support = p
                    break
                undecided = True
            if support is not None:
                self.parent[x] = support
                self.children[support][x] = None
            elif undecided:
                self._compute()
                return
            else:
                del self.level[x]
                for c in self.children.pop(x):
                    del self.parent[c]
                    pending.add(c)
                    heappush(heap, (self.level[c], count, c))
                    count += 1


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
    facts = _Threading(f)
    for b in list(f.blocks):
        if not facts.reachable(b):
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
            holds = _direct(b, e, u)
            if holds is None:
                holds = _dominating(b, u, facts.conditions(), facts.preds)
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
            facts.moved(b, j, side.target)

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
