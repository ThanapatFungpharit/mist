"""The whole pipeline, source to MLOG (DOCS §7.1)."""

from __future__ import annotations

from dataclasses import dataclass

from mist import parallel
from mist.calls import plan_calls, prepare_calls
from mist.codegen import CodegenError, Output, generate
from mist.ir import lower_source
from mist.ir.nodes import Program
from mist.opt import optimize
from mist.storage import Options, select_storage
from mist.storage.content import DEFAULT_VERSION


@dataclass(frozen=True)
class CompileOptions:
    memory: tuple[str, ...] = ()
    """Memory blocks for arrays (STORAGE.md M4)."""
    stack: str | None = None
    """A memory block for the stack (CALLS.md C6)."""
    version: str = DEFAULT_VERSION
    """The game version whose content tables keyed arrays use (STORAGE.md M5)."""
    pack: bool = False
    """Pack ``bool`` arrays into bits wherever they can be (research/ARRAY-GAP.md D1)."""
    prefer_size: bool = False
    """Choose storage by program size first, then steps (STORAGE.md M6)."""
    tables: str | None = None
    """Experimental ``@counter`` tables: ``"full"``, ``"hybrid"`` or
    ``"both"`` (STORAGE.md §5.7)."""
    memory_keeps_null: bool = True
    """Take memory to keep ``null`` and any value, as build 160 does
    (STORAGE.md §8.4)."""
    declare_unreached: bool = False
    """Put keyed-name declarations after the program (CODEGEN.md G7)."""
    speed: bool = True
    """Trade size for fewer executed instructions while the program fits
    (DOCS §8.1): inline every non-recursive function and unroll loops with
    a constant trip count. Without it, only size-neutral inlining (C2)."""


SPEED_LEVELS: tuple[tuple[bool, int], ...] = (
    (True, 4000),
    (True, 1500),
    (True, 500),
    (True, 150),
    (True, 0),
    (False, 0),
)
"""(inline everything, unroll budget in IR instructions), fastest first:
the first that fits a processor is kept (DECISIONS.md V8). When the first
doesn't fit, the others are compiled at once on threads, or without threads
in turn until one fits."""


def compile_source(source: str, options: CompileOptions | None = None) -> Output:
    """Compile Mist source to MLOG. Raises ``ValueError`` for errors in the
    source, ``StorageError`` when storage can't be found, and
    ``CodegenError`` when the program doesn't fit a processor."""
    return compile_program(source, options)[1]


def compile_program(
    source: str, options: CompileOptions | None = None
) -> tuple[Program, Output]:
    """``compile_source``, also returning the program as planned. The
    fastest speed level whose program fits a processor is kept."""
    options = options or CompileOptions()
    levels = SPEED_LEVELS if options.speed else ((False, 0),)

    def attempt(level: tuple[bool, int]) -> tuple[Program, Output] | Exception:
        try:
            program = _planned(source, options, *level)
            return program, generate(
                program, declare_unreached=options.declare_unreached
            )
        except Exception as e:  # noqa: BLE001 - raised below, in level order
            return e

    # Most programs fit at the fastest level. Past it, the other levels are
    # compiled at once on threads (mist.parallel) and taken in order; without
    # threads they are compiled in turn, stopping at the first that fits.
    outcomes = [attempt(levels[0])]
    if isinstance(outcomes[0], CodegenError) and parallel.threaded():
        outcomes += parallel.parallel_map(attempt, levels[1:])
    elif isinstance(outcomes[0], CodegenError):
        for level in levels[1:]:
            outcomes.append(attempt(level))
            if not isinstance(outcomes[-1], CodegenError):
                break
    for n, outcome in enumerate(outcomes):
        if isinstance(outcome, CodegenError) and n < len(levels) - 1:
            continue
        if isinstance(outcome, Exception):
            raise outcome
        return outcome
    raise AssertionError("unreachable")


def _planned(
    source: str, options: CompileOptions, inline_all: bool, budget: int
) -> Program:
    program = lower_source(source)
    optimize(program)
    prepare_calls(program, inline_all, budget)
    select_storage(
        program,
        Options(
            memory=options.memory,
            version=options.version,
            memory_keeps_null=options.memory_keeps_null,
            pack=options.pack,
            prefer_size=options.prefer_size,
            tables=options.tables,
        ),
    )
    plan_calls(program, options.stack)
    return program
