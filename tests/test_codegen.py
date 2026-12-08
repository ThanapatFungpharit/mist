"""Code generation (CODEGEN.md)."""

import re

import pytest
from test_behavior import PROGRAMS
from test_ir import VALID
from test_storage import CONFIGS

from mist.calls import plan_calls, prepare_calls
from mist.codegen import LIMIT, CodegenError, emulate, generate
from mist.codegen.emit import _Emitter
from mist.instructions.operands import Var
from mist.ir import lower_source
from mist.ir.interp import run
from mist.ir.nodes import Mindustry, Program, Symbol
from mist.opt import optimize
from mist.semantics.types import NUMBER
from mist.storage import Options, select_storage
from mist.storage.names import name_values

STACK = (Options(memory=("cell1",), memory_keeps_null=True), "bank1")
SETUPS = [(o, None) for o in CONFIGS] + [STACK]


def planned(source: str, options: Options | None = None, stack=None) -> Program:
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


def restarts(program: Program) -> bool:
    """Whether a jump to line 0 starts a new run in ``program``'s MLOG."""
    return generate(program, check_limit=False).restarts_at_zero


def emulated(program: Program, text: str, runs: int = 1, block: str | None = None):
    assert program.storage is not None
    return emulate(
        text,
        runs=runs,
        content=program.storage.content,
        builtins=builtins(program),
        keeps_null=program.storage.keeps_null,
        restarts_at_zero=restarts(program),
        block=block,
    )


def reference(program: Program, block: str | None = None):
    names = name_values(program).values
    return run(program, names=names, static=True, mlog_print=True, block=block)


def same(got, ref) -> bool:
    if ref.ending != "timeout":
        return got == ref
    n = min(len(got.printed), len(ref.printed))
    return got.printed[:n] == ref.printed[:n]


@pytest.mark.parametrize("setup", range(len(SETUPS)))
@pytest.mark.parametrize("source", PROGRAMS + VALID)
def test_generated_mlog_behaves_as_the_planned_program(source, setup):
    options, stack = SETUPS[setup]
    program = planned(source, options, stack)
    output = generate(program)
    assert output.lines <= LIMIT
    assert same(emulated(program, output.text), reference(program))


@pytest.mark.parametrize("setup", [0, len(SETUPS) - 1])
@pytest.mark.parametrize("source", PROGRAMS + VALID)
def test_the_second_run_prints_the_same(source, setup):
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
def test_every_jump_is_a_line_number(source):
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


def test_fib_with_a_memory_stack():
    program = planned(FIB, *STACK)
    text = generate(program).text
    assert "write _ret1 bank1 _sp" in text
    assert "set @counter _ret1" in text
    assert emulated(program, text).printed == ["55"]


def test_keyed_stack_overflow_stops():
    program = planned(
        "func depth(n: number) -> number { if n <= 0 then { 0 } else "
        "{ 1 + depth(n - 1) } } print(depth(3)); print(depth(300));"
    )
    text = generate(program).text
    assert "lookup block _t0 _sp" in text
    got = emulated(program, text)
    assert got.printed == ["3"]
    assert got.ending == "stop"


def test_a_final_end_is_left_out_and_jumps_to_it_restart():
    program = planned("let x = @tick; if x > 5 then { print(1); } else { print(2); }")
    output = generate(program)
    lines = output.text.splitlines()
    assert lines[-1] != "end"
    assert output.restarts_at_zero
    assert any(x.startswith("jump 0 ") for x in lines)
    # @tick stands in as 1: the else branch, then a jump to line 0.
    assert emulated(program, output.text, runs=3).printed == ["2"] * 3


def test_a_loop_at_line_0_keeps_the_final_end():
    # The loop jumps back to line 0, so a jump there can't also mean
    # "start over": the end stays.
    program = planned("repeat { print(@tick); } until @time > 5;")
    output = generate(program)
    lines = output.text.splitlines()
    assert lines[-2].startswith("jump 0 ")
    assert lines[-1] == "end"
    assert not output.restarts_at_zero


def test_uncalled_functions_emit_nothing():
    body = " ".join(f"print(x + {k});" for k in range(10))
    program = planned(
        f"func big(x: number) {{ {body} }} func unused() {{ big(1); big(2); big(3); }} "
        "print(1);"
    )
    assert "big" in program.functions
    output = generate(program)
    assert set(output.sizes) == {""}
    assert output.text == "print 1\n"  # past the last line, MLOG starts over


def test_tail_call_forwards_the_return_address():
    program = planned(
        "func even(n: number) -> bool { if n == 0 then { true } else { odd(n - 1) } } "
        "func odd(n: number) -> bool { if n == 0 then { false } else { even(n - 1) } } "
        "print(even(10)); print(even(7));"
    )
    text = generate(program).text
    assert re.search(r"set _ret\d _ret\d", text)
    assert "write" not in text
    assert emulated(program, text).printed == ["1", "0"]


def test_parallel_copy_breaks_cycles():
    em = _Emitter(planned("print(1);"), name_values(planned("print(1);")))
    a, b, c = Var("a"), Var("b"), Var("c")
    em.parallel_copy([(a, b), (b, a), (c, a)])
    text = [i.to_mlog() for i in em.out]  # type: ignore[union-attr]
    values = {"a": 1, "b": 2, "c": 3, "_t0": None}
    for line in text:
        _, d, s = line.split()
        values[d] = values[s]
    assert (values["a"], values["b"], values["c"]) == (2, 1, 1)


def test_bounds_check_jumps_to_one_stop():
    program = planned(
        "let i = @tick; let mut a = [1, 2, 3]; a[i] = 5; print(a[i + 1]);",
        Options(memory=("cell1",)),
    )
    text = generate(program).text
    lines = text.splitlines()
    assert lines[-1] == "stop"
    stops = [ln for ln in lines if ln.startswith(f"jump {len(lines) - 1} ")]
    assert len(stops) == 4
    assert emulated(program, text) == reference(program)


def test_declarations_come_first_or_after_the_program():
    source = (
        "let i = @tick; let mut a = [0; 22]; a[i] = 4; a[i + 20] = 5; "
        "print(a[i] + a[21]);"
    )
    program = planned(source, Options(prefer="keyed"))
    first = generate(program)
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
    program = planned(source, Options(prefer="keyed"))
    last = generate(program, declare_unreached=True)
    assert last.text.splitlines()[-1].startswith("draw triangle")
    assert not last.text.startswith("draw")
    assert emulated(program, last.text).printed == ["9"]


def test_large_constants_are_rejected():
    program = planned("let x = @tick; print(x * 100000000000000000000);")
    with pytest.raises(CodegenError, match="can't be written as an MLOG number"):
        generate(program)


def test_fractions_are_plain_decimals():
    text = generate(planned("let x = @tick; print(x * 0.0000001 + 2.5);")).text
    assert "0.0000001" in text
    assert "e-" not in text


def test_too_large_a_program_reports_functions_and_inlining():
    body = " ".join(f"print(x * {k} + @tick);" for k in range(300))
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
    loop = generate(planned("let t = @tick; for i in 0..4 do { print(i * t); }"))
    assert loop.executed[""] > 10 * loop.sizes[""] // 2
    report = generate(planned(FIB, *STACK)).report()
    assert "stack in memory block bank1, 512 slots" in report
    assert "memory block cell1" not in report  # fib has no arrays
    output = generate(program, check_limit=False)
    assert output.lines > LIMIT
    assert output.sizes["big"] > 100


# The command line.


def test_cli_compiles_a_file(tmp_path, capsys):
    from mist import main

    source = tmp_path / "fib.mist"
    source.write_text(FIB)
    out = tmp_path / "fib.mlog"
    assert (
        main([str(source), "--stack", "bank1", "--memory-keeps-null", "-o", str(out)])
        == 0
    )
    text = out.read_text()
    assert "write _ret1 bank1 _sp" in text
    assert emulate(text).printed == ["55"]


def test_cli_reports_errors(tmp_path, capsys):
    from mist import main

    source = tmp_path / "bad.mist"
    source.write_text("print(x);")
    assert main([str(source)]) == 1
    assert "unknown name 'x'" in capsys.readouterr().err
