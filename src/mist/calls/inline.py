"""Inlining (CALLS.md §3, C2).

``inline`` functions are inlined at every call site, and so is any other
non-recursive function when ``k·B ≤ B + 1 + k·(p + 2)`` (DOCS §7.3), callees
first. An inlined function that is no longer called is removed.
"""

from __future__ import annotations

import dataclasses

from mist.calls.graph import call_graph, calls_of
from mist.ir.nodes import (
    Array,
    Block,
    Branch,
    Call,
    Copy,
    CopyArray,
    Edge,
    Elem,
    End,
    Function,
    Instr,
    Jump,
    Load,
    Mindustry,
    Op,
    Operand,
    Program,
    Return,
    Terminator,
    Unreachable,
    Value,
)


def size(f: Function) -> int:
    """``B``: the IR instructions and terminators of ``f``'s body, an estimate
    of its MLOG size."""
    return sum(len(b.instrs) + 1 for b in f.blocks)


def copies(call: Call) -> int:
    """``p``: the argument copies of a call. Arrays are passed by layout."""
    return sum(1 for a in call.args if not isinstance(a, Array))


def worth_inlining(f: Function, sites: int, p: int, speed: bool = False) -> bool:
    """C2. With ``speed``, every call is worth inlining: a call executes its
    argument copies, a jump and a return that the inlined body doesn't, and
    constant arguments fold into the copy (DOCS §8.1). The compiler falls
    back to the size rule when the program wouldn't fit."""
    b = size(f)
    return speed or f.inline or sites * b <= b + 1 + sites * (p + 2)


class _Cloner:
    """A copy of a callee's body for one call site."""

    def __init__(self, callee: Function, call: Call, cont: Block):
        self.callee = callee
        self.call = call
        self.cont = cont
        self.values: dict[Value, Operand] = {}
        self.defs: dict[Value, Value] = {}
        self.arrays: dict[Array, Array] = {}
        for p, a in zip(callee.params, call.args, strict=True):
            if isinstance(p, Array):
                assert isinstance(a, Array)
                self.arrays[p] = a
            else:
                assert not isinstance(a, Array)
                self.values[p] = a
        self.blocks = {b: Block() for b in callee.blocks}
        for b, nb in self.blocks.items():
            nb.params = [self.fresh(p) for p in b.params]

    def fresh(self, v: Value) -> Value:
        new = Value(v.type, v.hint, v.range)
        self.values[v] = new
        self.defs[v] = new
        return new

    def array(self, a: Array) -> Array:
        if a not in self.arrays:
            self.arrays[a] = Array(a.element, a.dims, a.hint)
        return self.arrays[a]

    def operand(self, x: Operand) -> Operand:
        return self.values.get(x, x) if isinstance(x, Value) else x

    def edge(self, e: Edge) -> Edge:
        return Edge(self.blocks[e.target], [self.operand(a) for a in e.args])

    def terminator(self, t: Terminator, out: list[Instr]) -> Terminator:
        match t:
            case Jump(edge=e):
                return Jump(self.edge(e))
            case Branch():
                return Branch(
                    t.cmp,
                    self.operand(t.left),
                    self.operand(t.right),
                    self.edge(t.then),
                    self.edge(t.otherwise),
                )
            case Return(values=values):
                scalars: list[Operand] = []
                for v, d in zip(values, self.call.dests, strict=True):
                    if isinstance(v, Array):
                        assert isinstance(d, Array)
                        out.append(CopyArray(d, [], self.array(v), []))
                    else:
                        scalars.append(self.operand(v))
                return Jump(Edge(self.cont, scalars))
            case Unreachable():
                return Unreachable()
            case End():
                raise AssertionError("'end' in a called function")
        raise AssertionError(t)

    def run(self) -> list[Block]:
        # Map every definition first: a use may come before its definition
        # in block order.
        for b in self.callee.blocks:
            for i in b.instrs:
                for d in i.defs():
                    if d not in self.values:
                        self.fresh(d)
        for b, nb in self.blocks.items():
            for i in b.instrs:
                nb.instrs.append(self.instr(i))
            assert b.terminator is not None
            nb.terminator = self.terminator(b.terminator, nb.instrs)
        return list(self.blocks.values())

    def instr(self, i: Instr) -> Instr:
        """Clone ``i``, with its definitions already mapped by ``run``."""
        # A shallow copy, as in ``unroll._copy_instr``.
        new = dataclasses.replace(i)
        new.replace_uses(self.values)
        match new:
            case Elem():
                new.dest = self.defs[new.dest]
                new.array = self.array(new.array)
            case Copy() | Op() | Load():
                new.dest = self.defs[new.dest]
            case Mindustry():
                new.dests = [self.defs[d] for d in new.dests]
            case CopyArray():
                new.dest = self.array(new.dest)
                new.src = self.array(new.src)
            case Call():
                new.dests = [
                    self.array(d) if isinstance(d, Array) else self.defs[d]
                    for d in new.dests
                ]
                new.args = [
                    self.array(a) if isinstance(a, Array) else a for a in new.args
                ]
        return new


def has_local_arrays(f: Function) -> bool:
    """Whether ``f`` uses an array that isn't one of its parameters."""
    params = {p for p in f.params if isinstance(p, Array)}
    for b in f.blocks:
        for i in b.instrs:
            match i:
                case Elem(array=a) if a not in params:
                    return True
                case CopyArray(dest=d, src=s) if d not in params or s not in params:
                    return True
                case Call(dests=ds, args=args) if any(
                    isinstance(a, Array) and a not in params for a in [*ds, *args]
                ):
                    return True
    return False


def inline_call(caller: Function, block: Block, call: Call, callee: Function) -> None:
    """Replace ``call`` in ``block`` of ``caller`` by a copy of ``callee``."""
    n = block.instrs.index(call)
    cont = Block(
        params=[d for d in call.dests if isinstance(d, Value)],
        instrs=block.instrs[n + 1 :],
        terminator=block.terminator,
    )
    body = _Cloner(callee, call, cont).run()
    block.instrs = block.instrs[:n]
    block.terminator = Jump(Edge(body[0]))
    at = caller.blocks.index(block) + 1
    caller.blocks[at:at] = [*body, cont]
    caller.world_effects = caller.world_effects or callee.world_effects


def inline_calls(program: Program, speed: bool = False) -> bool:
    """Inline what C2 says to, callees first (every non-recursive function
    with ``speed``). Returns whether anything was inlined."""
    graph = call_graph(program)
    every = [program.main, *program.functions.values()]
    changed = False
    for name in graph.postorder:
        if name in graph.recursive or name not in program.functions:
            continue
        callee = program.functions[name]
        sites = [
            (f, b, i)
            for f in every
            if f is not callee
            for b in f.blocks
            for i in b.instrs
            if isinstance(i, Call) and i.function == name
        ]
        if not sites:
            continue
        p = max(copies(c) for _, _, c in sites)
        if not worth_inlining(callee, len(sites), p, speed):
            continue
        # Local arrays would become the recursive caller's, which need a
        # stack to hold whole arrays (CALLS.md §6): keep those calls.
        local = has_local_arrays(callee)
        kept = False
        inlined = 0
        body = size(callee)
        for f, b, c in sites:
            if local and f is not program.main and f.name in graph.recursive:
                kept = True
                continue
            # An earlier site in the same block moved later ones.
            block = next(x for x in f.blocks if c in x.instrs)
            inline_call(f, block, c, callee)
            changed = True
            inlined += 1
        if inlined:
            program.inlined[name] = (inlined, body)
        if not kept:
            del program.functions[name]
            every.remove(callee)
    return changed


__all__ = (
    "calls_of",
    "copies",
    "inline_call",
    "inline_calls",
    "size",
    "worth_inlining",
)
