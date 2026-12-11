"""Dominators and natural loops (OPTIMIZE.md §5).

The dominator tree is computed with the iterative algorithm of Cooper,
Harvey and Kennedy ("A Simple, Fast Dominance Algorithm"), over the blocks
reachable from the entry.
"""

from __future__ import annotations

from dataclasses import dataclass, field

from mist.ir.nodes import Block, Function


def _postorder(entry: Block) -> list[Block]:
    order: list[Block] = []
    visited = {entry}
    stack: list[tuple[Block, int]] = [(entry, 0)]
    while stack:
        block, i = stack.pop()
        successors = block.successors()
        if i < len(successors):
            stack.append((block, i + 1))
            s = successors[i]
            if s not in visited:
                visited.add(s)
                stack.append((s, 0))
        else:
            order.append(block)
    return order


class Dominators:
    """The dominator tree of a function's reachable blocks."""

    def __init__(self, f: Function):
        post = _postorder(f.entry)
        self.rpo: list[Block] = post[::-1]
        """The reachable blocks in reverse postorder."""
        index = {b: n for n, b in enumerate(post)}
        preds: dict[Block, list[Block]] = {b: [] for b in self.rpo}
        for b in self.rpo:
            for s in b.successors():
                preds[s].append(b)
        self.preds = preds
        entry = f.entry
        idom: dict[Block, Block] = {entry: entry}

        def intersect(a: Block, b: Block) -> Block:
            while a is not b:
                while index[a] < index[b]:
                    a = idom[a]
                while index[b] < index[a]:
                    b = idom[b]
            return a

        changed = True
        while changed:
            changed = False
            for b in self.rpo[1:]:
                # The nearest common ancestor of the predecessors doesn't
                # depend on their order. Deepest first, it climbs from each
                # to the next rather than from each to the top: a join of a
                # long `and` chain has hundreds of predecessors in a row.
                done = [p for p in preds[b] if p in idom]
                if len(done) > 2:
                    done.sort(key=index.__getitem__)
                new = done[0]
                for p in done[1:]:
                    new = intersect(p, new)
                if idom.get(b) is not new:
                    idom[b] = new
                    changed = True

        self.idom: dict[Block, Block | None] = {b: idom[b] for b in self.rpo}
        self.idom[entry] = None
        self.children: dict[Block, list[Block]] = {b: [] for b in self.rpo}
        for b in self.rpo[1:]:
            parent = self.idom[b]
            assert parent is not None
            self.children[parent].append(b)
        # Pre- and post-order numbers of the tree, for O(1) dominance tests.
        self._pre: dict[Block, int] = {}
        self._post: dict[Block, int] = {}
        counter = 0
        stack: list[tuple[Block, bool]] = [(entry, False)]
        while stack:
            b, leaving = stack.pop()
            counter += 1
            if leaving:
                self._post[b] = counter
                continue
            self._pre[b] = counter
            stack.append((b, True))
            stack.extend((c, False) for c in reversed(self.children[b]))

    def reachable(self, b: Block) -> bool:
        return b in self._pre

    def number(self, b: Block) -> int:
        """``b``'s number in a preorder walk of the tree: of the blocks that
        dominate another, the nearest has the highest number."""
        return self._pre[b]

    def dominates(self, a: Block, b: Block) -> bool:
        """Whether ``a`` dominates ``b`` (every block dominates itself)."""
        if a not in self._pre or b not in self._pre:
            return False
        return self._pre[a] <= self._pre[b] and self._post[b] <= self._post[a]

    def preorder(self) -> list[Block]:
        """The blocks in a preorder walk of the dominator tree."""
        order: list[Block] = []
        stack = [self.rpo[0]]
        while stack:
            b = stack.pop()
            order.append(b)
            stack.extend(reversed(self.children[b]))
        return order


@dataclass(eq=False)
class Loop:
    """A natural loop: the blocks of every back edge to ``header``."""

    header: Block
    blocks: set[Block] = field(default_factory=set)
    latches: list[Block] = field(default_factory=list)
    """The sources of the back edges."""

    def exits(self) -> list[Block]:
        """The blocks of the loop with a successor outside it."""
        return [
            b for b in self.blocks if any(s not in self.blocks for s in b.successors())
        ]


def loops(dom: Dominators) -> list[Loop]:
    """The natural loops, innermost first. Back edges to the same header
    form one loop."""
    found: dict[Block, Loop] = {}
    for b in dom.rpo:
        for s in b.successors():
            if dom.dominates(s, b):
                loop = found.setdefault(s, Loop(s, {s}))
                loop.latches.append(b)
                work = [b]
                while work:
                    x = work.pop()
                    if x not in loop.blocks:
                        loop.blocks.add(x)
                        work.extend(dom.preds[x])
    return sorted(found.values(), key=lambda lp: len(lp.blocks))
