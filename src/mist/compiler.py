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
from mist.ir.printer import print_program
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
    declare_unreached: bool = True
    """Put keyed-name declarations after the program (CODEGEN.md G7)."""
    speed: bool = True
    """Trade size for fewer executed instructions while the program fits
    (DOCS §8.1): inline every non-recursive function and unroll loops with
    a constant trip count. Without it, only size-neutral inlining (C2)."""
    unsafe: bool = False
    """Compile the whole program as if inside an ``unsafe`` block: no index is
    checked at run time (SEMANTICS.md S20)."""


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
        lambda level, split, branches: _planned(
            source, options, *level, split=split, branches=branches
        ),
        options,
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

TABLE_ROOMS = (950, 700, 450)
"""How many instructions a program may have with jump tables at its array
accesses, the most first: the first that fits is compared, by the estimate
(CODEGEN.md G11), with the program without tables. Tail duplication uses
the lines left."""


def _fastest(
    make: Callable[[Level, int, bool], Program], options: CompileOptions
) -> tuple[Program, Output]:
    """The program of the fastest speed level that fits (DECISIONS.md V8).
    ``make`` takes the level, and how many instructions the program may have
    with jump tables at array accesses (STORAGE.md §5.9), 0 for no table, and
    whether a table's arms may end with a branch."""
    levels = SPEED_LEVELS if options.speed else ((False, 0),)

    def quick(level: Level) -> list[_Draft] | Exception:
        """The programs of ``level`` that fit before tail duplication, with
        and without jump tables, or why none does."""
        drafts: list[_Draft] = []
        error: CodegenError | None = None
        try:
            for room in (*TABLE_ROOMS, 0) if options.speed else (0,):
                made: list[Program] = []
                for branches in (True, False) if room else (False,):
                    if room and any(d.branches == branches for d in drafts):
                        continue  # the arms fit
                    if made and not made[0].branched:
                        continue  # the same program
                    made.append(make(level, room, branches))
                for program in made:
                    try:
                        output = generate(
                            program,
                            declare_unreached=options.declare_unreached,
                            duplicate=False,
                        )
                        drafts.append(_Draft(program, output.estimate))
                    except CodegenError as too_long:
                        error = too_long
                if any(not p.split for p in made):
                    break
        except Exception as e:  # noqa: BLE001 - raised below, in level order
            return e
        return drafts or error or CodegenError("no program")

    def best(drafts: list[_Draft]) -> tuple[Program, Output]:
        made = parallel.parallel_map(
            lambda d: (
                d.program,
                generate(d.program, declare_unreached=options.declare_unreached),
            ),
            drafts,
        )
        # Arms that end with a branch take lines from tail duplication, and
        # a program without them may keep a ``select`` they lose.
        return min(
            made,
            key=lambda x: x[1].estimate / (CLEARLY if x[0].branched else 1),
        )

    # The first level that fits (DECISIONS.md V8). Most programs fit at the
    # fastest; past it, the others are compiled at once on threads
    # (mist.parallel), or without threads in turn.
    outcomes = [quick(levels[0])]
    while isinstance(outcomes[-1], CodegenError) and len(outcomes) < len(levels):
        rest = levels[len(outcomes) :]
        outcomes += parallel.parallel_map(
            quick, rest if parallel.threaded() else rest[:1]
        )
        if any(not isinstance(x, CodegenError) for x in outcomes):
            break
    n = next(
        (k for k, x in enumerate(outcomes) if not isinstance(x, CodegenError)),
        len(outcomes) - 1,
    )
    first = outcomes[n]
    if isinstance(first, Exception):
        raise first
    chosen = best(first)
    if chosen[1].lines < FULL:
        return chosen
    # Lines are short: a level that unrolls less may leave room for something
    # that saves more. The next ones that give another program are finished
    # too, and the estimate chooses among those that also fill the processor:
    # against a short program it compares guesses about loops.
    outcomes += parallel.parallel_map(quick, levels[len(outcomes) :])
    seen = {print_program(d.program) for d in first}
    others: list[list[_Draft]] = []
    for x in outcomes[n + 1 :]:
        drafts = x if isinstance(x, list) else []
        new = [d for d in drafts if print_program(d.program) not in seen]
        seen.update(print_program(d.program) for d in new)
        if not new or len(others) == OTHER_LEVELS:
            continue
        draft = min(new, key=lambda d: d.estimate)
        if draft.estimate <= HOPELESS * chosen[1].estimate:
            others.append([draft])
    finished = [x for x in parallel.parallel_map(best, others) if x[1].lines >= FULL]
    return min(
        [chosen, *finished],
        key=lambda x: x[1].estimate * (1 if x[0] is chosen[0] else 1 / CLEARLY),
    )


@dataclass(frozen=True)
class _Draft:
    """A program that fits, before tail duplication."""

    program: Program
    estimate: float

    @property
    def branches(self) -> bool:
        """Whether a jump table's arms end with a branch."""
        return self.program.branched > 0


FULL = 900
"""A program of this many lines is short of them: tail duplication and jump
tables had more to spend lines on."""
OTHER_LEVELS = 2
"""How many other speed levels are finished then."""
HOPELESS = 2.0
"""A level whose program is estimated to run this many times the finished
one's instructions isn't finished: tail duplication seldom saves half."""
CLEARLY = 0.95
"""Another speed level is taken where the estimate is below this share of the
first one's: levels differ in the loops the estimate guesses about. So are
jump tables whose arms end with a branch, against the program without."""


def _parallel(
    source: str, options: CompileOptions, allocation: Allocation
) -> tuple[Program, Output]:
    """Place functions on the helpers (CALLS.md C8): first every move the
    tick estimate takes, then, while the program doesn't fit, the largest
    function left, each to the helper where it costs the fewest ticks. A
    helper that doesn't fit hands its largest function to another."""
    base = lower_source(source, options.unsafe)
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
    split: int,
    branches: bool,
) -> Program:
    return _planned(
        source, options, *level, remotes=remotes, split=split, branches=branches
    )


def _planned(
    source: str,
    options: CompileOptions,
    inline_all: bool,
    budget: int,
    remotes: dict[str, Remote] | None = None,
    split: int = 0,
    branches: bool = True,
) -> Program:
    program = lower_source(source, options.unsafe)
    optimize(program)
    if remotes:
        call_remotely(program, remotes)
        # Before inlining, a pure call is one instruction and moves past the
        # waits; inlined, it would be blocks of its own (CALLS.md C8).
        schedule(program, movable(program))
    return _prepared(program, options, inline_all, budget, split, branches)


def _helper(
    source: str,
    options: CompileOptions,
    functions: Sequence[str],
    level: Level,
    split: int,
    branches: bool,
) -> Program:
    program = lower_source(source, options.unsafe)
    optimize(program)
    return _prepared(helper(program, functions), options, *level, split, branches)


def _prepared(
    program: Program,
    options: CompileOptions,
    inline_all: bool,
    budget: int,
    split: int,
    branches: bool,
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
            branches=branches,
        ),
    )
    plan_calls(program, options.stack)
    return program
