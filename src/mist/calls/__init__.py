"""Call lowering (CALLS.md; TODO §8).

``prepare_calls`` runs before storage selection: recursive tail calls become
loops, functions are inlined, and the program is optimized again (C1–C3).
``plan_calls`` runs after it: strategies, tail calls and the stack (C4–C6).
"""

from mist.calls.graph import CallGraph, call_graph
from mist.calls.inline import inline_calls
from mist.calls.plan import plan_calls
from mist.calls.tail import tail_loops
from mist.ir.nodes import Program


def prepare_calls(program: Program) -> Program:
    """Turn recursive tail calls into loops, inline, and optimize again."""
    from mist.opt import optimize

    for f in list(program.functions.values()):
        tail_loops(f)
    inline_calls(program)
    optimize(program)
    return program


__all__ = (
    "CallGraph",
    "call_graph",
    "inline_calls",
    "plan_calls",
    "prepare_calls",
    "tail_loops",
)
