"""Code generation (CODEGEN.md)."""

import math
import re
from collections import Counter
from dataclasses import replace
from itertools import pairwise
from pathlib import Path
from typing import Unpack, override

import pytest
from test_behavior import PROGRAMS
from test_ir import VALID
from test_storage import CONFIGS

from mist.calls import plan_calls, prepare_calls
from mist.codegen import LIMIT, CodegenError, Output, emulate, post
from mist.codegen import generate as generate_mlog
from mist.codegen.emit import Declaring, SetLabel, _Emitter, _generate, unused_operands
from mist.codegen.emulate import Emulator, EmulatorOptions
from mist.compiler import CompileOptions, compile_program, compile_source
from mist.instructions import draw, flow, op
from mist.instructions.operands import Label, Var
from mist.instructions.set.instructions import Set
from mist.ir import lower_source
from mist.ir.interp import Outcome, run
from mist.ir.nodes import Array, Block, Keyed, Mindustry, Program, Symbol
from mist.opt import optimize
from mist.semantics.types import NUMBER
from mist.storage import Options, StorageError, select_storage
from mist.storage.names import name_values

STACK = (Options(memory=("cell1",), memory_keeps_object=True), "bank1")
SETUPS = [(o, None) for o in CONFIGS] + [STACK]


def arrays(blocks: list[Block]) -> list[Array]:
    """The arrays that ``blocks``' instructions access."""
    return [
        a
        for b in blocks
        for i in b.instrs
        if isinstance(a := getattr(i, "array", None), Array)
    ]


def planned(
    source: str, options: Options | None = None, stack: str | None = None
) -> Program:
    """Through every stage before code generation. Labels start with ``_l``
    and are never emitted."""
    options = options or Options()
    program = lower_source(source)
    optimize(program)
    prepare_calls(program)
    select_storage(program, options)
    plan_calls(program, stack)
    return program


def builtins(program: Program) -> dict[str, object]:
    """The interpreter's stand-ins for built-in variables."""
    found: dict[str, object] = {}
    for f in [program.main, *program.functions.values()]:
        for b in f.blocks:
            for i in b.instrs:
                for x in i.uses():
                    if isinstance(x, Symbol) and x.type == NUMBER:
                        found[x.name] = 1.0  # @thisx and the like
                if isinstance(i, Mindustry) and i.name == "builtin":
                    assert isinstance(i.args[0], Symbol)
                    name = i.args[0].name
                    found[name] = 1.0 if i.dests[0].type == NUMBER else f"<{name}>"
    return found


_RESTARTS: dict[str, bool] = {}
"""Whether each recently generated text restarts at line 0, so that
emulating it doesn't generate the program again."""


def generate(
    program: Program, declare_unreached: bool = True, check_limit: bool = True
) -> Output:
    """``mist.codegen.generate``, remembering ``restarts_at_zero`` by text."""
    output = generate_mlog(program, declare_unreached, check_limit)
    if len(_RESTARTS) > 256:
        _RESTARTS.clear()
    _RESTARTS[output.text] = output.restarts_at_zero
    return output


def generate_jumps(program: Program) -> Output:
    """``program``'s MLOG with no ``select`` (CODEGEN.md G17)."""
    output = _generate(program, False, False)
    _RESTARTS[output.text] = output.restarts_at_zero
    return output


def restarts(program: Program, text: str | None = None) -> bool:
    """Whether a jump to line 0 starts a new run in ``program``'s MLOG,
    ``text`` if given."""
    if text is not None and text in _RESTARTS:
        return _RESTARTS[text]
    return generate_mlog(program, check_limit=False).restarts_at_zero


def emulated(
    program: Program, text: str, runs: int = 1, block: str | None = None
) -> Outcome:
    assert program.storage is not None
    return emulate(
        text,
        runs=runs,
        content=program.storage.content,
        builtins=builtins(program),
        keeps_object=program.storage.keeps_object,
        restarts_at_zero=restarts(program, text),
        block=block,
    )


def executed_lines(program: Program, text: str) -> dict[str, int]:
    """How many times lines starting with each two words ran, such as
    ``"op rand"``: the dynamic count (DOCS §8.1)."""
    assert program.storage is not None
    em = _Counting(
        text,
        content=program.storage.content,
        builtins=builtins(program),
        keeps_object=program.storage.keeps_object,
        restarts_at_zero=restarts(program, text),
    )
    em.run()
    return em.counts


class _Counting(Emulator):
    """An emulator that counts the lines it runs by their first two words."""

    def __init__(self, text: str, **options: Unpack[EmulatorOptions]) -> None:
        super().__init__(text, **options)
        self.counts: Counter[str] = Counter()

    @override
    def execute(self, t: list[str]) -> str | None:
        self.counts[" ".join(t[:2])] += 1
        return super().execute(t)


def reference(program: Program, block: str | None = None) -> Outcome:
    names = name_values(program).values
    return run(program, names=names, static=True, mlog_print=True, block=block)


def same(got: Outcome, ref: Outcome) -> bool:
    """Whether the emulated run matches the reference. Printed text is
    compared as a whole: merged prints (CODEGEN.md G10) split it otherwise."""
    a, b = "".join(got.printed), "".join(ref.printed)
    if ref.ending != "timeout":
        return a == b and (got.ending, got.log) == (ref.ending, ref.log)
    n = min(len(a), len(b))
    return a[:n] == b[:n]


@pytest.mark.parametrize("setup", range(len(SETUPS)))
@pytest.mark.parametrize("source", PROGRAMS + VALID)
def test_generated_mlog_behaves_as_the_planned_program(source: str, setup: int) -> None:
    options, stack = SETUPS[setup]
    program = planned(source, options, stack)
    output = generate(program)
    assert output.lines <= LIMIT
    assert same(emulated(program, output.text), reference(program))


@pytest.mark.parametrize("setup", [0, len(SETUPS) - 1])
@pytest.mark.parametrize("source", PROGRAMS + VALID)
def test_the_second_run_prints_the_same(source: str, setup: int) -> None:
    # MLOG starts over at `end` with every variable kept, `_sp` included
    # (CODEGEN.md §5).
    options, stack = SETUPS[setup]
    program = planned(source, options, stack)
    text = generate(program).text
    once = emulated(program, text)
    if once.ending != "end":
        return
    assert program.storage is not None
    twice = emulated(program, text, runs=2)
    assert twice.ending == "end"
    assert twice.printed == once.printed * 2


@pytest.mark.parametrize("source", PROGRAMS + VALID)
def test_every_jump_is_a_line_number(source: str) -> None:
    text = generate(planned(source)).text
    lines = text.splitlines()
    for line in lines:
        assert not line.endswith(":")
        if line.startswith("jump "):
            target = int(line.split()[1])
            assert 0 <= target < len(lines)
        assert not any(t.startswith("_l") for t in line.split())


FIB = (
    "func fib(n: number) -> number { if n < 2 then { n } else "
    "{ fib(n - 1) + fib(n - 2) } } print(fib(10));"
)


def test_floor_of_a_quotient_prints_what_idiv_does() -> None:
    # floor(x / d) runs as one idiv where the quotient is finite, and keeps
    # floor's 0 for a division by zero (OPTIMIZE.md O16). Literal output:
    # the reference interpreter shares the lowering.
    program = planned(
        "let mut total = 0; for x in -300..301 do { "
        "total += floor(x / 2) * 1000 + floor(x / -0.5); "
        'if x == 300 then { print(floor(x / 0)); } } print(","); print(total);'
    )
    text = generate(program).text
    assert "op idiv" in text
    assert "op floor" in text
    expected = sum(
        math.floor(x / 2) * 1000 + math.floor(x / -0.5) for x in range(-300, 301)
    )
    assert "".join(emulated(program, text).printed) == f"0,{expected}"


def test_fib_with_a_memory_stack() -> None:
    program = planned(FIB, *STACK)
    text = generate(program).text
    # Returns live on the memory stack (CALLS.md C5): a call pushes its
    # return line, and fib returns by reading it into @counter.
    assert re.search(r"^write \d+ bank1 _sp$", text, re.MULTILINE)
    assert "read @counter bank1 _sp" in text
    assert "_ret1" not in text
    assert emulated(program, text).printed == ["55"]


@pytest.mark.parametrize("setup", range(len(SETUPS)))
@pytest.mark.parametrize(
    "source, printed",
    [
        (
            (
                "func walk(n: number, m: number, limit: number) -> number { if n >= limit "
                "then { 0 } else { (walk(n + 1, m, limit) * 3 + n) % m } } "
                "print(walk(0, 1000, 8));"
            ),
            ["324"],
        ),
        (
            (
                "func f(k: number, m: number) -> number { if k <= 0 then { 1 } else "
                "{ (g(m, k) * 2 + k) % m } } "
                "func g(m: number, k: number) -> number { (f(k - 1, m) + m) % 97 } "
                "print(f(6, 1000));"
            ),
            ["84"],
        ),
        (
            (
                "func f(n: number, acc: &mut number, m: &number) { if n > 0 then "
                "{ *acc = (*acc * 3 + n) % *m; f(n - 1, acc, m); *acc += *m % 7; } } "
                "let mut t = 1; let m = 1000; f(5, &mut t, &m); print(t);"
            ),
            ["820"],
        ),
    ],
)
def test_unchanged_recursive_parameters_print_the_same(
    source: str, printed: list[str], setup: int
) -> None:
    # Parameters every call passes on unchanged are not saved (CALLS.md C9).
    program = planned(source, *SETUPS[setup])
    text = generate(program).text
    assert emulated(program, text).printed == printed


@pytest.mark.parametrize(
    "source, printed",
    [
        (
            (
                "func g(a: &mut number) -> number { *a = 9; 0 } "
                "func f(a: &mut number, b: number) { *a += b; } "
                "let mut x = 1; f(&mut x, g(&mut x)); print(x);"
            ),
            ["9"],
        ),
        (
            (
                "func f(a: &number, b: number) -> number { *a + b } "
                "let mut x = 1; print(f(&x, { x = 5; 0 }));"
            ),
            ["5"],
        ),
        (
            (
                "func f(a: &mut number, b: number) { *a += 1; } "
                "let mut a = [0, 0]; f(&mut a[1], { a[1] = 5; 0 }); print(a[1]);"
            ),
            ["6"],
        ),
    ],
)
def test_borrow_sees_later_argument_writes(source: str, printed: list[str]) -> None:
    # Copy-in happens after every argument is evaluated (DOCS.md §7.3). The
    # expected output is literal: comparing with the IR interpreter can't
    # catch this, since both come from the same lowering.
    program = planned(source)
    assert emulated(program, generate(program).text).printed == printed


def test_and_or_of_bools_print_as_logical_operations() -> None:
    # O18: `land` and `or` on the encoded booleans (IR.md I2). The expected
    # output is literal, for every pair of operands.
    source = (
        "let ps = [false, false, true, true]; "
        "let qs = [false, true, false, true]; "
        "for i in 0..4 do { let p = ps[i]; let q = qs[i]; "
        'print(p and q); print(q or p); print(";"); }'
    )
    program = planned(source)
    text = generate(program).text
    assert "op land" in text
    assert re.search(r"^op or ", text, re.MULTILINE)
    assert "".join(emulated(program, text).printed) == "00;01;01;11;"


def test_constant_waits_merge() -> None:
    # A wait of 0 or less still yields a tick, so it counts as 0 (G10).
    source = (
        "wait(1); wait(0.5); wait(-2); print(1); let n = rand(3); wait(2); wait(n);"
    )
    program = planned(source)
    text = generate(program).text
    waits = [line for line in text.splitlines() if line.startswith("wait")]
    assert waits[0] == "wait 1.5"
    assert waits[1] == "wait 2"  # a variable wait is never merged
    assert len(waits) == 3
    assert same(emulated(program, text), reference(program))


def test_waits_in_an_unrolled_loop_become_one() -> None:
    # Unrolling is a speed level of the whole compiler (DECISIONS.md V8).
    text = compile_source("for i in 0..4 do { wait(0.25); }").text
    assert [x for x in text.splitlines() if x.startswith("wait")] == ["wait 1"]


def test_line_optimizer_reaches_a_fixed_point(monkeypatch: pytest.MonkeyPatch) -> None:
    # Copy propagation into a jump can't place `null` there: that must not
    # count as a change, or the rewrites repeat until the round cap.
    from mist.codegen import post

    rounds = 0
    real = post._copy_propagation

    def counted(view: post._View) -> bool:
        nonlocal rounds
        rounds += 1
        return real(view)

    monkeypatch.setattr(post, "_copy_propagation", counted)
    generate(
        planned(
            "let mut b: Building; let mut n = 0; while n < 3 do "
            "{ if b == null then { b = @this; } n += 1; } print(b != null);"
        )
    )
    assert rounds < 100


def test_the_beam_is_at_least_three_wide() -> None:
    from mist.codegen import post

    with pytest.raises(ValueError):
        post.optimize_mlog([], LIMIT, {}, width=post.BEAM_MIN - 1)


def _folded(lines: list[str], declared: frozenset[str]) -> list[str]:
    """``lines`` after the MLOG rewrites, with a two-name block table."""
    from mist.codegen import post

    items: list[post.Item] = [post.Raw(line.split(" ")) for line in lines]
    content = post.Content({"block": ("graphite-press", "multi-press")}, declared)
    post.optimize_mlog(items, LIMIT, {}, duplicate=False, content=content)
    return [i.to_mlog() for i in items if not isinstance(i, flow.LabelDef)]


def test_constant_content_folds_to_the_keyed_variable() -> None:
    # A keyed element at a constant index, as tail duplication leaves it:
    # lookup, sensor @name, read and write all fold (CODEGEN.md G10).
    access = [
        "lookup block _v1 0",
        "sensor _v1 _v1 @name",
        "read _v3 @this _v1",
        "op or _v2 _v3 16",
        "write _v2 @this _v1",
    ]
    assert _folded(access, frozenset({"graphite-press"})) == [
        "op or graphite-press graphite-press 16"
    ]
    # A name the program never declares keeps its read and write: a write
    # by key to a variable no line names does nothing.
    assert _folded(access, frozenset()) == [
        'read _v3 @this "graphite-press"',
        "op or _v2 _v3 16",
        'write _v2 @this "graphite-press"',
    ]


@pytest.mark.parametrize(
    ("line", "folded"),
    [
        ("op div _v1 8 2", ["print 4"]),
        ("op div _v1 7 2", ["op div _v1 7 2", "print _v1"]),
        ("op div _v1 7 0", ["op div _v1 7 0", "print _v1"]),
        ("op idiv _v1 7 2", ["print 3"]),
    ],
)
def test_a_division_of_constants_folds_to_an_integer_only(
    line: str, folded: list[str]
) -> None:
    # 7 / 2 is a fraction and 7 / 0 is null: neither becomes a literal
    # (CODEGEN.md G10, OPTIMIZE.md §2).
    assert _folded([line, "print _v1"], frozenset()) == folded


def test_a_constant_quotient_reaches_the_lookup_after_it() -> None:
    # The index of an odd-only sieve's copied first pass (issue #41).
    assert _folded(
        ["op div _v1 2 2", "lookup block _v1 _v1", "sensor _v1 _v1 @name", "print _v1"],
        frozenset(),
    ) == ['print "multi-press"']


def test_constant_content_keeps_what_it_cannot_fold() -> None:
    declared = frozenset({"graphite-press", "multi-press", "_t0_1"})
    # Past the table, lookup gives null: left as it is.
    assert _folded(["lookup block _v1 2", "print _v1"], declared) == [
        "lookup block _v1 2",
        "print _v1",
    ]
    # A table element, whose name starts with `_`, keeps its read
    # (STORAGE.md §5.7).
    assert _folded(['read _v0 @this "_t0_1"', "print _v0"], declared) == [
        'read _v0 @this "_t0_1"',
        "print _v0",
    ]
    # A generated variable holds its content through the lines in between.
    assert _folded(
        ["lookup block _v1 1", "wait 1", "sensor _v2 _v1 @name", "print _v2"],
        declared,
    ) == ["wait 1", 'print "multi-press"']


def test_the_sieve_reads_its_first_words_by_name() -> None:
    # Tail duplication copies the sieve's first inner passes, at constant
    # indices into a packed array: they read and write the keyed word by
    # name, with no lookup (CODEGEN.md G10, STORAGE.md §5.3).
    source = (
        "link m = message1; let mut is_composite = [false; 600]; "
        "for i in 2..sqrt(600) do { if is_composite[i] then { continue; } "
        "let mut j = i * i; while j < 600 do { is_composite[j] = true; j += i; } } "
        'for i in 2..600 do { if not is_composite[i] then { print(i); print(" "); } } '
        "m.print_flush();"
    )
    program, output = compile_program(source)
    text = output.text
    lines = text.splitlines()
    # The stores into the word go by name. Constant bitwise steps chain
    # (OPTIMIZE.md O14), so 4 (bit 16) may be set together with others.
    assert any(
        line.startswith("op or graphite-press graphite-press ")
        and int(line.split(" ")[4]) & 16
        for line in lines
    )
    assert not any(
        line.startswith("lookup") and line.split(" ")[3].isdigit() for line in lines
    )
    primes = [n for n in range(2, 600) if all(n % d for d in range(2, n))]
    printed = "".join(emulated(program, text).printed)
    assert printed == "".join(f"{n} " for n in primes)


JOINS = (
    "let mut s = 0; let mut i = 0; while i < 5 do { "
    "if i % 2 == 0 then { s += 1; print(s); } else { s += 2; print(i); } "
    'if s > 3 then { s -= 1; print("a"); } else { print("b"); } i += 1; } '
    'if s > 4 then { print("x"); s = 0; } else { print("y"); s = 1; } print(s);'
)
"""Joins enough that two lines of room leave tail duplication a choice."""


@pytest.mark.parametrize(
    ("source", "room", "better"),
    [(JOINS, 2, True), (JOINS, 6, False), *((p, 6, False) for p in PROGRAMS[:12])],
)
def test_the_beam_never_loses_to_greedy_duplication(
    source: str, room: int, better: bool, monkeypatch: pytest.MonkeyPatch
) -> None:
    # With room for only a few copies, tail duplication has a choice to
    # make: the beam's is never worse than the greedy one by its estimate,
    # and the program still runs as planned (G10).
    from mist.codegen import post

    real = post._beam
    estimates: list[tuple[float, float]] = []

    def tight(
        items: list[post.Item],
        limit: int,
        weights: dict[Label, float],
        keep: set[int],
        use_format: bool,
        width: int,
        variants: bool = True,
        words: frozenset[str] = frozenset(),
        content: post.Content | None = None,
    ) -> float:
        limit = sum(1 for i in items if type(i) is not flow.LabelDef) + room
        greedy = real(
            list(items), limit, weights, keep, use_format, 1, False, words, content
        )
        beam = real(
            items, limit, weights, keep, use_format, width, variants, words, content
        )
        estimates.append((beam, greedy))
        return beam

    monkeypatch.setattr(post, "_beam", tight)
    program = planned(source)
    text = generate(program).text
    assert estimates
    assert all(beam <= greedy for beam, greedy in estimates)
    if better:
        assert any(beam < greedy for beam, greedy in estimates)
    assert same(emulated(program, text), reference(program))


def test_threads_never_change_the_program(monkeypatch: pytest.MonkeyPatch) -> None:
    # `sort` takes several speed levels and a beam that branches: run on
    # threads or in turn, the program is the same (DECISIONS.md V8).
    from pathlib import Path

    from mist import parallel

    source = (Path(__file__).parent.parent / "bench" / "sort.mist").read_text()
    threaded = compile_source(source).text
    monkeypatch.setattr(parallel, "threaded", lambda: False)
    assert compile_source(source).text == threaded


def test_without_threads_levels_stop_at_the_first_that_fits(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    # With the GIL the speed levels are compiled in turn, and the first that
    # fits ends the search (DECISIONS.md V8).
    from mist import compiler, parallel

    planned = compiler._planned
    compiled: list[tuple[bool, int]] = []

    def recording(
        source: str,
        options: CompileOptions,
        inline_all: bool,
        budget: int,
        split: int = 0,
        branches: bool = True,
    ) -> Program:
        compiled.append((inline_all, budget))
        if len(compiled) == 1:
            raise CodegenError("too long")
        return planned(
            source, options, inline_all, budget, split=split, branches=branches
        )

    monkeypatch.setattr(parallel, "threaded", lambda: False)
    monkeypatch.setattr(compiler, "_planned", recording)
    compile_source("for i in 0..4 do { wait(0.25); }")
    assert compiled == list(compiler.SPEED_LEVELS[:2])


def test_keyed_stack_overflow_stops() -> None:
    program = planned(
        "func depth(n: number) -> number { if n <= 0 then { 0 } else "
        "{ 1 + depth(n - 1) } } print(depth(3)); print(depth(300));"
    )
    text = generate(program).text
    assert "lookup block _t0 _sp" in text
    got = emulated(program, text)
    assert got.printed == ["3"]
    assert got.ending == "stop"


def test_a_final_end_is_left_out_and_jumps_to_it_restart() -> None:
    # A `jump … always` to the end becomes a copy of `end` (G10); a
    # conditional jump to it goes to line 0.
    program = planned("let x = @tick; if x > 5 then { print(1); }")
    output = generate(program)
    lines = output.text.splitlines()
    assert lines[-1] != "end"
    assert output.restarts_at_zero
    assert any(x.startswith("jump 0 ") for x in lines)
    # @tick stands in as 1: no print, then a jump to line 0.
    assert emulated(program, output.text, runs=3).printed == []
    program = planned("let x = @tick; if x > 5 then { print(1); } else { print(2); }")
    output = generate(program)
    assert emulated(program, output.text, runs=3).printed == ["2"] * 3


def test_a_loop_at_line_0_keeps_the_final_end() -> None:
    # The loop jumps back to line 0, so a jump there can't also mean
    # "start over": the end stays.
    program = planned("repeat { print(@tick); } until @time > 5;")
    output = generate(program)
    lines = output.text.splitlines()
    assert lines[-2].startswith("jump 0 ")
    assert lines[-1] == "end"
    assert not output.restarts_at_zero


CALLED = "func f(k: number, x: number) { for j in 0..k do { print(x * j); } } "
"""A function called often enough not to be inlined (CALLS.md C2)."""


def test_a_call_returns_past_a_jump() -> None:
    """The call in each arm returns to the join itself, not to a jump to it
    (CODEGEN.md G10). Tail duplication, which could copy the join into the
    arm in place of the jump, is left out."""
    program = planned(
        CALLED + "let n = 3 + @tick; f(2, n); "
        "if n > 3 then { f(3, 1); } else { f(4, 2); } print(n);"
    )
    text = _generate(program, False, False, post_duplicate=False).text
    lines = text.splitlines()
    addresses = [int(m) for m in re.findall(r"^set _ret\d+ (\d+)$", text, re.MULTILINE)]
    assert len(addresses) == 3
    for n in addresses:
        assert not re.fullmatch(r"jump \d+ always", lines[n])
    assert "".join(emulated(program, text).printed) == "040124"


def test_a_parameter_that_always_holds_one_constant_is_never_set() -> None:
    """``k = 2`` for every call: ``f`` writes ``k`` nowhere, so it reads 2
    itself, and ``k`` is set nowhere (copy propagation past jumps, CODEGEN.md
    G10). Tail duplication, which could copy ``f`` into each call with ``k``
    known, is left out."""
    program = planned(
        CALLED + "let n = 3 + @tick; f(2, n); f(2, n + 1); f(2, 7); print(n);"
    )
    text = _generate(program, False, False, post_duplicate=False).text
    assert re.findall(r"^set _v\d+ 2$", text, re.MULTILINE) == []
    assert re.search(r"^jump \d+ lessThan _v\d+ 2$", text, re.MULTILINE)
    assert "".join(emulated(program, text).printed) == "0405074"


def test_a_value_kept_across_a_call_still_reaches_copies_of_the_function() -> None:
    """Across calls, a ``set`` goes only after tail duplication: ``k = 9``
    before the last call is what folds the copy of ``f`` made there, whose
    bounds check then always stops (CODEGEN.md G10)."""
    program = planned(
        "func f(a: &Array<number, 4>, n: number, k: number) -> number "
        "{ let mut s = 0; for i in 0..n do { s += a[k] + n * n; } s } "
        "let a = [1, 2, 3, 4]; print(f(&a, 3, 2)); print(f(&a, 0, 9)); "
        "print(f(&a, 2, 9));"
    )
    text = generate(program).text
    got = emulated(program, text)
    assert ("".join(got.printed), got.ending) == ("360", "stop")
    assert sum(executed_lines(program, text).values()) == 18


def _two_calls(body: list[post.Item]) -> list[post.Item]:
    """``k = 2`` before each of two calls of a function made of ``body``."""
    f, back, again = Label("_lf"), Label("_lback"), Label("_lagain")
    k, ret = Var("_v1"), Var("_ret0")
    return [
        Set(k, 2),
        SetLabel(ret, back),
        flow.Always(f),
        flow.LabelDef(back),
        Set(k, 2),
        SetLabel(ret, again),
        flow.Always(f),
        flow.LabelDef(again),
        post.Raw(["print", "_v1"]),
        flow.End(),
        flow.LabelDef(f),
        *body,
        post.Raw(["set", "@counter", "_ret0"]),
    ]


@pytest.mark.parametrize(
    ("body", "sets"),
    [
        ([post.Raw(["print", "_v1"])], 1),
        ([post.Raw(["op", "add", "_v1", "_v1", "1"])], 2),
        ([post.Raw(["sensor", "_v1", "@unit", "@x"])], 2),
    ],
)
def test_a_frame_value_is_kept_across_a_call_that_doesnt_write_it(
    body: list[post.Item], sets: int
) -> None:
    items = _two_calls(body)
    post._redundant_sets(post._View(items), across_calls=True)
    kept = [i for i in items if isinstance(i, Set) and i.to_mlog() == "set _v1 2"]
    assert len(kept) == sets


def test_a_frame_value_is_forgotten_where_a_jump_enters() -> None:
    items = _two_calls([post.Raw(["print", "_v1"])])
    # A jump to the first call's return address, which ``k`` may reach
    # holding anything.
    items.insert(0, flow.NotEqual(Label("_lback"), Var("_v9"), 0))
    assert not post._redundant_sets(post._View(items), across_calls=True)


def test_a_branch_turns_around_only_once_tail_duplication_is_done() -> None:
    # The second `set _v3 2` goes, as `_v3` already holds 2, but the two
    # jumps around it don't become `jump _lhead lessThan _v1 _v0` until
    # tail duplication is done: the loop's first pass is copied in place of
    # `jump _lhead`, where `_v3 * _v3` folds to 4 (CODEGEN.md G10, #42).
    leave, head = Label("_lexit"), Label("_lhead")
    items: list[post.Item] = [
        post.Raw(["set", "_v3", "2"]),
        flow.GreaterThanEq(leave, Var("_v1"), Var("_v0")),
        post.Raw(["set", "_v3", "2"]),
        flow.Always(head),
        flow.LabelDef(leave),
        post.Raw(["print", "_v3"]),
        post.Raw(["end"]),
        flow.LabelDef(head),
        post.Raw(["op", "mul", "_v4", "_v3", "_v3"]),
        post.Raw(["op", "add", "_v3", "_v3", "1"]),
        post.Raw(["print", "_v4"]),
        flow.LessThan(head, Var("_v3"), Var("_v1")),
        flow.Always(leave),
    ]
    post.optimize_mlog(items, LIMIT, {head: 10.0})
    lines = [i.to_mlog() for i in items if not isinstance(i, flow.LabelDef)]
    assert lines[:5] == [
        "set _v3 2",
        "jump _lexit greaterThanEq _v1 _v0",
        "set _v3 3",
        "print 4",
        "jump _lhead lessThan 3 _v1",
    ]


def test_a_return_address_threads_through_jumps_but_not_past_the_end() -> None:
    f, back, join, past = (
        Label("_lf"),
        Label("_lback"),
        Label("_ljoin"),
        Label("_lpast"),
    )
    ret = Var("_ret0")
    items: list[post.Item] = [
        SetLabel(ret, back),
        flow.Always(f),
        flow.LabelDef(back),
        flow.Always(join),
        flow.LabelDef(join),
        flow.Always(past),
        flow.LabelDef(f),
        post.Raw(["set", "@counter", "_ret0"]),
        flow.LabelDef(past),
    ]
    assert post._thread_returns(post._View(items))
    first = items[0]
    assert isinstance(first, SetLabel) and first.label == join


def test_uncalled_functions_emit_nothing() -> None:
    body = " ".join(f"print(x + {k});" for k in range(10))
    program = planned(
        f"func big(x: number) {{ {body} }} func unused() {{ big(1); big(2); big(3); }} "
        "print(1);"
    )
    assert "big" in program.functions
    output = generate(program)
    assert set(output.sizes) == {""}
    assert output.text == "print 1\n"  # past the last line, MLOG starts over


def test_tail_call_forwards_the_return_address() -> None:
    program = planned(
        "func even(n: number) -> bool { if n == 0 then { true } else { odd(n - 1) } } "
        "func odd(n: number) -> bool { if n == 0 then { false } else { even(n - 1) } } "
        "print(even(10)); print(even(7));"
    )
    text = generate(program).text
    assert re.search(r"set _ret\d _ret\d", text)
    assert "write" not in text
    assert emulated(program, text).printed == ["1", "0"]


CALLED_IN_A_LOOP = (
    "func f(k: number, x: number) -> number "
    "{ let mut a = 0; for j in 0..k do { a += x * j; print(j); } a } "
    "let n = 3 + @tick; let m = 2 + @tick; let mut s = 0; "
    "for i in 0..n do { BODY } "
    "print(s); print(f(1, 1)); print(f(2, 2));"
)
"""``f`` is called often enough not to be inlined (CALLS.md C2): in a loop
of 4 passes (``@tick`` reads 1), then twice after it."""


def _first_loop(text: str) -> list[str]:
    """The lines from the target of the first jump back up to that jump."""
    lines = text.splitlines()
    for n, line in enumerate(lines):
        toks = line.split()
        if toks[0] == "jump" and int(toks[1]) <= n:
            return lines[int(toks[1]) : n + 1]
    raise AssertionError("no loop")


def test_invariant_call_frame_setup_moves_out_of_the_loop() -> None:
    program = planned(CALLED_IN_A_LOOP.replace("BODY", "s += f(m, i);"))
    text = generate(program).text
    loop = _first_loop(text)
    # The return address and ``k = m`` are set once, before the loop; only
    # ``x = i`` changes from one pass to the next (CODEGEN.md G14).
    assert not [line for line in loop if line.startswith("set _ret")]
    before = text.splitlines()[text.splitlines().index(loop[0]) - 2 :][:2]
    assert re.fullmatch(r"set _v\d+ _v1", before[0])
    assert re.fullmatch(r"set _ret\d+ \d+", before[1])
    assert "".join(emulated(program, text).printed) == "0120120120121800012"
    # Once for the loop, once for each call after it.
    assert executed_lines(program, text)["set _ret1"] == 3


def test_call_frame_setup_on_some_passes_only_stays_in_the_loop() -> None:
    """A call on every other pass: set before the loop, it would run once
    more than it does when the loop never calls (CODEGEN.md G14)."""
    program = planned(
        CALLED_IN_A_LOOP.replace("BODY", "if i % 2 == 0 then { s += f(m, i); }")
    )
    text = generate(program).text
    assert [line for line in _first_loop(text) if line.startswith("set _ret")]
    assert "".join(emulated(program, text).printed) == "012012600012"
    assert executed_lines(program, text)["set _ret1"] == 4


def test_two_calls_in_a_loop_each_set_their_frame() -> None:
    """Two calls to one function in a loop write its parameters and return
    address twice on each pass: neither is invariant (CODEGEN.md G14)."""
    program = planned(
        CALLED_IN_A_LOOP.replace("BODY", "s += f(m, i); s += f(m, i + 1);")
    )
    text = generate(program).text
    loop = _first_loop(text)
    assert len([line for line in loop if line.startswith("set _ret")]) == 2
    assert len([line for line in loop if re.fullmatch(r"set _v\d+ _v1", line)]) == 2
    printed = "".join(emulated(program, text).printed)
    assert printed == "012" * 8 + "4800012"
    assert executed_lines(program, text)["set _ret1"] == 10


def test_parallel_copy_breaks_cycles() -> None:
    em = _Emitter(planned("print(1);"), name_values(planned("print(1);")))
    a, b, c = Var("a"), Var("b"), Var("c")
    em.parallel_copy([(a, b), (b, a), (c, a)])
    text = [i.to_mlog() for i in em.out]
    values = {"a": 1, "b": 2, "c": 3, "_t0": None}
    for line in text:
        _, d, s = line.split()
        values[d] = values[s]
    assert (values["a"], values["b"], values["c"]) == (2, 1, 1)


def test_bounds_check_jumps_to_one_stop() -> None:
    program = planned(
        "let i = @tick; let mut a = [1, 2, 3]; a[i] = 5; print(a[i + 1]);",
        Options(memory=("cell1",)),
    )
    text = generate(program).text
    lines = text.splitlines()
    assert lines[-1] == "stop"
    stops = [ln for ln in lines if ln.startswith(f"jump {len(lines) - 1} ")]
    # 0 <= i, i < 3 and i + 1 < 3: that i + 1 >= 0 follows (OPTIMIZE.md O20).
    assert len(stops) == 3
    assert emulated(program, text) == reference(program)


def test_declarations_come_first_or_after_the_program() -> None:
    # A branch before the array: its zero stores don't run before every
    # access, so they can't declare its names (G16).
    source = (
        "let i = @tick; if i > 3 then { print(1); } let mut a = [0; 22]; "
        "a[i] = 4; a[i + 20] = 5; print(a[i] + a[21]);"
    )
    program = planned(source, Options(prefer="keyed"))
    first = generate(program, declare_unreached=False)
    lines = first.text.splitlines()
    # The first run only (MINDUSTRY.md §6).
    assert lines[0] == "jump 6 notEqual _decl 0"
    assert lines[1].startswith("draw triangle graphite-press multi-press")
    assert lines[5] == "set _decl 1"
    assert "copper-wall-large" in first.text  # the 19th of 22
    assert first.sizes["(declarations)"] == 6
    assert emulated(program, first.text).printed == ["9"]
    assert program.storage is not None
    twice = emulated(program, first.text, runs=2)
    assert twice.printed == ["9", "9"]
    assert twice.log == []
    # After the program, any line that names them declares them: here the
    # zero stores do, so no triangle is left (STORAGE.md §8.3, G16).
    program = planned(source, Options(prefer="keyed"))
    last = generate(program)  # the default
    assert "draw triangle" not in last.text
    assert "(declarations)" not in last.sizes
    assert emulated(program, last.text, runs=2).printed == ["9", "9"]


def test_names_set_before_any_access_need_no_declaration() -> None:
    # The zero stores open every run, before any keyed access: they declare
    # the names, and the first-run block goes with its guard (G16).
    source = (
        "let i = @tick; let mut a = [0; 22]; a[i] = 4; a[i + 20] = 5; "
        "print(a[i] + a[21]);"
    )
    program = planned(source, Options(prefer="keyed"))
    output = generate(program)
    lines = output.text.splitlines()
    assert lines[:2] == ["set _v0 @tick", "set graphite-press 0"]
    assert "draw triangle" not in output.text
    assert "_decl" not in output.text
    assert "(declarations)" not in output.sizes
    twice = emulated(program, output.text, runs=2)
    assert twice.printed == ["9", "9"]
    assert twice.log == []


def test_rewritten_lines_before_any_access_declare_names() -> None:
    # The stores that open every run come out of the MLOG rewrites as new
    # lines (``Raw``): they name the keyed elements before any access all
    # the same, so no triangle is left and no first-run guard (G16).
    source = (
        "let seed = @tick; let mut a = [0; 16]; "
        "for i in 0..16 do { a[i] = (i * 7919 + seed * 31) % 101; } "
        "let k = @tick % 16; print(a[k]);"
    )
    program, output = compile_program(source)
    lines = output.text.splitlines()
    assert lines[0] == "op mul _v0 @tick 31"
    assert "op mod graphite-press _v1 101" in lines
    assert any(line.startswith("lookup block") for line in lines)
    assert "draw triangle" not in output.text
    assert "_decl" not in output.text
    twice = emulated(program, output.text, runs=2)
    assert twice.printed == reference(program).printed * 2
    assert twice.log == []


def test_unused_operands_declare_keys() -> None:
    # A keyed stack's names are never stored by name: after the program,
    # they go first into operands lines leave unused (G16).
    program = planned(FIB, Options(prefer="keyed"))
    assert program.storage is not None
    names = sorted(program.storage.declared)
    output = generate(program, declare_unreached=True)
    lines = output.text.splitlines()
    hosted = [ln for ln in lines if re.fullmatch(r"jump \d+ always \S+ \S+", ln)]
    assert hosted
    triangles = [ln for ln in lines if ln.startswith("draw triangle")]
    assert len(triangles) < -(-len(names) // 6)
    words = {w for ln in lines for w in ln.split()}
    assert all(n in words for n in names)
    assert emulated(program, output.text, runs=2).printed == ["55", "55"]


def test_declaring_writes_names_after_the_operands_used() -> None:
    floor = Declaring(op.Floor(Var("r"), Var("x")), ("kiln",))
    assert floor.to_mlog() == "op floor r x kiln"
    clear = Declaring(draw.Clear(1, 2, 3), ("a", "b", "c"))
    assert clear.to_mlog() == "draw clear 1 2 3 a b c"
    assert Declaring(flow.Always(4), ("a", "b")).to_mlog() == "jump 4 always a b"
    assert unused_operands(op.Add(Var("r"), 1, 2)) == 0
    assert unused_operands(draw.Triangle(1, 2, 3, 4, 5, 6)) == 0
    assert unused_operands(draw.Reset()) == 6
    with pytest.raises(AssertionError):
        Declaring(op.Floor(Var("r"), Var("x")), ("a", "b"))
    # The unused operand doesn't change what the line computes.
    assert emulate("op floor r 2.5 kiln\nprint r").printed == ["2"]
    assert emulate("op abs r -3 kiln\nprint r").printed == ["3"]


def test_large_constants_are_rejected() -> None:
    program = planned("let x = @tick; print(x * 100000000000000000000);")
    with pytest.raises(CodegenError, match="can't be written as an MLOG number"):
        generate(program)


def test_fractions_are_plain_decimals() -> None:
    text = generate(planned("let x = @tick; print(x * 0.0000001 + 2.5);")).text
    assert "0.0000001" in text
    assert "e-" not in text


def test_too_large_a_program_reports_functions_and_inlining() -> None:
    body = " ".join(f"print(x * {k} + @tick);" for k in range(500))
    calls = " ".join(f"big({k}); helper({k});" for k in range(10))
    program = planned(
        f"func big(x: number) {{ {body} }} func helper(x: number) {{ print(x); }} "
        f"{calls} print(@tick);"
    )
    with pytest.raises(CodegenError) as error:
        generate(program)
    message = str(error.value)
    assert f"more than the {LIMIT}" in message
    assert "big" in message
    assert "inlined helper: 10 call site(s)" in message
    # The loop runs 4 times, which the estimate knows (G11): more than its
    # lines once, and far less than the 10 times of a loop of unknown length.
    loop = generate(planned("let t = @tick; for i in 0..4 do { print(i * t); }"))
    assert loop.sizes[""] < loop.executed[""] < 4 * loop.sizes[""]
    report = generate(planned(FIB, *STACK)).report()
    assert "stack in memory block bank1, 512 slots" in report
    assert "memory block cell1" not in report  # fib has no arrays
    output = generate(program, check_limit=False)
    assert output.lines > LIMIT
    assert output.sizes["big"] > 100


# The command line.


def test_cli_compiles_a_file(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    from mist import main

    source = tmp_path / "fib.mist"
    source.write_text(FIB)
    out = tmp_path / "fib.mlog"
    assert main([str(source), "--stack", "bank1", "-o", str(out)]) == 0
    text = out.read_text()
    assert "read @counter bank1 _sp" in text
    # The stack keeps values that might be null: build 160 memory, guarded.
    assert "notEqual @blockCount" in text
    from mist.storage.content import load

    content = dict(load("v8").categories)
    assert emulate(text, content=content).printed == ["55"]


def test_cli_reports_errors(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    from mist import main

    source = tmp_path / "bad.mist"
    source.write_text("print(x);")
    assert main([str(source)]) == 1
    assert "unknown name 'x'" in capsys.readouterr().err
    source.write_text("let x = 1\nprint(x);")  # a syntax error: no traceback
    assert main([str(source)]) == 1
    err = capsys.readouterr().err
    assert err == (
        "error: expected ';' after the statement, found 'print'\n"
        f" --> {source}:2:1\n"
        "  |\n"
        "2 | print(x);\n"
        "  | ^^^^^\n"
        "\n"
        "error: aborting due to 1 previous error\n"
    )


FILLS = (
    "let mut a = [0; 512]; let mut b = [1; 512]; let mut k = [2; 200]; "
    "let n = floor(@time % 512); let m = floor(@time % 200); "
    "a[n] = b[511 - n] + 3; b[n] = a[n] * 2; k[m] = a[n]; "
    "print(a[n] + b[n] + a[m] + b[floor(@time % 9)] + k[m] + k[floor(@time % 8)]);"
)


def test_runs_of_equal_stores_become_loops_only_past_the_limit() -> None:
    options = Options(memory=("bank1", "bank2"), memory_keeps_object=True)
    program = planned(FILLS, options)
    unrolled = planned(FILLS, options)
    from mist.codegen.emit import _generate

    long = _generate(unrolled, False, loop_fills=False)
    output = generate(program)
    # Unrolled, the initializations alone take over 1,200 lines. Below the
    # limit they stay unrolled (DECISIONS.md V8: no silent speed-for-size
    # trade), so this is only done to fit.
    assert long.lines > LIMIT
    assert output.lines < 100
    assert "3 array initialization(s) as loops, to fit the limit" in output.report()
    text = output.text
    assert re.search(
        r"write [01] bank\d _t0\nop add _t0 _t0 1\njump \d+ lessThanEq _t0 511", text
    )
    assert "lookup block _t1 _t0" in text  # the keyed array's loop
    assert "".join(emulated(program, text).printed) == "".join(
        emulated(unrolled, long.text).printed
    )


def test_short_runs_and_programs_that_fit_stay_unrolled() -> None:
    program = planned(
        "let mut a = [0; 100]; a[floor(@time % 100)] = 1; "
        "print(a[floor(@time % 7)] + a[floor(@time % 5)]);",
        Options(memory=("bank1",)),
    )
    text = generate(program).text
    assert text.count("write 0 bank1") == 100


def test_constant_keyed_arrays_are_initialized_on_the_first_run_only() -> None:
    program = planned(
        "let t = [3, 1, 4, 1, 5]; let mut m = [0, 0, 0]; "
        "let i = floor(@time % 5); m[floor(@time % 3)] = t[i]; "
        "print(t[i] + m[floor(@time % 2)]);",
        Options(prefer="keyed"),  # ``t`` would be a string (STORAGE.md §5.8)
    )
    text = generate(program).text
    lines = text.splitlines()
    first_run_ends = lines.index("set _decl 1")
    # A write to a constant key is the keyed variable's `set` (G10).
    t_writes = [
        n for n, x in enumerate(lines) if re.fullmatch(r"set [a-z]\S* [3145]", x)
    ]
    m_writes = [n for n, x in enumerate(lines) if re.fullmatch(r"set [a-z]\S* 0", x)]
    assert len(t_writes) == 5 and max(t_writes) < first_run_ends
    assert len(m_writes) == 3 and min(m_writes) > first_run_ends  # it is written later
    once = emulated(program, text).printed
    assert emulated(program, text, runs=3).printed == once * 3


def test_rand_is_never_merged_and_bounds_its_index() -> None:
    source = (
        "let mut a = [0; 5]; for i in 0..3 do { a[floor(rand(5))] += 1; } "
        "print(rand(2) - rand(2)); print(a[floor(rand(5))]);"
    )
    program = planned(source)
    text = generate(program).text
    # Each call runs each time, none merged or hoisted (copies of a line,
    # made to save jumps, may hold more than one).
    assert executed_lines(program, text)["op rand"] == 3 + 2 + 1
    assert "greaterThanEq" not in text  # floor(rand(5)) is within 0..4: no check
    assert "".join(emulated(program, text).printed) == "".join(
        run(lower_source(source)).printed
    )


def test_rand_takes_one_number() -> None:
    with pytest.raises(ValueError, match="expected a number, found a str"):
        lower_source('print(rand("x"));')


@pytest.mark.parametrize("negate", ["", "not "])
def test_a_branch_on_a_stored_comparison_tests_the_comparison(negate: str) -> None:
    source = (
        "let x = floor(@time % 7); let f = x == 0; "
        f'if {negate}f then {{ print("a"); }} else {{ print("b"); }}'
    )
    program = planned(source)
    text = generate(program).text
    assert "op equal" not in text and "op not" not in text
    assert "".join(emulated(program, text).printed) == "".join(
        run(lower_source(source)).printed
    )


THREADED = """
let x = floor(@time % 7);
let fresh = x == 0;
let mut n = 0;
if fresh then { while n < x + 5 do { n += 1; } }
if fresh then { print("fresh"); } else { print("old"); }
print(n);
"""


def test_a_condition_already_settled_is_not_tested_again() -> None:
    program = planned(THREADED)
    text = generate(program).text
    lines = text.splitlines()
    # The path through the first `else` goes straight to `print "old"`,
    # and the loop's exit, where fresh is true, to `print "fresh"`: only
    # the first test and the one after a loop that ran zero times remain.
    assert sum(x.startswith("jump") and "equal" in x for x in lines) == 2
    assert executed_lines(program, text).get("jump", 0) <= 2
    assert "".join(emulated(program, text).printed) == "".join(
        run(lower_source(THREADED)).printed
    )


@pytest.mark.parametrize(
    "source",
    [
        "let mut s = 0; for i in 0..5 do { s += rand(1); } print(s);",
        (
            "func roll() -> number { rand(6) } "
            "let mut s = 0; for i in 0..5 do { s += roll(); } print(s);"
        ),
    ],
)
def test_rand_stays_in_a_loop_that_writes_nothing(source: str) -> None:
    program = planned(source)
    text = generate(program).text
    lines = text.splitlines()
    loop = next(
        n for n, x in enumerate(lines) if x.startswith("jump ") and "lessThan" in x
    )
    body = int(lines[loop].split()[1])
    assert lines[body].startswith("op rand")  # in the body, not before the loop
    # Once per pass: never hoisted, though the first pass may be peeled.
    assert executed_lines(program, text)["op rand"] == 5


def _checked(source: str, options: Options | None = None) -> bool:
    """Whether the program keeps a bounds check (a jump to the stop)."""
    text = generate(planned(source, options)).text
    return "stop" in text


SIEVE = """
let limit = 1023;
let mut composite = [false; 512];
let mut p = 3;
while p * p <= limit do {
    if not composite[(p - 1) / 2] then {
        let mut m = p * p;
        while m <= limit do { composite[(m - 1) / 2] = true; m += 2 * p; }
    }
    p += 2;
}
let mut count = 1;
for i in 1..512 do { if not composite[i] then { count += 1; } }
print(count);
"""


def test_a_nested_sieve_needs_no_bounds_checks() -> None:
    # p * p <= limit bounds p; m <= limit bounds m once the outer loop's
    # p has settled, so (m - 1) / 2 is within 0..511.
    options = Options(memory=("bank1",))
    program = planned(SIEVE, options)
    text = generate(program).text
    assert "stop" not in text
    assert emulated(program, text, block="bank1").printed == ["172"]
    # One more entry than fits: the check must stay.
    assert _checked(SIEVE.replace("limit = 1023", "limit = 1025"), options)


@pytest.mark.parametrize(
    ("condition", "size", "checked"),
    [
        ("i + 1 < 10", 9, False),  # i <= 8
        ("i + 1 < 10", 8, True),
        ("i - 2 <= 5", 8, False),  # i <= 7
        ("i - 2 <= 5", 7, True),
        ("12 - i >= 4", 9, False),  # i <= 8
        ("3 * i < 30", 10, False),  # i < 10
        ("3 * i < 30", 9, True),
        ("i * i <= 80", 9, False),  # i <= 8
        ("i * i <= 81", 9, True),  # i can be 9
        ("i * i < 81", 9, False),
    ],
)
def test_a_condition_on_an_operation_bounds_its_operand(
    condition: str, size: int, checked: bool
) -> None:
    source = (
        f"let mut a = [0; {size}]; let i = floor(rand(1000)); "
        f"if {condition} then {{ a[i] = 1; }} print(a[0]);"
    )
    assert _checked(source) == checked


def test_an_operation_that_can_overflow_bounds_nothing() -> None:
    # y reaches 1e162, so y * y is infinite, so null: and null <= 100 holds.
    source = (
        "let mut a = [0; 11]; let x = floor(rand(1e18)); "
        "let y = x * x * x * x * x * x * x * x * x; "
        "if y * y <= 100 then { a[y] = 1; } print(a[0]);"
    )
    assert _checked(source)


def test_a_value_that_can_be_null_is_not_bounded_by_a_comparison() -> None:
    # A sensed value can be null; null * null is 0, which passes.
    source = (
        "link b = door1; let mut a = [0; 11]; let x = b.sensor(@x); "
        "if x * x <= 100 then { a[x] = 1; } "
        "if x + 1 <= 10 then { a[x] = 2; } print(a[0]);"
    )
    text = generate(planned(source)).text
    assert text.count("stop") >= 1 and text.count("greaterThanEq") >= 2


def test_loop_conditions_bound_exactly_what_they_can() -> None:
    # v is tested directly; w grows once from at most 9, so w * w stays
    # finite and bounds w: neither needs a check.
    safe = (
        "let mut a = [0; 10]; let mut v = 1; "
        "while v <= 9 do { a[v] = 1; v *= 3; } "
        "let mut w = 1; while w * w <= 81 do { a[w] = 2; w = w * 1e18; } "
        "print(a[floor(rand(10))]);"
    )
    assert not _checked(safe)
    # u can start near 1e162: u * u overflows to null, which passes
    # `<= 81`, so a[u] must keep its check.
    unsafe = (
        "let mut a = [0; 10]; let x = floor(rand(1e18)); "
        "let mut u = x * x * x * x * x * x * x * x * x; "
        "while u * u <= 81 do { a[u] = 2; u += 1; } print(a[floor(rand(10))]);"
    )
    assert _checked(unsafe)


LOOPS = {
    "zero passes": (
        "let n = floor(@time % 7); let mut i = 10; let mut s = 0; "
        "while i < n do { s += i; i += 1; } print(s); print(i);"
    ),
    "counted": "let mut s = 0; for i in 0..floor(@time % 7) + 5 do { s += i; } print(s);",
    "break": (
        "let mut i = 0; while i < 100 do { if i * i > floor(@time % 7) + 20 then "
        "{ break; } i += 1; } print(i);"
    ),
    "continue": (
        "let mut s = 0; for i in 0..floor(@time % 7) + 12 do { "
        "if i % 3 == 0 then { continue; } s += i; } print(s);"
    ),
    "while continue": (
        "let n = floor(@time % 7) + 10; let mut i = 0; let mut s = 0; while i < n do { "
        "i += 1; if i % 2 == 0 then { continue; } s += i; } print(s); print(i);"
    ),
    "nested": (
        "let n = floor(@time % 7) + 4; let mut s = 0; let mut i = 0; "
        "while i < n do { let mut j = i; while j * 2 < n + i do { "
        "if j == 5 then { break; } s += j; j += 1; } i += 1; } print(s);"
    ),
    "test with effects": (
        "let mut s = 0; let mut k = 0; while rand(10) < 20 and k < 6 do { "
        "k += 1; s += k; } print(s);"
    ),
    "test reads the world": (
        "let mut k = 0; while @time < 100 and k < 3 do { k += 1; } print(k);"
    ),
}


@pytest.mark.parametrize("name", LOOPS)
def test_loop_tests_at_the_bottom_behave_as_at_the_top(name: str) -> None:
    source = LOOPS[name]
    program = planned(source)
    text = generate(program).text
    assert "".join(emulated(program, text).printed) == "".join(
        run(lower_source(source)).printed
    )
    from mist.codegen.emit import _generate

    flat = _generate(program, False, loop_fills=False, rotate=False).text
    # Every case may have its test copied to the bottom, those that read
    # the world or call rand too: the copy runs in place of the header. It
    # never runs more instructions than the test at the top (where tail
    # duplication, G10, may already have done the same).
    ran = sum(executed_lines(program, text).values())
    assert ran <= sum(executed_lines(program, flat).values())


def test_a_loop_test_is_copied_to_the_bottom_of_the_loop() -> None:
    source = "let n = floor(@time % 7) + 5; let mut i = 0; while i < n do { print(i); i += 1; } "
    lines = generate(planned(source)).text.splitlines()
    tests = [x for x in lines if x.startswith("jump") and "lessThan" in x]
    # Once before the first pass, once at the bottom; no jump back up to
    # the first.
    assert len(tests) == 2
    first = lines.index(tests[0])
    assert f"jump {first} always" not in lines


def test_a_long_or_effectful_loop_test_is_copied_too() -> None:
    # Three instructions before the test, and a test that calls rand: both
    # are copied to the bottom (DOCS §8.1), and run once per test as before.
    long = "let mut i = 0; while (i * 3 + 1) * 2 - 1 < 99 do { print(i); i += 1; }"
    effect = "let mut i = 0; while rand(10) + i < 30 do { print(i); i += 1; }"
    for source in (long, effect):
        program = planned(source)
        text = generate(program).text
        assert not any(
            x.startswith("jump") and x.endswith("always") for x in text.splitlines()
        )
        assert "".join(emulated(program, text).printed) == "".join(
            run(lower_source(source)).printed
        )
    program = planned(effect)
    counts = executed_lines(program, generate(program).text)
    assert counts["op rand"] == counts["print _v0"] + 1


# A join whose first line is the one reader of its block parameter, before
# a long straight run that no jump leaves (so no copy of 12 lines is made).
JOIN_CONSUMER = """
let mut s = 0;
let mut t = 0;
let mut i = floor(@time % 1);
while i < 30 do {
    let v = if i % 3 == 0 then { 7 } else { i };
    s += v * i;
    t = (t + s % 7 + abs(t - s) + floor(t / 3) + ceil(s / 5) + max(s, t)) % 1000;
    s = (s + t % 13 + min(s, t) + floor(s / 7) + ceil(t / 9) + abs(s - t * 2)) % 9973;
    i += 1;
}
print(s); print(" "); print(t);
"""


def test_a_joins_one_reader_of_its_parameter_moves_into_each_predecessor() -> None:
    # G10: the line that reads the edge copy is copied in place of the jump
    # to the join, and reads the copied value; the copies go on both edges.
    program = planned(JOIN_CONSUMER)
    text = generate_jumps(program).text
    lines = text.splitlines()
    mod = next(
        n for n, x in enumerate(lines) if re.fullmatch(r"op mod _v\d+ _v\d+ 3", x)
    )
    i = lines[mod].split()[3]
    arms = lines[mod + 1 : mod + 5]
    assert arms[0].startswith("jump ") and arms[0].endswith(" 0")
    assert re.fullmatch(rf"op mul (_v\d+) {i} {i}", arms[1])
    assert arms[2].endswith(" always")
    assert re.fullmatch(rf"op mul (_v\d+) 7 {i}", arms[3])
    assert not any(x.startswith("set ") and x.endswith(" 7") for x in lines)
    printed = "".join(emulated(program, text).printed)
    assert printed == "".join(run(lower_source(JOIN_CONSUMER)).printed)
    assert printed == "5718 998"
    # No edge copy is left to run in the loop: only the first sets run.
    counts = executed_lines(program, text)
    assert all(n == 1 for k, n in counts.items() if k.startswith("set "))


def test_a_parameter_read_again_later_keeps_its_edge_copy() -> None:
    # The value is read past the copied line: its copy would stay, so no
    # line is copied for it.
    source = JOIN_CONSUMER.replace("s += v * i;", "s += v * i; t += v;")
    program = planned(source)
    text = generate_jumps(program).text
    lines = text.splitlines()
    assert any(re.fullmatch(r"set _v\d+ 7", x) for x in lines)
    assert not any(re.fullmatch(r"op mul _v\d+ 7 _v\d+", x) for x in lines)
    assert "".join(emulated(program, text).printed) == "".join(
        run(lower_source(source)).printed
    )


def test_loop_tests_at_the_bottom_give_way_to_the_limit() -> None:
    from mist.codegen.emit import _generate

    loops = "let n = floor(@time % 7) + 9; " + " ".join(
        f"let mut i{k} = 0; while i{k} * i{k} < n do {{ i{k} += 1; }}" for k in range(8)
    )

    def size(program: Program, rotate: bool = True) -> int:
        return _generate(
            program, False, loop_fills=False, rotate=rotate, post_duplicate=False
        ).lines

    # Enough prints that the program fits exactly with its tests at the top.
    # Prints of a variable: constants would merge into one (G10).
    head = "let x = @time; print(x); print(x); "
    base = size(planned(head + loops), rotate=False)
    source = head + "print(x); " * (LIMIT - base) + loops
    program = planned(source)
    assert size(program, rotate=False) == LIMIT
    assert size(program) > LIMIT
    output = generate(program)
    assert output.lines <= LIMIT
    assert "".join(emulated(program, output.text).printed) == "".join(
        run(lower_source(source)).printed
    )


SPANNED = """
let n = floor(@time % 7) + 1000;
let mut a = [0; 1000];
for i in 0..n - 6 do { a[i] = i * 2; }
a[999] = 7; a[3] = 5;
let mut b = [0; 1000];
for i in 0..1000 do { b[i] = a[i]; }
b[600] = -1;
print(a[600] + b[600]); print(a[999]); print(b[3]);
let mut s = 0;
for i in 0..1000 do { s += a[i]; }
print(s);
print(sum_of(&b));
func sum_of(c: &Array<number, 1000>) -> number {
  let mut t = 0; for i in 0..1000 do { t += c[i]; } t
}
"""


def test_an_array_larger_than_a_bank_spans_banks() -> None:
    from mist.ir.nodes import Spanned

    options = Options(memory=("bank1", "bank2", "bank3", "bank4"))
    program = planned(SPANNED, options)
    assert program.storage is not None
    (first, *_rest) = program.storage.spans
    assert isinstance(first, Spanned) and first.capacity == 512
    text = generate(program).text
    lines = text.splitlines()
    # On the first run: the build guard, then the table.
    assert re.fullmatch(r"jump 1 notEqual @blockCount \d+", lines[1])
    assert any(re.fullmatch(r"write bank\d bank\d \d+", x) for x in lines[2:6])
    assert "".join(emulated(program, text).printed) == "".join(
        run(lower_source(SPANNED)).printed
    )


def test_a_spanned_index_out_of_range_stops() -> None:
    source = (
        "let mut a = [0; 700]; let i = floor(@time % 7) + 699; a[i] = 1; print(a[i]);"
    )
    program = planned(source, Options(memory=("bank1", "bank2")))
    text = generate(program).text
    assert emulated(program, text).ending == "stop"


def test_spanning_needs_memory_that_keeps_objects() -> None:
    source = (
        "let mut a = [0; 700]; a[floor(@time % 7)] = 1; print(a[floor(@time % 5)]);"
    )
    with pytest.raises(StorageError, match="build 160"):
        planned(source, Options(memory=("bank1", "bank2"), memory_keeps_object=False))


def test_a_spanned_table_goes_where_there_is_room() -> None:
    from mist.ir.nodes import Spanned

    source = (
        "let mut a = [0; {n}]; a[floor(@time % 7)] = 1; print(a[floor(@time % 5)]);"
    )
    # 1020 of 1024 numbers: the table fits after the data, in bank2.
    program = planned(source.format(n=1020), Options(memory=("bank1", "bank2")))
    assert program.storage is not None
    (layout,) = program.storage.spans
    assert isinstance(layout, Spanned)
    assert (layout.table, layout.table_base) == ("bank2", 1020 - 512)
    # Too big for two banks and a table.
    with pytest.raises(StorageError, match="no storage fits"):
        planned(source.format(n=1024), Options(memory=("bank1", "bank2")))
    # An unused block takes the table at its head: no add to find a part.
    options = Options(memory=("bank1", "bank2", "cell1"))
    program = planned(source.format(n=1020), options)
    assert program.storage is not None
    (layout,) = program.storage.spans
    assert isinstance(layout, Spanned)
    assert (layout.table, layout.table_base) == ("cell1", 0)
    text = generate(program).text
    # The part read straight from the table, at its own value.
    assert (
        len(re.findall(r"^op shr (\S+) .*\nread \S+ cell1 \1$", text, re.MULTILINE))
        == 2
    )
    assert emulated(program, text).printed == reference(program).printed
    # A memory array that needs that block gets it: the table goes back.
    two = "let mut b = [0; 64]; b[floor(@time % 9)] = 2; print(b[floor(@time % 3)]); "
    program = planned(two + source.format(n=1020), options)
    assert program.storage is not None
    (layout,) = program.storage.spans
    assert (layout.table, layout.table_base) == ("bank2", 1020 - 512)


def test_rows_of_a_spanned_array_are_indexed_and_copied() -> None:
    # 5 rows of 130: 650 numbers over two banks; rows cross the boundary.
    source = (
        "let mut a = [" + ", ".join(["[0; 130]"] * 5) + "]; let r = floor(@time % 4); "
        "for j in 0..130 do { a[r][j] = j; a[4][j] = 2 * j; } "
        "let mut row = [9; 130]; row[5] = 4; a[3] = row; "
        "print(a[r][7] + a[3][5] + a[3][129] + a[4][120]);"
    )
    program = planned(source, Options(memory=("bank1", "bank2")))
    assert program.storage is not None and program.storage.spans
    text = generate(program).text
    assert "".join(emulated(program, text).printed) == "".join(
        run(lower_source(source)).printed
    )


PACKED = """
let n = floor(@time % 7) + 100;
let mut a = [false; 120];
let mut b = [true; 60];
a[3] = true; a[119] = true; b[59] = false;
for i in 0..n do { if i % 3 == 0 then { a[i] = true; } }
for i in 0..60 do { b[i] = a[i] and not b[i]; }
let mut c = [[false; 70]; 2];
c[1][floor(@time % 7) + 60] = true;
let mut count = 0;
for i in 0..120 do { if a[i] then { count += 1; } }
for i in 0..60 do { if b[i] then { count += 100; } }
print(count); print(a[3]); print(a[4]); print(b[59]);
print(c[1][61] or c[0][61]); print(flip(&mut a, 7)); print(a[7]);
func flip(x: &mut Array<bool, 120>, i: number) -> bool { x[i] = not x[i]; x[i] }
"""


@pytest.mark.parametrize(
    ("memory", "pack", "row"),
    [
        ((), True, 70),
        (("bank1",), True, 70),
        (("bank1",), False, 70),
        (("cell1",), False, 70),
        (("cell1",), False, 75),
    ],
)
def test_packed_bools_behave_as_unpacked(
    memory: tuple[str, ...], pack: bool, row: int
) -> None:
    source = PACKED.replace(
        "[[false; 70]; 2]",
        "[[" + ", ".join(["false"] * row) + "], [" + ", ".join(["false"] * row) + "]]",
    )
    options = Options(memory=memory, pack=pack)
    program = planned(source, options)
    assert program.storage is not None
    packed = {name for name, _, _ in program.storage.packed}
    if row == 75:
        # a and c each fit the block category, not both (270 of 262): c, the
        # larger, is placed first, and a is packed when the layout finds out
        # (research/ARRAY-GAP.md D1).
        assert packed == {"a"}
    else:
        assert ("a" in packed) == pack
    text = generate(program).text
    expected = run(lower_source(source), mlog_print=True).printed
    assert emulated(program, text).printed == expected


def _chained(lines: list[str], words: frozenset[str]) -> list[str]:
    from mist.codegen import post

    items: list[post.Item] = []
    for line in lines:
        if line.endswith(":"):
            items.append(flow.LabelDef(Label(line[:-1])))
        elif line.startswith("jump"):
            items.append(flow.Always(Label(line.split()[1])))
        else:
            items.append(post.Raw(line.split()))
    loops = not lines[-1].startswith("jump")
    if loops:
        items.append(flow.Always(Label("top")))
    post._cleanup(items, set(), False, words)
    out = [i.to_mlog() for i in items if type(i) is not flow.LabelDef]
    return out[:-1] if loops else out


def test_constant_bitwise_steps_on_a_packed_word_chain() -> None:
    # A packed word is an integer in [0, 2^53): every step converts back
    # to a double exactly, so one step equals two (G10, OPTIMIZE.md O14).
    words = frozenset({"kiln", "_a0_0"})
    head = ["top:", "print kiln"]
    assert _chained(
        [*head, "op or kiln kiln 8", "op or kiln kiln 128", "op or kiln kiln 2048"],
        words,
    ) == ["print kiln", "op or kiln kiln 2184"]
    assert _chained([*head, "op and kiln kiln -9", "op and kiln kiln -129"], words) == [
        "print kiln",
        "op and kiln kiln -137",
    ]
    assert _chained([*head, "op xor kiln kiln 3", "op xor kiln 5 kiln"], words) == [
        "print kiln",
        "op xor kiln kiln 6",
    ]
    # Through a generated variable that is dead after.
    assert _chained(
        [*head, "op or _v0 _a0_0 1", "op or _a0_0 _v0 2", "print _a0_0"], words
    ) == ["print kiln", "op or _a0_0 _a0_0 3", "print _a0_0"]


def test_bitwise_steps_that_may_round_stay() -> None:
    words = frozenset({"kiln"})
    head = ["top:", "print kiln"]
    # Not a packed word: it may be past 2^53, where a step rounds.
    stays = [*head, "op or smelter smelter 1", "op or smelter smelter 2"]
    assert _chained(stays, words) == stays[1:]
    # Constants past 2^53, different operators, a jump target between, and
    # a step whose result is still read.
    for lines in (
        [*head, "op or kiln kiln 9007199254740992", "op or kiln kiln 1"],
        [*head, "op or kiln kiln 1", "op and kiln kiln 3"],
        [*head, "op or kiln kiln 1", "in:", "op or kiln kiln 2", "jump in always"],
        [*head, "op or _v0 kiln 1", "op or kiln _v0 2", "print _v0"],
    ):
        assert _chained(lines, words) == [x for x in lines[1:] if x != "in:"]


def test_a_sieve_sets_each_word_once_per_unrolled_run() -> None:
    source = (
        "link m = message1; let mut is_composite = [false; 600]; "
        "for i in 2..sqrt(600) do { if is_composite[i] then { continue; } "
        "let mut j = i * i; while j < 600 do { is_composite[j] = true; j += i; } } "
        'for i in 2..600 do { if not is_composite[i] then { print(i); print(" "); } } '
        "m.print_flush();"
    )
    program, output = compile_program(source)
    assert program.storage is not None and program.storage.words
    lines = output.text.splitlines()
    for first, second in pairwise(lines):
        a, b = first.split(), second.split()
        if a[:2] == ["op", "or"] and a[2] in program.storage.words:
            assert not (b[:2] == ["op", "or"] and b[2] == b[3] == a[2])
    primes = [n for n in range(2, 600) if all(n % d for d in range(2, n))]
    got = emulated(program, output.text)
    assert "".join(map(str, got.printed)) == "".join(f"{n} " for n in primes)


def test_bools_are_packed_where_that_costs_less() -> None:
    source = "let mut a = [false; {n}]; a[floor(@time % 7)] = true; print(a[floor(@time % 5)]);"
    # Initialized, then used twice: 4 word stores beat 200 element stores.
    few = planned(source.format(n=200))
    assert few.storage is not None and few.storage.packed == (("a", 200, 4),)
    # Used in a loop of 1,000: each access costs more packed.
    busy = planned(
        "let mut a = [false; 200]; for k in 0..1000 do { let j = (k * 7) % 200; "
        "a[j] = not a[j]; } print(a[floor(@time % 5)]);"
    )
    assert busy.storage is not None and not busy.storage.packed
    # --prefer-size: the smaller layout, packed.
    small = planned(
        "let mut a = [false; 200]; for k in 0..1000 do { let j = (k * 7) % 200; "
        "a[j] = not a[j]; } print(a[floor(@time % 5)]);",
        Options(prefer_size=True),
    )
    assert small.storage is not None and small.storage.packed
    big = planned(source.format(n=2000))
    assert big.storage is not None
    assert big.storage.packed == (("a", 2000, 38),)
    # An initialization becomes one store per word: no read-modify-write.
    text = generate(big).text
    assert sum(x.startswith("write") for x in text.splitlines()) <= 38 + 1


def test_elements_set_after_a_packed_initialization_join_its_words() -> None:
    # GVN shares the references of elements 0, 1, 7 and 100 between the
    # initialization and the later stores, whose own stores of false are
    # dead: the words are still set whole, once each (STORAGE.md §5.5).
    source = (
        "let mut a = [false; 600]; a[0] = true; a[1] = true; a[100] = true; "
        "a[7] = true; a[7] = false; a[7] = true; "
        "let k = floor(@time % 1); "
        "for i in [0, 1, 2, 7, 8, 99, 100, 101] do { print(a[i + k]); }"
    )
    program = planned(source, Options(pack=True))
    assert program.storage is not None and program.storage.packed
    text = generate(program).text
    lines = text.splitlines()
    # 2⁰ + 2¹ + 2⁷, and bit 47 of word 1: no read-modify-write.
    assert any("131" in x.split() for x in lines)
    assert any(str(1 << 47) in x.split() for x in lines)
    # Reads mask with 1 and truncate with 0; a bit set or cleared would not.
    assert not any(
        x.startswith(("op and", "op or")) and x.split()[-1] not in ("0", "1")
        for x in lines
    )
    assert "".join(emulated(program, text).printed) == "11010010"


@pytest.mark.parametrize(
    "between",
    [
        "print(a[floor(@time % 2)]);",
        "touch(&mut a);",
        "a[floor(@time % 2)] = true;",
    ],
)
def test_a_packed_word_is_not_joined_across_an_access(between: str) -> None:
    # The read, call or store between sees or changes the word, so the
    # stores on either side of it are separate runs.
    source = (
        "let mut a = [false; 60]; a[0] = true; "
        + between
        + " a[1] = true; for i in 0..3 do { print(a[i]); } "
        "func touch(x: &mut Array<bool, 60>) { x[floor(@time % 2) + 1] = false; "
        "print(x[0]); }"
    )
    program = planned(source, Options(pack=True))
    assert program.storage is not None and program.storage.packed
    text = generate(program).text
    expected = run(lower_source(source), mlog_print=True).printed
    assert emulated(program, text).printed == expected


def test_a_packed_index_out_of_range_stops() -> None:
    source = (
        "let mut a = [false; 600]; let i = floor(@time % 7) + 599; a[i] = true; "
        "print(a[floor(@time % 5)]);"
    )
    program = planned(source)
    assert program.storage is not None and program.storage.packed
    text = generate(program).text
    assert emulated(program, text).ending == "stop"


def test_arrays_copied_whole_or_not_bool_are_not_packed() -> None:
    # 900 elements: past the table fallback too (STORAGE.md §5.7).
    with pytest.raises(StorageError, match="only bool arrays are packed"):
        planned(
            "let mut a = [0; 900]; a[floor(@time % 7)] = 1; print(a[floor(@time % 5)]);"
        )


@pytest.mark.parametrize(
    ("source", "guarded"),
    [
        # Numbers that can't be null: any build's memory keeps them.
        (
            "let mut a = [0; 9]; a[floor(@time % 7)] = 1; print(a[floor(@time % 5)]);",
            False,
        ),
        # Strings: only build 160's memory keeps them.
        (
            'let mut a = ["x"; 9]; a[floor(@time % 7)] = "y"; print(a[floor(@time % 5)]);',
            True,
        ),
        # A number that may be null (1 / 0 is null).
        (
            (
                "let mut a = [0; 9]; a[floor(@time % 7)] = 1 / floor(@time % 1); "
                "print(a[floor(@time % 5)]);"
            ),
            True,
        ),
    ],
)
def test_the_build_guard_comes_with_object_memory(source: str, guarded: bool) -> None:
    program = planned(source, Options(memory=("cell1",)))
    text = generate(program).text
    assert ("@blockCount" in text) == guarded
    assert emulated(program, text).printed == reference(program).printed


def test_a_bank_read_before_its_check_does_no_harm() -> None:
    # The bank of a[k] doesn't change in the loop, so it is found before
    # the loop, ahead of the bounds check that stops the program.
    source = (
        "let mut a = [0; 700]; let k = floor(@time % 7) + 5000; "
        "for j in 0..3 do { a[k] = j; } print(a[floor(@time % 5)]);"
    )
    program = planned(source, Options(memory=("bank1", "bank2")))
    assert reference(program).ending == "stop"
    text = generate(program).text
    assert emulated(program, text).ending == "stop"


def test_a_head_table_doesnt_cost_a_memory_array_its_base() -> None:
    from mist.ir.nodes import Memory

    # 2,000 numbers fill four banks; the small array would share bank5
    # with the table at its head, off base 0, so the table goes in bank4.
    source = (
        "let mut a = [0; 2000]; let mut b = [0; 50]; "
        "for k in 0..9 do { a[(k * 211) % 2000] += k; b[(k * 7) % 50] += a[k]; } "
        "print(a[floor(@time % 7)] + b[floor(@time % 5)]);"
    )
    program = planned(source, Options(memory=tuple(f"bank{k}" for k in range(1, 6))))
    assert program.storage is not None
    (span,) = program.storage.spans
    assert span.table_base != 0
    layouts = [a.layout for a in arrays(program.main.blocks) if a.hint == "b"]
    assert layouts and all(isinstance(x, Memory) and x.base == 0 for x in layouts)
    text = generate(program).text
    assert emulated(program, text).printed == reference(program).printed


@pytest.mark.parametrize("index", ["-0.5", "2.5", "0.75", "52.5", "53"])
def test_a_packed_index_is_truncated(index: str) -> None:
    # Below 0, the index can't skip ``or i 0``: idiv would give word -1.
    source = (
        "let mut a = [false; 120]; a[2] = true; a[53] = true; "
        f"let i = {index} + floor(@time % 1); a[i + 0] = a[i]; "
        f"print(a[i]); print(a[0]); print(a[2]); print(a[52]); print(a[53]);"
    )
    program = planned(source, Options(pack=True))
    assert program.storage is not None and program.storage.packed
    text = generate(program).text
    assert emulated(program, text).printed == reference(program).printed


def test_a_packed_bool_read_in_a_branch_tests_its_bit_with_a_mask() -> None:
    # A constant-index read of a packed bool in a branch: `and` with the
    # bit's mask and a jump against 0, with no `shr` (OPTIMIZE.md O9).
    source = (
        "let mut a = [false; 120]; a[floor(@time % 1) + 37] = true; "
        'if a[37] then { print("set"); } else { print("clear"); } '
        'if not a[5] then { print(" five clear"); }'
    )
    program = planned(source, Options(pack=True))
    assert program.storage is not None and program.storage.packed
    text = generate(program).text
    assert "op shr" not in text
    assert re.search(
        r"op and (\S+) \S+ 137438953472\njump \d+ (equal|notEqual) \1 0", text
    )
    assert re.search(r"op and (\S+) \S+ 32\njump \d+ (equal|notEqual) \1 0", text)
    assert "".join(emulated(program, text).printed) == "set five clear"


def test_cells_only_prefer_keyed_to_spanned_unless_size_comes_first() -> None:
    from mist.ir.nodes import Keyed

    source = (
        "let mut a = [0; 100]; for k in 0..50 do { a[(k * 7) % 100] += k; } "
        "print(a[floor(@time % 5)]);"
    )
    cells = ("cell1", "cell2")
    fast = planned(source, Options(memory=cells))
    assert fast.storage is not None and not fast.storage.spans
    assert any(isinstance(a.layout, Keyed) for a in arrays(fast.main.blocks))
    small = planned(source, Options(memory=cells, prefer_size=True))
    assert small.storage is not None and small.storage.spans


# Strip-mining loops over spanned and packed arrays (STORAGE.md §5.6).

# Spanned, which the cost model wouldn't pick for 200 numbers in cells.
CELLS5 = Options(memory=("cell1", "cell2", "cell3", "cell4", "cell5"), prefer="spanned")
T7 = "floor(@time % 7)"

STRIPPED = {
    "whole": "let mut a = [1; 200]; let mut s = 0; "
    "for i in 0..200 do { a[i] = a[i] * 2 + i; s += a[i]; } print(s);",
    # Starts mid-block and stops mid-block.
    "unaligned": "let mut a = [1; 200]; let mut s = 0; "
    "for i in 40..170 do { a[i] += i; } for i in 0..200 do { s += a[i]; } print(s);",
    # Shorter than one block, inside one block or across a boundary.
    "short": "let mut a = [1; 200]; let mut s = 0; for i in 60..70 do { a[i] = i; } "
    "for i in 0..200 do { s += a[i]; } print(s);",
    # Runs zero times.
    "empty": "let mut a = [1; 200]; let n = " + T7 + "; let mut s = 0; "
    "for i in 150..n do { a[i] = 5; } for i in 0..200 do { s += a[i]; } print(s);",
    # A bound known only at run time, and the counter used after the loop.
    "bound": "let mut a = [1; 200]; let n = 100 + " + T7 + " * 10; let mut s = 0; "
    "let mut i = 0; while i < n do { s += a[i]; i += 1; } print(s); print(i);",
    # Nested, the inner loop split, the outer one carrying a sum.
    "nested": "let mut a = [0; 200]; let mut s = 0; for r in 0..3 do { "
    "for i in 0..200 do { a[i] = a[i] + r + i; } s += a[199 - r]; } print(s);",
    # Left alone: an early exit; a counter that can be negative; step 2.
    "break": "let mut a = [1; 200]; let mut s = 0; for i in 0..200 do { "
    "if i == 100 + " + T7 + " then { break; } s += a[i]; } print(s);",
    "negative": "let mut a = [1; 200]; let mut s = 0; let mut i = " + T7 + " - 3; "
    "while i < 200 do { s += a[i]; i += 1; } print(s);",
    "step": "let mut a = [1; 200]; let mut s = 0; let mut i = 0; "
    "while i < 200 do { s += a[i] + i; i += 2; } print(s);",
    # Packed: chunks of 53.
    "packed": "let mut a = [false; 600]; let mut c = 0; "
    "for i in 0..600 do { a[i] = i % 3 == 0; } "
    "for i in 7..590 do { if a[i] then { c += i; } } print(c);",
    # Two edges into the loop: an `if` with no `else` falls into it, each
    # edge with its own sum.
    "two entries": "let mut a = [1; 200]; let mut s = 0; let c = " + T7 + "; "
    "if c < 3 then { s = 1000; a[5] = 7; } "
    "for i in 0..200 do { s += a[i]; } print(s);",
    "two entries packed": "let mut a = [false; 600]; let c = " + T7 + "; "
    "let mut n = 0; if c < 9 then { a[100] = true; n = 1; } "
    "for i in 0..600 do { if a[i] then { n += i; } } print(n);",
}


@pytest.mark.parametrize("name", list(STRIPPED))
def test_strip_mining_keeps_behavior(name: str) -> None:
    from mist.ir.interp import run

    source = STRIPPED[name]
    options = Options(pack=True) if "packed" in name else CELLS5
    expected = run(lower_source(source), mlog_print=True).printed
    for strip in (True, False):
        program = planned(source, replace(options, strip_mine=strip))
        text = generate(program).text
        assert emulated(program, text).printed == expected, strip
        assert reference(program).printed == expected, strip


@pytest.mark.parametrize(
    ("name", "split"),
    [("whole", True), ("nested", True), ("packed", True), ("short", True)]
    + [("two entries", True), ("two entries packed", True)]
    + [("break", False), ("negative", False), ("step", False)],
)
def test_strip_mining_splits_only_counted_loops(name: str, split: bool) -> None:
    from mist.ir.nodes import Bank

    source = STRIPPED[name]
    options = Options(pack=True) if "packed" in name else CELLS5
    program = planned(source, options)
    plain = planned(source, replace(options, strip_mine=False))

    def blocks(p: Program) -> int:
        return len(p.main.blocks)

    assert (blocks(program) > blocks(plain)) == split
    if split and "packed" not in name:
        # No bank read is left inside the innermost loops.
        from mist.opt.dom import Dominators, loops

        inner = loops(Dominators(program.main))[0]
        assert not any(isinstance(x, Bank) for b in inner.blocks for x in b.instrs)


@pytest.mark.parametrize(
    "options", [Options(pack=True), Options(pack=True, memory=("bank1",))]
)
def test_strip_mining_hoists_the_word_load(options: Options) -> None:
    # After the split, the word's ``load`` through a key or an address leaves
    # the inner loop (STORAGE.md §5.6, OPTIMIZE.md O7). The print before the
    # loop gives it a single entry edge.
    from mist.ir.nodes import Load, Store
    from mist.opt.dom import Dominators, loops

    source = (
        "let mut a = [false; 600]; for i in 0..600 do { a[i] = i % 7 != 3; } "
        'print("odd one out:"); '
        'for i in 2..600 do { if not a[i] then { print(i); print(" "); } }'
    )
    program = planned(source, options)
    plain = planned(source, replace(options, strip_mine=False))
    assert len(program.main.blocks) > len(plain.main.blocks)
    reading = [
        loop
        for loop in loops(Dominators(program.main))
        if not any(isinstance(x, Store) for b in loop.blocks for x in b.instrs)
    ]
    assert reading
    innermost = min(reading, key=lambda loop: len(loop.blocks))
    assert not any(isinstance(x, Load) for b in innermost.blocks for x in b.instrs)
    text = generate(program).text
    expected = "odd one out:" + "".join(f"{i} " for i in range(2, 600) if i % 7 == 3)
    assert "".join(emulated(program, text).printed) == expected
    assert "".join(reference(program).printed) == expected


def test_a_hoisted_load_past_a_block_is_never_used() -> None:
    # The loop runs zero times, and its unproven index is past the block: the
    # load moves to the preheader, the check stays in the loop (OPTIMIZE.md
    # O7), and the value read is never used.
    from mist.ir.nodes import Load
    from mist.opt.dom import Dominators, loops

    source = (
        "let mut a = [3; 40]; a[floor(@time % 3)] = 5; "
        "let k = floor(@time % 7) + 1000; let n = floor(@time % 1); "
        "let mut s = 0; let mut i = 0; while i < n do { s += a[k]; i += 1; } "
        "print(s); print(a[k - 1000]);"
    )
    program = planned(source, Options(memory=("cell1",)))
    (loop,) = loops(Dominators(program.main))
    assert not any(isinstance(x, Load) for b in loop.blocks for x in b.instrs)
    text = generate(program).text
    assert emulated(program, text).printed == ["0", "5"]
    assert reference(program).printed == ["0", "5"]


# Experimental tables (STORAGE.md §5.7): arrays past a content category, with
# no memory, in processor variables found through a @counter table.
TABLED = {
    "large": "let mut a = [0; 400]; "
    "for k in 0..600 do { a[(k * 37) % 400] += k; } "
    "let mut s = 0; for i in 0..400 do { s += a[i] * (i % 7); } print(s);",
    # Across a hybrid's keyed prefix and table, both ways.
    "boundary": "let mut a = [1; 300]; "
    "for i in 250..280 do { a[i] = i; a[299 - i] = a[i] + 1; } "
    "let mut s = 0; for i in 0..300 do { s += a[i]; } print(s); print(a[261]);",
    # A fraction truncates; -0.5 is element 0.
    "fraction": "let mut a = [0; 300]; for i in 0..300 do { a[i] = i * 2; } "
    "let z = floor(@time % 1); "
    "print(a[z + 263.5]); print(a[z - 0.5]); print(a[z + 2.75]); "
    "print(a[z + 261.9]); print(a[z + 1.5]);",
    "out of range": "let mut a = [0; 300]; for i in 0..300 do { a[i] = i; } "
    "print(a[5]); print(a[@time % 1 + 300]); print(1);",
    "negative": "let mut a = [0; 300]; print(a[@time % 1 - 1]); print(1);",
    # A grid, indexed by hand.
    "grid": "let mut g = [0; 600]; "
    "for y in 0..20 do { for x in 0..30 do { g[y * 30 + x] = x * y; } } "
    "let r = floor(@time % 20); print(g[r * 30 + 17]); print(g[599]);",
    # A whole-array copy, element by element.
    "copy": "let mut a = [0; 300]; for i in 0..300 do { a[i] = i; } "
    "let mut b = a; b[floor(@time % 300)] = 0 - 1; "
    "let mut s = 0; for i in 0..300 do { s += b[i]; } print(s); print(b[299]);",
    "fill": "let mut a = [7; 700]; a[floor(@time % 700)] = 1; "
    "let mut s = 0; for i in 0..700 do { s += a[i]; } print(s);",
    "two arrays": "let mut a = [0; 300]; let mut b = [0; 280]; "
    "for i in 0..280 do { a[i] = i; b[279 - i] = a[i] * 2; } "
    "print(a[floor(@time % 280)] + b[floor(@time % 3)]); print(b[0]);",
}


@pytest.mark.parametrize("kind", ["full", "hybrid"])
@pytest.mark.parametrize("name", list(TABLED))
def test_tables_keep_behavior(name: str, kind: str) -> None:
    from mist.ir.interp import run

    source = TABLED[name]
    expected = run(lower_source(source), mlog_print=True)
    program = planned(source, Options(tables=kind))
    output = generate(program)
    assert output.lines <= LIMIT
    got = emulated(program, output.text)
    assert same(got, reference(program))
    assert got.printed == expected.printed


def _layouts(program: Program) -> dict[str, object]:
    return {
        a.hint: a.layout
        for f in [program.main, *program.functions.values()]
        for a in arrays(f.blocks)
    }


# The default fallback (STORAGE.md §5.7): a hybrid table only for an array
# nothing else holds, not bool, of 263 to 800 elements.
FALLBACK = {
    "number": "let mut a = [0; N]; for i in 0..N do { a[i] = i * 3; } "
    "print(a[floor(@time % N)] + a[N - 1]);",
    "string": 'let mut a = [""; N]; for i in 0..N do { a[i] = "x"; } '
    'a[N - 2] = "y"; print(a[floor(@time % N)]); print(a[N - 2]);',
}


@pytest.mark.parametrize("kind", list(FALLBACK))
@pytest.mark.parametrize("n", [263, 500, 800])
def test_a_hybrid_table_is_the_fallback(kind: str, n: int) -> None:
    from mist.ir.nodes import Table

    source = FALLBACK[kind].replace("N", str(n))
    program = planned(source)
    a = _layouts(program)["a"]
    assert isinstance(a, Table)
    assert a.keyed is not None and a.prefix == 262
    output = generate(program)
    assert output.lines <= LIMIT
    assert "@blockCount" in output.text  # select needs build 160 (G9)
    got = emulated(program, output.text)
    assert got.printed == run(lower_source(source), mlog_print=True).printed


@pytest.mark.parametrize(
    ("source", "layout"),
    [
        # Keyed up to a category's size.
        (FALLBACK["number"].replace("N", "262"), "Keyed"),
        # Memory when there is room.
        (FALLBACK["number"].replace("N", "500"), "Memory"),
        # bool arrays are packed, not tabled.
        (
            (
                "let mut a = [false; 500]; a[floor(@time % 500)] = true; "
                "print(a[floor(@time % 7)]);"
            ),
            "Packed",
        ),
        # Constant indices stay scalar however large.
        ("let mut a = [0; 600]; a[5] = 1; print(a[5] + a[599]);", "Scalar"),
    ],
)
def test_the_fallback_leaves_other_layouts_alone(source: str, layout: str) -> None:
    memory = ("bank1",) if layout == "Memory" else ()
    program = planned(source, Options(memory=memory))
    got = _layouts(program)
    if layout == "Packed":
        assert program.storage is not None and program.storage.packed
    elif layout == "Scalar":
        # Scalar, or folded away altogether: never a table.
        assert all(type(x).__name__ == "Scalar" for x in got.values())
    else:
        assert type(got["a"]).__name__ == layout


@pytest.mark.parametrize("options", CONFIGS[:7])
@pytest.mark.parametrize("source", PROGRAMS + VALID)
def test_programs_that_compiled_keep_their_layouts(
    source: str, options: Options
) -> None:
    # No corpus program needs the fallback, so none gets a table.
    from mist.ir.nodes import Table

    program = planned(source, options)
    assert not any(isinstance(x, Table) for x in _layouts(program).values())


@pytest.mark.parametrize(
    ("source", "message"),
    [
        (FALLBACK["number"].replace("N", "801"), "past 800 lines"),
        (FALLBACK["string"].replace("N", "2000"), "past 800 lines"),
    ],
)
def test_arrays_past_the_fallback_still_fail(source: str, message: str) -> None:
    with pytest.raises(StorageError, match=message):
        planned(source)


def test_no_fallback_without_build_160() -> None:
    with pytest.raises(StorageError, match="needs build 160"):
        planned(
            FALLBACK["number"].replace("N", "400"),
            Options(memory_keeps_object=False),
        )


def test_tables_flag_still_decides() -> None:
    from mist.ir.nodes import Table

    source = FALLBACK["number"].replace("N", "400")
    full = _layouts(planned(source, Options(tables="full")))["a"]
    assert isinstance(full, Table) and full.prefix == 0
    # With --tables, a table is a candidate even where keyed storage fits.
    small = FALLBACK["number"].replace("N", "200")
    forced = _layouts(planned(small, Options(tables="full", prefer="table")))["a"]
    assert isinstance(forced, Table)
    assert type(_layouts(planned(small))["a"]).__name__ == "Keyed"


@pytest.mark.parametrize(("kind", "keyed"), [("full", None), ("hybrid", "block")])
def test_tables_take_only_what_nothing_else_holds(kind: str, keyed: str | None) -> None:
    from mist.ir.nodes import Keyed, Table

    # The small array stays keyed; the hybrid keys what is left free.
    program = planned(
        "let mut a = [0; 400]; let mut b = [0; 20]; "
        "a[floor(@time % 400)] = 1; b[floor(@time % 20)] = 2; "
        "print(a[floor(@time % 3)] + b[floor(@time % 5)]);",
        Options(tables=kind),
    )
    layouts = {a.hint: a.layout for a in arrays(program.main.blocks)}
    a, b = layouts["a"], layouts["b"]
    assert isinstance(b, Keyed)
    assert isinstance(a, Table)
    if keyed is None:
        assert a.keyed is None and a.prefix == 0
    else:
        assert a.keyed is not None and a.keyed != b.category
        assert a.prefix > 0 and a.prefix % 2 == 0


def test_cleanup_settles_when_a_jump_cannot_take_a_copied_value(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    # ``first`` is null on the way into the loop, which a jump can't hold:
    # the comparison with ``@unit`` stays as it is, and that is no change.
    source = """
    let mut first: Unit = null;
    let mut count = 0;
    let mut more = true;
    while more and count < 24 do {
        ubind @poly as u {
            if u == first then {
                more = false;
            } else {
                if count == 0 then { first = u; }
                count += 1;
                u.move(count, 0);
            }
        } else {
            more = false;
        }
    }
    print(count);
    """
    passes = 0
    first_rewrite = post._constant_ops

    def counted(view: post._View) -> bool:
        nonlocal passes
        passes += 1
        assert passes < 5_000, "cleanup repeats without changing anything"
        return first_rewrite(view)

    monkeypatch.setattr(post, "_constant_ops", counted)
    program = planned(source)
    same(reference(program), emulated(program, generate(program).text))


@pytest.mark.parametrize("old", [False, True], ids=["strings", "adds"])
@pytest.mark.parametrize("name", ["a", "b"])
@pytest.mark.parametrize(
    ("offset", "want"),
    [
        ("- 2", None),
        ("- 1.5", "0"),
        ("+ 2.5", "3"),
        ("+ 128", "129"),
        ("+ 128.9", "129"),
        ("+ 129", None),
    ],
)
def test_arrays_sharing_a_category_keep_their_bounds(
    offset: str, want: str | None, name: str, old: bool
) -> None:
    # `a` and `b` are parts of `block` (STORAGE.md §5.3): an index past one
    # must stop, not reach the other. @links is 1.
    other = "b" if name == "a" else "a"
    program = planned(
        "let mut a = [0; 130]; let mut b = [0; 130]; "
        "for i in 0..130 do { a[i] = i; b[i] = i + 1000; } "
        f'let x = @links {offset}; print({name}[x]); print(" "); print({other}[x]);',
        Options(memory_keeps_object=not old),
    )
    bases = [
        a.layout.base
        for a in arrays(program.main.blocks)
        if isinstance(a.layout, Keyed)
    ]
    assert sorted(set(bases)) == [0, 130]
    out = emulated(program, generate(program).text)
    if want is None:
        assert (out.ending, out.printed) == ("stop", [])
    else:
        values = {"a": want, "b": str(int(want) + 1000)}
        shown = f"{values[name]} {values[other]}"
        assert (out.ending, "".join(map(str, out.printed))) == ("end", shown)
