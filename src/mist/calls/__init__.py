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

SINGLE_JOINS = 32
"""How many joins are copied one at a time, with the function optimized after
each, before twice as many are copied in each round (OPTIMIZE.md O13)."""


def prepare_calls(
    program: Program, speed: bool = False, unroll_budget: int = 0
) -> Program:
    """Turn recursive tail calls into loops, inline, and optimize again.

    With ``speed``, every non-recursive function is inlined (C2), and loops
    with a constant trip count are unrolled while the copies fit
    ``unroll_budget`` IR instructions (OPTIMIZE.md O12), as are copies of
    joins (O13) and of loops that shift their values (O19). All trade size for
    fewer executed instructions (DOCS §8.1); the compiler lowers them when
    the program would not fit."""
    from mist.opt import optimize, optimize_function
    from mist.opt.unroll import duplicate_joins, repeat_shifting, unroll

    for f in list(program.functions.values()):
        tail_loops(f)
    inline_calls(program, speed)
    optimize(program)
    budget = unroll_budget
    for f in [*program.functions.values(), program.main]:
        rounds = 0
        while budget > 0:
            added = unroll(f, budget)
            if not added:
                # One join at a time, so each copy sees what the last one
                # folded, until there are too many for that.
                rounds += 1
                for _ in range(2 ** max(rounds - SINGLE_JOINS, 0)):
                    more = duplicate_joins(f, budget - added)
                    added += more
                    if not more or added >= budget:
                        break
            if not added:
                break
            budget -= added
            optimize_function(f, program)
        # All such loops at once: unrolling can leave a hundred of them.
        if added := repeat_shifting(f, budget):
            budget -= added
            optimize_function(f, program)
    return program


__all__ = (
    "CallGraph",
    "call_graph",
    "inline_calls",
    "plan_calls",
    "prepare_calls",
    "tail_loops",
)
