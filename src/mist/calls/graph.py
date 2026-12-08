"""The call graph and its cycles (CALLS.md §2)."""

from __future__ import annotations

from dataclasses import dataclass

from mist.ir.nodes import Call, Function, Program


def calls_of(f: Function) -> list[Call]:
    return [i for b in f.blocks for i in b.instrs if isinstance(i, Call)]


@dataclass
class CallGraph:
    edges: dict[str, list[str]]
    """The functions each function calls, in order, without repeats. The
    entry function is ``""``."""
    component: dict[str, int]
    """Each function's strongly connected component."""
    recursive: frozenset[str]
    """The functions on a cycle, including one that calls itself."""
    postorder: list[str]
    """Callees before their callers (within a cycle, in any order)."""

    def same_cycle(self, a: str, b: str) -> bool:
        return a in self.recursive and self.component.get(a) == self.component.get(b)


def call_graph(program: Program) -> CallGraph:
    edges: dict[str, list[str]] = {}
    for name, f in [("", program.main), *program.functions.items()]:
        edges[name] = list(dict.fromkeys(c.function for c in calls_of(f)))

    # Tarjan's algorithm, iteratively. Components come out callees first.
    index: dict[str, int] = {}
    low: dict[str, int] = {}
    on_stack: set[str] = set()
    stack: list[str] = []
    component: dict[str, int] = {}
    components: list[list[str]] = []
    counter = 0
    for root in edges:
        if root in index:
            continue
        work: list[tuple[str, int]] = [(root, 0)]
        while work:
            v, i = work.pop()
            if i == 0:
                index[v] = low[v] = counter
                counter += 1
                stack.append(v)
                on_stack.add(v)
            if i < len(edges[v]):
                work.append((v, i + 1))
                w = edges[v][i]
                if w not in index:
                    work.append((w, 0))
                elif w in on_stack:
                    low[v] = min(low[v], index[w])
                continue
            if low[v] == index[v]:
                members = []
                while True:
                    w = stack.pop()
                    on_stack.discard(w)
                    component[w] = len(components)
                    members.append(w)
                    if w == v:
                        break
                components.append(members)
            if work:
                parent = work[-1][0]
                low[parent] = min(low[parent], low[v])
    recursive = frozenset(
        name
        for members in components
        for name in members
        if len(members) > 1 or name in edges[name]
    )
    order = [name for members in components for name in members if name]
    return CallGraph(edges, component, recursive, order)
