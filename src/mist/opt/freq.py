"""A static estimate of how often each block runs (CODEGEN.md G11).

Code generation weighs its choices by how often lines run (loop layout,
tail duplication, the size report): DOCS §8.1 makes the instructions
executed the one objective. Nothing is known at compile time about the
world a program reads, so the estimate rests on the program's shape alone,
in the manner of Wu and Larus, "Static branch frequency and program
profile analysis" (MICRO 1994):

- **Edge probabilities.** A branch that stays in a loop or leaves it:
  ``T / (T + 1)`` to stay, for a loop that runs ``T`` times, ``T`` being
  the loop's trip count when the optimizer can tell it (``trip_count``)
  and ``LOOP_TRIPS`` otherwise. A branch out of a loop elsewhere (a
  ``break``) stays with ``LOOP_EXIT_STAY``. An edge into a block that ends
  in ``unreachable`` is never taken. Any other branch is even.
- **Block frequencies** per call of the function: the entry runs once,
  each loop is solved innermost first for its header's *cyclic
  probability* ``c``, the chance of coming back to it, so the header runs
  ``1 / (1 - c)`` times for each entry; then frequencies flow along the
  edges in reverse postorder, back edges left out.
- **Function frequencies** per run of the program: the entry function
  runs once, and each function as often as the blocks that call it, over
  the call graph from callers to callees. In a recursive cycle the calls
  from within are scaled so that it comes back to itself as a loop of
  ``LOOP_TRIPS`` trips does (``_recursion``): a function that only calls
  itself runs ``LOOP_TRIPS`` times as often as its calls from outside.

``solve`` gives the same block frequencies for any graph, by elimination:
code generation redirects edges (CODEGEN.md G11).

The constants are fixed, never fitted to a benchmark: the estimate only has
to order the lines well, and ``LOOP_TRIPS`` keeps an unknown loop at the
``10×`` of the estimate it replaces.
"""

from __future__ import annotations

from mist.calls.graph import call_graph
from mist.ir.nodes import Block, Branch, Call, Function, Program, Unreachable
from mist.opt.dom import Dominators, Loop, loops
from mist.opt.unroll import trip_count

LOOP_TRIPS = 10
"""The times a loop whose trip count isn't known is taken to run."""
LOOP_EXIT_STAY = 0.8
"""The chance that a branch out of a loop other than its test stays in it
(Wu and Larus's loop exit heuristic)."""
MAX_CYCLIC = 1 - 1 / 10_000
"""The highest chance of coming back to a loop's header: a loop that never
leaves still runs a finite number of times by the estimate."""


type Probabilities = dict[Block, dict[Block, float]]
"""For each block, the chance of going on to each successor."""


def _probabilities(f: Function, dom: Dominators, found: list[Loop]) -> Probabilities:
    """For each block, the chance of going to each successor."""
    innermost: dict[Block, Loop] = {}
    for loop in reversed(found):  # outermost first: inner loops overwrite
        for b in loop.blocks:
            innermost[b] = loop
    trips = {loop.header: trip_count(loop, dom, f) for loop in found}
    out: dict[Block, dict[Block, float]] = {}
    for b in dom.rpo:
        t = b.terminator
        targets = [e.target for e in t.edges()] if t is not None else []
        if not targets:
            out[b] = {}
            continue
        if isinstance(t, Branch) and len(set(targets)) == 2:
            share = _branch(b, t, dom, innermost, trips)
        else:
            share = [1 / len(targets)] * len(targets)
        # Never into a block that can't be reached.
        live = [
            p if not isinstance(s.terminator, Unreachable) else 0.0
            for s, p in zip(targets, share, strict=True)
        ]
        total = sum(live) or 1.0
        probs: dict[Block, float] = {}
        for s, p in zip(targets, live, strict=True):
            probs[s] = probs.get(s, 0.0) + p / total
        out[b] = probs
    return out


def _branch(
    b: Block,
    t: Branch,
    dom: Dominators,
    innermost: dict[Block, Loop],
    trips: dict[Block, int | None],
) -> list[float]:
    """The chances of a two-way branch's ``then`` and ``otherwise``."""
    then, other = t.then.target, t.otherwise.target
    # The innermost loop that one side leaves and the other doesn't.
    loop = innermost.get(b)
    while loop is not None:
        in_then, in_other = then in loop.blocks, other in loop.blocks
        if in_then != in_other:
            break
        loop = _parent(loop, innermost, b)
    if loop is None:
        return [0.5, 0.5]
    stays_then = then in loop.blocks
    if b is loop.header or b in loop.latches:
        n = trips.get(loop.header)
        n = LOOP_TRIPS if n is None else n
        stay = n / (n + 1)
    else:
        stay = LOOP_EXIT_STAY
    return [stay, 1 - stay] if stays_then else [1 - stay, stay]


def _parent(loop: Loop, innermost: dict[Block, Loop], b: Block) -> Loop | None:
    """The next loop out from ``loop`` that holds ``b``."""
    best: Loop | None = None
    for other in dict.fromkeys(innermost.values()):
        if (
            other is not loop
            and loop.blocks < other.blocks
            and b in other.blocks
            and (best is None or len(other.blocks) < len(best.blocks))
        ):
            best = other
    return best


def block_frequencies(f: Function) -> tuple[dict[Block, float], Probabilities]:
    """How often each block of ``f`` runs for each call of ``f``, and the
    edge probabilities they rest on."""
    dom = Dominators(f)
    found = loops(dom)  # innermost first
    probs = _probabilities(f, dom, found)
    cyclic: dict[Block, float] = {}

    def flow(head: Block, members: set[Block] | None) -> dict[Block, float]:
        freq: dict[Block, float] = {head: 1.0}
        for b in dom.rpo:
            if b is head or (members is not None and b not in members):
                continue
            inflow = 0.0
            # Once each: ``probs`` already adds up two edges to one block.
            for p in dict.fromkeys(dom.preds[b]):
                if dom.dominates(b, p):
                    continue  # a back edge: in the header's cyclic chance
                inflow += freq.get(p, 0.0) * probs.get(p, {}).get(b, 0.0)
            if b in cyclic:
                inflow /= 1 - cyclic[b]
            freq[b] = inflow
        return freq

    for loop in found:
        local = flow(loop.header, loop.blocks)
        back = sum(
            local.get(p, 0.0) * probs.get(p, {}).get(loop.header, 0.0)
            for p in dict.fromkeys(loop.latches)
        )
        cyclic[loop.header] = min(back, MAX_CYCLIC)
    entry = dom.rpo[0]
    freq = flow(entry, None)
    if entry in cyclic:
        scale = 1 / (1 - cyclic[entry])
        freq = {b: x * scale for b, x in freq.items()}
    return freq, probs


def program_frequencies(
    program: Program,
) -> tuple[dict[str, float], dict[str, tuple[dict[Block, float], Probabilities]]]:
    """How often each function runs per run of the program (the entry
    function is ``""``), and each function's ``block_frequencies``."""
    functions = {"": program.main, **program.functions}
    per = {name: block_frequencies(f) for name, f in functions.items()}
    blocks = {name: freq for name, (freq, _) in per.items()}
    calls: dict[str, dict[str, float]] = {}
    for name, f in functions.items():
        made: dict[str, float] = {}
        for b in f.blocks:
            w = blocks[name].get(b, 0.0)
            for i in b.instrs:
                if isinstance(i, Call) and i.function in functions:
                    made[i.function] = made.get(i.function, 0.0) + w
        calls[name] = made
    graph = call_graph(program)
    runs: dict[str, float] = dict.fromkeys(functions, 0.0)
    runs[""] = 1.0
    # ``postorder`` puts callees first, each cycle's members together: walk
    # it backwards, callers first. A cycle has its calls from outside by
    # the time its first member comes.
    order = ["", *reversed(graph.postorder)]
    done: set[str] = set()
    for name in order:
        if name in done:
            continue
        cycle = [n for n in order if n == name or graph.same_cycle(name, n)]
        if name in graph.recursive:
            solved = _recursion(cycle, {n: runs[n] for n in cycle}, calls)
            runs.update(solved)
        for n in cycle:
            done.add(n)
            for callee, w in calls[n].items():
                if callee not in cycle:
                    runs[callee] += runs[n] * w
    return runs, per


def solve[N](
    order: list[N], probs: dict[N, dict[N, float]], entry: N, runs: float = 1.0
) -> dict[N, float]:
    """How often each block of ``order`` runs when ``entry`` runs ``runs``
    times and control goes by ``probs``, exactly: each block runs as often
    as the flow into it. The graph may be any shape (code generation
    redirects edges, G11): its strongly connected components are solved
    in turn, each by elimination. A component that never leaves runs as
    a loop at ``MAX_CYCLIC`` does."""
    index: dict[N, int] = {}
    low: dict[N, int] = {}
    on: set[N] = set()
    stack: list[N] = []
    components: list[list[N]] = []
    known = set(order)

    def succ(b: N) -> list[N]:  # an edge never taken joins nothing
        return [s for s, p in probs.get(b, {}).items() if s in known and p > 0]

    for root in order:  # Tarjan's algorithm, without recursion
        if root in index:
            continue
        work = [(root, iter(succ(root)))]
        index[root] = low[root] = len(index)
        stack.append(root)
        on.add(root)
        while work:
            b, it = work[-1]
            for s in it:
                if s not in index:
                    index[s] = low[s] = len(index)
                    stack.append(s)
                    on.add(s)
                    work.append((s, iter(succ(s))))
                    break
                if s in on:
                    low[b] = min(low[b], index[s])
            else:
                work.pop()
                if work:
                    low[work[-1][0]] = min(low[work[-1][0]], low[b])
                if low[b] == index[b]:
                    component = []
                    while True:
                        x = stack.pop()
                        on.discard(x)
                        component.append(x)
                        if x is b:
                            break
                    components.append(component)
    inflow = dict.fromkeys(order, 0.0)
    inflow[entry] = runs
    freq: dict[N, float] = {}
    for component in reversed(components):  # callers' side first
        members = {b: k for k, b in enumerate(sorted(component, key=index.__getitem__))}
        nodes = list(members)
        k = len(nodes)
        inner: list[dict[int, float]] = [{} for _ in range(k)]
        leaves = 0.0
        for b in nodes:
            for s, p in probs.get(b, {}).items():
                if s in members:
                    row = inner[members[b]]
                    row[members[s]] = row.get(members[s], 0.0) + p
                else:
                    leaves += p
        if k > 1 or inner[0].get(0):
            if leaves <= 1e-12:  # never leaves: as a loop at the cap
                inner = [{j: p * MAX_CYCLIC for j, p in row.items()} for row in inner]
            values = solve_sparse(inner, [inflow[b] for b in nodes])
        else:
            values = [inflow[nodes[0]]]
        for b, w in zip(nodes, values, strict=True):
            freq[b] = w
            for s, p in probs.get(b, {}).items():
                if s not in members and s in inflow:
                    inflow[s] += w * p
    return freq


def solve_linear(inner: list[list[float]], outside: list[float]) -> list[float]:
    """The ``x`` with ``x = outside + innerᵀ x``, by Gaussian elimination;
    ``0`` where it has no solution."""
    return solve_sparse(
        [{j: p for j, p in enumerate(row) if p} for row in inner], outside
    )


def solve_sparse(inner: list[dict[int, float]], outside: list[float]) -> list[float]:
    """``solve_linear``, each row of ``inner`` given by its entries that
    aren't 0. A block goes on to one or two others, so nearly all are 0 and
    stay so: only the others are kept and worked on, in the order and with
    the arithmetic of elimination on full rows, so the result is the same to
    the last bit."""
    k = len(outside)
    rows: list[dict[int, float]] = [{i: 1.0} for i in range(k)]
    for j, entries in enumerate(inner):
        for i, p in entries.items():
            rows[i][j] = rows[i].get(j, 0.0) - p
    for i, x in enumerate(outside):
        rows[i][k] = x
    # The rows, by name, that have an entry in each column; the row at each
    # place, and the place of each row, as pivots swap them.
    having: list[set[int]] = [set() for _ in range(k + 1)]
    for i, row in enumerate(rows):
        for j in row:
            having[j].add(i)
    at = list(range(k))
    place = list(range(k))
    for c in range(k):
        # The largest entry, the first of equal ones.
        best, size = c, abs(rows[at[c]].get(c, 0.0))
        for r in having[c]:
            n = place[r]
            x = abs(rows[r][c])
            if n > c and (x > size or (x == size and n < best)):
                best, size = n, x
        at[c], at[best] = at[best], at[c]
        place[at[c]], place[at[best]] = c, best
        if size < 1e-12:
            continue
        pivot = rows[at[c]]
        entries = [(j, y) for j, y in pivot.items() if y]
        for r in list(having[c]):
            row = rows[r]
            if r == at[c] or not row[c]:
                continue
            f = row[c] / pivot[c]
            for j, y in entries:
                if j in row:
                    row[j] -= f * y
                else:
                    row[j] = 0.0 - f * y
                    having[j].add(r)
    out: list[float] = []
    for i in range(k):
        row = rows[at[i]]
        d = row.get(i, 0.0)
        out.append(max(row[k] / d, 0.0) if abs(d) >= 1e-12 else 0.0)
    return out


def _recursion(
    cycle: list[str], outside: dict[str, float], calls: dict[str, dict[str, float]]
) -> dict[str, float]:
    """How often each function of a recursive cycle runs, given its calls
    from outside: the calls within the cycle, scaled so that it comes back
    to itself with the chance ``(T - 1) / T`` of a loop of ``T =
    LOOP_TRIPS`` trips. A function that only calls itself runs ``T`` times
    as often as its calls from outside."""
    k = len(cycle)
    inner = [[calls[a].get(b, 0.0) for b in cycle] for a in cycle]
    # The cycle's growth per call (its matrix's spectral radius), by power
    # iteration on ``I + inner``, which converges even when the calls go
    # round in a ring.
    v = [1.0] * k
    radius = 0.0
    for _ in range(200):
        w = [v[j] + sum(v[i] * inner[i][j] for i in range(k)) for j in range(k)]
        top = max(w)
        if top <= 0:
            break
        radius = top / max(v) - 1
        v = [x / top for x in w]
    scale = (1 - 1 / LOOP_TRIPS) / radius if radius > 1e-12 else 1.0
    scaled = [[p * scale for p in row] for row in inner]
    solved = solve_linear(scaled, [outside[n] for n in cycle])
    return dict(zip(cycle, solved, strict=True))


__all__ = (
    "LOOP_EXIT_STAY",
    "LOOP_TRIPS",
    "Probabilities",
    "block_frequencies",
    "program_frequencies",
    "solve",
    "solve_linear",
    "solve_sparse",
)
