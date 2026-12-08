"""IR-to-IR optimization (OPTIMIZE.md; TODO §6)."""

from __future__ import annotations

from collections.abc import Callable

from mist.ir.nodes import Function, Program
from mist.ir.verify import verify_function
from mist.opt.cfg import simplify_cfg
from mist.opt.dce import copy_propagation, dead_code
from mist.opt.peephole import peephole
from mist.opt.sccp import sccp

type Pass = Callable[[Function], bool]

PIPELINE: tuple[Pass, ...] = (
    sccp,
    peephole,
    copy_propagation,
    dead_code,
    simplify_cfg,
)
"""The passes, in order; the list runs until none changes anything (O3)."""

MAX_ROUNDS = 50


class OptimizerError(Exception):
    """The passes didn't reach a fixed point: a pass keeps changing the IR."""


def optimize_function(
    f: Function,
    program: Program | None = None,
    passes: tuple[Pass, ...] = PIPELINE,
    check: bool = False,
) -> None:
    """Optimize one function in place. With ``check``, verify after each pass."""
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
    """Optimize every function of ``program`` in place and return it."""
    for f in [*program.functions.values(), program.main]:
        optimize_function(f, program, check=check)
    return program


__all__ = ("PIPELINE", "OptimizerError", "optimize", "optimize_function")
