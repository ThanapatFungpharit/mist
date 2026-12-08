"""IR-to-IR optimization (OPTIMIZE.md; TODO §6)."""

from __future__ import annotations

from collections.abc import Callable
from functools import partial

from mist.ir.nodes import Function, Program
from mist.ir.verify import verify_function
from mist.opt.cfg import simplify_cfg
from mist.opt.dce import copy_propagation, dead_code
from mist.opt.gvn import gvn
from mist.opt.loops import licm, strength_reduction
from mist.opt.lse import lse
from mist.opt.peephole import peephole
from mist.opt.ranges import range_analysis
from mist.opt.sccp import sccp
from mist.opt.summary import Summary, summarize

type Pass = Callable[[Function], bool]


def pipeline(summaries: dict[str, Summary] | None = None) -> tuple[Pass, ...]:
    """The passes, in order; the list runs until none changes anything (O3).
    ``summaries`` (O6) say what each callee writes; without them, a call may
    write every array passed to it and is never removed."""
    return (
        sccp,
        range_analysis,
        peephole,
        copy_propagation,
        gvn,
        partial(lse, summaries=summaries),
        licm,
        strength_reduction,
        partial(dead_code, summaries=summaries),
        simplify_cfg,
    )


PIPELINE: tuple[Pass, ...] = pipeline()
"""The passes without call summaries."""

MAX_ROUNDS = 50


class OptimizerError(Exception):
    """The passes didn't reach a fixed point: a pass keeps changing the IR."""


def optimize_function(
    f: Function,
    program: Program | None = None,
    passes: tuple[Pass, ...] | None = None,
    check: bool = False,
) -> None:
    """Optimize one function in place. With ``check``, verify after each pass.
    Without ``passes``, the pipeline uses the summaries of ``program``."""
    if passes is None:
        passes = pipeline(summarize(program) if program is not None else None)
    for _ in range(MAX_ROUNDS):
        changed = False
        for p in passes:
            if p(f):
                changed = True
            if check:
                verify_function(f, program)
        if not changed:
            return
    raise OptimizerError(f"no fixed point after {MAX_ROUNDS} rounds in '{f.name}'")


def optimize(program: Program, check: bool = False) -> Program:
    """Optimize every function of ``program`` in place and return it. Each
    function is optimized with summaries of the others as they are then."""
    for f in [*program.functions.values(), program.main]:
        optimize_function(f, program, check=check)
    return program


__all__ = ("PIPELINE", "OptimizerError", "optimize", "optimize_function", "pipeline")
