"""The whole pipeline, source to MLOG (DOCS §7.1)."""

from __future__ import annotations

from collections.abc import Callable, Sequence
from dataclasses import dataclass, replace
from functools import partial

from mist import parallel
from mist.calls import plan_calls, prepare_calls
from mist.calls.placement import Estimator, cheapest_helper, fastest, numbered
from mist.calls.remote import (
    Remote,
    call_remotely,
    helper,
    movable,
    offloadable,
    schedule,
)
from mist.codegen import CodegenError, Output, generate
from mist.ir import lower_source
from mist.ir.nodes import Program
from mist.opt import optimize
from mist.processors import IPT, Allocation, Helper
from mist.storage import Options, select_storage
from mist.storage.content import DEFAULT_VERSION
from mist.syntax.tokens import MistSyntaxError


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
    memory_keeps_object: bool = True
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
    (True, 2000),
    (True, 1500),
    (True, 1000),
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
    fastest speed level whose program fits a processor is kept. With
    ``#[parallel(…)]`` giving more than one processor, functions are placed
    on helpers where that runs the program in fewer ticks, or where it
    makes it fit (CALLS.md C8)."""
    options = options or CompileOptions()
    allocation = _allocation(source)
    if allocation is not None and allocation.total > 1:
        return _parallel(source, options, allocation)
    return _fastest(
        lambda level, split: _planned(source, options, *level, split=split), options
    )


def _allocation(source: str) -> Allocation | None:
    """What ``#[parallel(…)]`` gives, if the source checks: errors are
    raised by lowering, in their usual place."""
    from mist.semantics import check_source

    try:
        analysis = check_source(source)
    except MistSyntaxError:
        return None
    return analysis.allocation if analysis.ok else None


type Level = tuple[bool, int]


def _fastest(
    make: Callable[[Level, bool], Program], options: CompileOptions
) -> tuple[Program, Output]:
    """The program of the fastest speed level that fits (DECISIONS.md V8).
    ``make`` takes the level, and whether to split accesses to small arrays
    (STORAGE.md §5.9)."""
    levels = SPEED_LEVELS if options.speed else ((False, 0),)

    def generated(program: Program) -> tuple[Program, Output]:
        return program, generate(program, declare_unreached=options.declare_unreached)

    def attempt(level: Level) -> tuple[Program, Output] | Exception:
        try:
            program = make(level, options.speed)
            try:
                return generated(program)
            except CodegenError:
                if not program.split:
                    raise
            # The arms of split accesses may be what doesn't fit.
            return generated(make(level, False))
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


def _parallel(
    source: str, options: CompileOptions, allocation: Allocation
) -> tuple[Program, Output]:
    """Place functions on the helpers (CALLS.md C8): first every move the
    tick estimate takes, then, while the program doesn't fit, the largest
    function left, each to the helper where it costs the fewest ticks. A
    helper that doesn't fit hands its largest function to another."""
    base = lower_source(source)
    optimize(base)
    helpers = allocation.helpers(base.links)
    taken = {*options.memory, *([options.stack] if options.stack else [])}
    for h in helpers:
        if h.name in taken:
            raise ValueError(
                f"'{h.name}' is a helper processor (CALLS.md C8), so it can't "
                "also be a memory block"
            )
    estimator = Estimator(base, IPT[allocation.main])
    candidates = offloadable(base)
    assignment = fastest(estimator, candidates, helpers)
    moved: set[str] = set()
    error: CodegenError | None = None
    while True:
        remotes = numbered(assignment, candidates)
        try:
            program, output = _fastest(
                partial(_at_level, source, options, remotes),
                options,
            )
        except CodegenError as e:
            error = error or e
            left = [c for c in candidates if c not in assignment]
            if not left:
                why = (
                    "no function could move to a helper processor: each must "
                    "touch nothing but its scalar arguments"
                    if not candidates
                    else f"not even with {len(candidates)} function(s) on helpers"
                )
                raise CodegenError(f"{e}\n{why} (CALLS.md C8)") from None
            name = left[0]
            assignment[name] = cheapest_helper(estimator, assignment, name, helpers)
            continue
        jobs = [
            (h, sorted(fs, key=lambda n: remotes[n].number))
            for h in helpers
            if (fs := [n for n, r in remotes.items() if r.processor == h.name])
        ]
        # The helpers' programs are independent: compile them at once, then
        # take the results in the helpers' order (CLAUDE.md, mist.parallel).
        results = parallel.parallel_map(
            lambda job: _helper_output(source, options, job[1]), jobs
        )
        outputs: list[tuple[Helper, Output]] = []
        for (h, functions), result in zip(jobs, results, strict=True):
            if isinstance(result, CodegenError):
                others = [o for o in helpers if o != h]
                name = min(functions, key=candidates.index)  # the largest
                if not others or name in moved:
                    raise result
                moved.add(name)
                assignment[name] = cheapest_helper(estimator, assignment, name, others)
                break
            outputs.append((h, result))
        else:
            output = replace(
                output,
                helpers=tuple(outputs),
                processor=allocation.main,
                ticks=estimator.ticks(assignment),
            )
            return program, output


def _helper_output(
    source: str, options: CompileOptions, functions: Sequence[str]
) -> Output | CodegenError:
    """A helper's program, for the functions it runs, or why it doesn't
    fit."""
    own = replace(options, memory=(), stack=None)
    try:
        return _fastest(partial(_helper, source, own, functions), own)[1]
    except CodegenError as e:
        return e


def _at_level(
    source: str,
    options: CompileOptions,
    remotes: dict[str, Remote],
    level: Level,
    split: bool,
) -> Program:
    return _planned(source, options, *level, remotes=remotes, split=split)


def _planned(
    source: str,
    options: CompileOptions,
    inline_all: bool,
    budget: int,
    remotes: dict[str, Remote] | None = None,
    split: bool = False,
) -> Program:
    program = lower_source(source)
    optimize(program)
    if remotes:
        call_remotely(program, remotes)
        # Before inlining, a pure call is one instruction and moves past the
        # waits; inlined, it would be blocks of its own (CALLS.md C8).
        schedule(program, movable(program))
    return _prepared(program, options, inline_all, budget, split)


def _helper(
    source: str,
    options: CompileOptions,
    functions: Sequence[str],
    level: Level,
    split: bool,
) -> Program:
    program = lower_source(source)
    optimize(program)
    return _prepared(helper(program, functions), options, *level, split)


def _prepared(
    program: Program,
    options: CompileOptions,
    inline_all: bool,
    budget: int,
    split: bool,
) -> Program:
    prepare_calls(program, inline_all, budget)
    schedule(program)
    select_storage(
        program,
        Options(
            memory=options.memory,
            version=options.version,
            memory_keeps_object=options.memory_keeps_object,
            pack=options.pack,
            prefer_size=options.prefer_size,
            tables=options.tables,
            split=split,
        ),
    )
    plan_calls(program, options.stack)
    return program
