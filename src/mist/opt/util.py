"""Helpers shared by the passes."""

from __future__ import annotations

from mist.ir.nodes import Block, Edge, Function, Operand, Value


def predecessors(f: Function) -> dict[Block, list[Block]]:
    preds: dict[Block, list[Block]] = {b: [] for b in f.blocks}
    for b in f.blocks:
        for s in b.successors():
            if s in preds:
                preds[s].append(b)
    return preds


def incoming(f: Function) -> dict[Block, list[Edge]]:
    edges: dict[Block, list[Edge]] = {b: [] for b in f.blocks}
    for b in f.blocks:
        assert b.terminator is not None
        for e in b.terminator.edges():
            edges[e.target].append(e)
    return edges


def substitute(f: Function, sub: dict[Value, Operand]) -> None:
    """Replace every use of each key of ``sub`` by its value, following
    chains (``a -> b``, ``b -> c`` replaces ``a`` by ``c``)."""
    if not sub:
        return

    def resolve(x: Operand) -> Operand:
        seen = 0
        while isinstance(x, Value) and x in sub:
            x = sub[x]
            seen += 1
            assert seen <= len(sub), "substitution cycle"
        return x

    resolved: dict[Value, Operand] = {v: resolve(v) for v in sub}
    for b in f.blocks:
        for instr in b.instrs:
            instr.replace_uses(resolved)
        assert b.terminator is not None
        b.terminator.replace_uses(resolved)


def reorder(f: Function) -> bool:
    """Drop unreachable blocks and put the rest in reverse postorder, the
    first successor first. Returns whether any block was dropped."""
    entry = f.blocks[0]
    order: list[Block] = []
    visited = {entry}
    stack: list[tuple[Block, int]] = [(entry, 0)]
    while stack:
        block, i = stack.pop()
        successors = block.successors()[::-1]
        if i < len(successors):
            stack.append((block, i + 1))
            s = successors[i]
            if s not in visited:
                visited.add(s)
                stack.append((s, 0))
        else:
            order.append(block)
    dropped = len(order) != len(f.blocks)
    f.blocks = order[::-1]
    return dropped


def remove_trivial_params(f: Function) -> bool:
    """Remove block parameters whose arguments are all the same operand,
    or the parameter itself (a loop that doesn't change it)."""
    edges = incoming(f)
    sub: dict[Value, Operand] = {}

    def resolve(x: Operand) -> Operand:
        while isinstance(x, Value) and x in sub:
            x = sub[x]
        return x

    changed = True
    any_change = False
    while changed:
        changed = False
        for b in f.blocks:
            for i in range(len(b.params) - 1, -1, -1):
                p = b.params[i]
                values = {resolve(e.args[i]) for e in edges[b]} - {p}
                if len(values) == 1:
                    (sub[p],) = values
                    del b.params[i]
                    for e in edges[b]:
                        del e.args[i]
                    changed = any_change = True
    substitute(f, sub)
    return any_change
