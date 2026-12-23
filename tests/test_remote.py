"""Processor communication: exported variables, remote processors
(MINDUSTRY.md W6, W7), functions run on helper processors (CALLS.md C7) and
their placement under ``#[parallel(…)]`` (CALLS.md C8, GRAMMAR.md D17)."""

from pathlib import Path

import pytest
from test_checker import errors

from mist.calls.remote import (
    WAIT,
    Remote,
    call_remotely,
    movable,
    offloadable,
    schedule,
)
from mist.codegen import CodegenError, Output, emit, emulate
from mist.codegen.emulate import Emulator, run_linked
from mist.compiler import CompileOptions, compile_source
from mist.ir import lower_source
from mist.ir.interp import Outcome, run
from mist.ir.nodes import Call, Mindustry
from mist.opt import optimize
from mist.processors import IPT, Kind
from mist.storage.content import load
from mist.syntax.parser import parse
from mist.syntax.printer import sexpr
from mist.syntax.tokens import MistSyntaxError

CONTENT = dict(load("v8").categories)


def mlog(source: str) -> list[str]:
    return compile_source(source).text.splitlines()


def linked(output: Output) -> tuple[Outcome, Emulator]:
    """Run a program once with its helper processors, each at its kind's
    speed (CALLS.md C7, C8)."""
    main = Emulator(
        output.text,
        content=CONTENT,
        restarts_at_zero=output.restarts_at_zero,
        ipt=IPT[output.processor or Kind.LOGIC],
    )
    helpers = {
        h.name: Emulator(
            o.text, content=CONTENT, restarts_at_zero=o.restarts_at_zero, ipt=h.ipt
        )
        for h, o in output.helpers
    }
    return run_linked(main, helpers), main


def reference(source: str) -> str:
    return "".join(run(lower_source(source), mlog_print=True).printed)


# Syntax and checking (W6, W7).


def test_export_and_remote_parse() -> None:
    source = "export job: number; remote w = processor2 { job: number, done: bool, }"
    assert sexpr(parse(source)) == (
        "(export job number)\n(remote w processor2 (job number) (done bool))"
    )
    with pytest.raises(MistSyntaxError, match="isn't a linked block name"):
        parse("remote w = worker { x: number }")


def test_exported_variables_are_visible_in_functions() -> None:
    source = """
        export job: number;
        remote w = processor2 { job: number, done: bool, name: str }
        func f() -> number { job += 1; job + w.job }
        w.done = true;
        w.job += 2;
        w.name = "x";
        print(f());
    """
    assert errors(source) == []


def test_an_export_may_be_named_like_a_built_in_variable() -> None:
    # Only content names are keyed arrays' variables (MINDUSTRY.md W6).
    source = "export e: number; export time: number; e = 2; print(e + @e); print(time);"
    assert errors(source) == []


def test_shared_variables_take_scalars_and_safe_names() -> None:
    assert errors(
        """
        enum E { A }
        struct P { x: number }
        export a: Array<number, 2>;
        export e: E;
        export p: P;
        export _x: number;
        export x1: number;
        export copper: number;
        export ok: number;
        export ok: bool;
        remote w = processor2 { n: number, n: number }
        """
    ) == [
        (
            "an Array<number, 2> can't be shared between processors: it must be "
            "one MLOG variable"
        ),
        (
            "an E can't be shared between processors: a 'match' on a variant number "
            "another processor wrote could jump anywhere"
        ),
        "a P can't be shared between processors: it must be one MLOG variable",
        "exported variable '_x' starts with '_', as the compiler's own variables do",
        "exported variable 'x1' ends with a digit, as linked blocks' names do",
        (
            "exported variable 'copper' is named like '@copper', a name keyed arrays "
            "use for their elements"
        ),
        "'ok' is already declared",
        "variable 'n' is declared twice for remote processor 'w'",
    ]


def test_shared_variables_cannot_be_borrowed() -> None:
    assert errors(
        """
        export job: number;
        remote w = processor2 { a: number }
        func g(x: &mut number) {}
        func h(x: &number) {}
        g(&mut job);
        h(&w.a);
        print(w.b);
        let w = 3;
        print(w);
        """
    ) == [
        (
            "cannot borrow exported variable 'job': another processor may change it; "
            "copy it into a 'let' first"
        ),
        (
            "cannot borrow remote variable 'w.a': another processor may change it; "
            "copy it into a 'let' first"
        ),
        "remote processor 'w' declares no variable 'b'",
    ]


def test_a_link_has_no_variables() -> None:
    assert errors("link w = processor2; print(w.a);") == ["a Building has no fields"]


# Code generation.


def test_an_exported_variable_is_written_and_read_by_its_name() -> None:
    lines = mlog(
        """
        export job: number;
        export ready: bool;
        job += 1;
        let x = job;
        print(x);
        print(x + 1);
        print(ready);
        """
    )
    assert lines == [
        "op add job job 1",
        "set _v0 job",
        "print _v0",
        "op add _v0 _v0 1",
        "print _v0",
        "op notEqual _v0 ready 0",
        "print _v0",
    ]


def test_each_use_reads_an_exported_variable_again() -> None:
    # Another processor may write `job` between the two reads.
    lines = mlog("export job: number; print(job); print(job);")
    assert lines == ["print job", "print job"]


def test_exported_variables_keep_their_values_from_run_to_run() -> None:
    text = compile_source("export n: number; n += 1; print(n);").text
    assert emulate(text, runs=3).printed == ["1", "2", "3"]
    assert reference("export n: number; n += 1; print(n);") == "1"


def test_a_remote_variable_is_read_and_written_by_name() -> None:
    lines = mlog(
        """
        remote w = processor2 { input: number, busy: bool, name: str }
        w.input = 5;
        if not w.busy then { w.name = "hi"; }
        print(w.input);
        """
    )
    assert lines == [
        'write 5 processor2 "input"',
        'read _v0 processor2 "busy"',
        "jump 4 notEqual _v0 0",
        'write "hi" processor2 "name"',
        'read _v0 processor2 "input"',
        "print _v0",
    ]


def test_two_programs_talk_through_a_processors_variables() -> None:
    worker = compile_source(
        "export job: number; export done: number; done = job * 2;"
    ).text
    boss = compile_source(
        """
        remote w = processor2 { job: number, done: number }
        w.job = 21;
        repeat {} until w.done == 42;
        print(w.done);
        """
    ).text
    helper = Emulator(worker)
    got = run_linked(Emulator(boss), {"processor2": helper}, steps=10_000)
    assert (got.printed, got.ending) == (["42"], "end")


# Helper processors (C7).

MIXED = """
export seed: number;

enum Mode { Low, High }

func mix(x: number, k: number) -> number {
    let mut a = x;
    for i in 0..6 do {
        a = (a * 7 + k + i) % 101;
    }
    a
}

func label(high: bool) -> str {
    if high then { "high" } else { "low" }
}

func mode(x: number) -> Mode {
    if x > 50 then { Mode::High } else { Mode::Low }
}

func bump(v: &mut number, by: number) -> bool {
    *v = *v + by;
    *v > 10
}

func fact(n: number) -> number {
    if n <= 1 then { 1 } else { n * fact(n - 1) }
}

let s = seed;
let a = mix(s, 3);
print(a);
print(label(a > 40));
let m = match mode(a) {
    Mode::High => "H",
    Mode::Low => "L",
};
print(m);
let mut c = a;
let over = bump(&mut c, 7);
print(c);
print(over);
print(fact(s + 5));
print(mix(c, 1));
"""


LOGIC2 = "#[parallel(logic = 2)]\n"
LOGIC4 = "#[parallel(logic = 4)]\n"


def test_functions_move_to_helpers_when_the_program_does_not_fit(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(emit, "LIMIT", 100)
    with pytest.raises(CodegenError):
        compile_source(MIXED)
    output = compile_source(LOGIC4 + MIXED)
    assert output.lines <= 100
    assert output.helpers
    assert all(o.lines <= 100 for _, o in output.helpers)
    got, _ = linked(output)
    assert ("".join(got.printed), got.ending) == ("77highH84112018", "end")
    assert reference(MIXED) == "77highH84112018"


def test_every_kind_of_function_runs_on_a_helper(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """Strings, bools, enums, `&mut` and recursion all cross: with a limit
    that fits nothing but the protocol, every function moves."""
    monkeypatch.setattr(emit, "LIMIT", 100)
    source = MIXED.replace("print(mix(c, 1));", "") + "".join(
        f"print(label({x}));print(mode({y}) == Mode::High);"
        for x, y in (("s > 0", "s"), ("c > 0", "c + 60"))
    )
    output = compile_source(LOGIC4 + source)
    got, _ = linked(output)
    assert "".join(got.printed) == reference(source)


def chain(count: int, length: int = 30) -> str:
    """``count`` functions of ``length`` steps each, called in turn on
    ``seed``, read once: every argument is known at the start."""
    funcs = "".join(
        f"func f{k}(x: number) -> number {{ let mut a = x; "
        + "".join(f"a = (a * {3 + j} + {k}) % 1009; " for j in range(length))
        + "a }\n"
        for k in range(count)
    )
    calls = "".join(f"print(f{k}(s + {k})); " for k in range(count))
    return f"export seed: number;\n{funcs}let s = seed; {calls}"


def test_calls_to_different_helpers_run_at_once() -> None:
    """Placement is for speed (C8): the program fits, yet with three idle
    processors two of three long functions move, and all three run at
    once."""
    source = chain(3)
    single = compile_source(source)
    output = compile_source(LOGIC4 + source)
    assert len(output.helpers) == 2
    text = output.text.splitlines()
    starts = [n for n, x in enumerate(text) if x.startswith("write 1 ")]
    waits = [n for n, x in enumerate(text) if x.endswith('"mistcall"') and "read" in x]
    # Both helpers start before the program waits for either, and the
    # program runs the third function meanwhile.
    assert len(starts) == 2 and max(starts) < min(waits)
    got, main = linked(output)
    assert "".join(got.printed) == reference(source)
    alone = Emulator(single.text, ipt=IPT[Kind.LOGIC])
    run_linked(alone, {})
    assert main.ticks < alone.ticks / 2
    # The estimate ranks placements; it is close to the emulated ticks.
    assert output.ticks == pytest.approx(main.ticks, rel=0.1)


def test_a_short_function_stays_where_calling_it_costs_more() -> None:
    """A call costs its protocol and the wait loop's ticks; a function
    shorter than that runs faster in place."""
    source = (
        "export seed: number;\nfunc f(x: number) -> number { x * 3 + 1 }\n"
        "let s = seed; print(f(s)); print(f(s + 1));"
    )
    output = compile_source(LOGIC4 + source)
    assert output.helpers == ()
    assert output.text == compile_source(source).text


def test_one_processor_compiles_as_without_the_attribute() -> None:
    source = chain(2)
    for kind in ("micro", "logic", "hyper"):
        output = compile_source(f"#[parallel({kind} = 1)]\n{source}")
        assert output.text == compile_source(source).text
        assert output.helpers == ()


def test_a_faster_main_processor_keeps_the_work() -> None:
    """The program runs on the fastest kind given; micro helpers at 2
    instructions a tick only slow a hyper processor at 25 down."""
    output = compile_source("#[parallel(hyper = 1, micro = 2)]\n" + chain(3))
    assert output.processor is Kind.HYPER
    assert output.helpers == ()


def test_helpers_of_each_kind_are_timed_at_their_speed() -> None:
    """A hyper processor with logic helpers, a third as fast: of six long
    functions, it hands each helper one while it runs the other three."""
    source = chain(6, 45)
    output = compile_source("#[parallel(hyper = 1, logic = 3)]\n" + source)
    assert output.processor is Kind.HYPER
    assert [h.kind for h, _ in output.helpers] == [Kind.LOGIC] * 3
    got, main = linked(output)
    assert "".join(got.printed) == reference(source)
    single = Emulator(compile_source(source).text, ipt=IPT[Kind.HYPER])
    run_linked(single, {})
    assert main.ticks < single.ticks * 0.7


def test_helpers_are_named_after_the_programs_own_links() -> None:
    source = "link other = processor1;\n" + chain(3).replace(
        "let s = seed;", "let s = seed; other.write(1, 0);"
    )
    output = compile_source(LOGIC4 + source)
    names = [h.name for h, _ in output.helpers]
    assert names and "processor1" not in names
    assert names == sorted(names, key=lambda n: int(n.removeprefix("processor")))


STOPPING = (
    "export seed: number;\n"
    "func pick(i: number) -> number { let a = [3, 5, 7, 9]; let mut t = 1; "
    "for j in 0..40 do { t = (t * 7 + a[(t + j) % 4]) % 101; } t + a[i] }\n"
    "func work(x: number) -> number { let mut t = x; "
    "for j in 0..40 do { t = (t * 13 + j) % 1009; } t }\n"
)


@pytest.mark.parametrize(("index", "ending"), [("s + 9", "stop"), ("s + 2", "end")])
def test_a_helper_that_stops_stops_the_program(index: str, ending: str) -> None:
    """A function that may stop (an index it can't prove, DOCS §6.3) stops
    its helper, which says so in its call variable; the program, waiting,
    stops too instead of waiting forever. Meanwhile it ran `work`, which
    can't stop, so nothing it printed differs."""
    source = STOPPING + f"let s = seed; print(pick({index})); print(work(s));"
    output = compile_source(LOGIC2 + source)
    [(_, helper)] = output.helpers
    assert "set mistcall -1" in helper.text
    assert any(
        x.startswith("jump") and "lessThan" in x for x in output.text.split("\n")
    )
    got, _ = linked(output)
    want = run(lower_source(source), mlog_print=True)
    assert ("".join(got.printed), got.ending) == ("".join(want.printed), ending)


def test_what_prints_before_a_helper_stops_is_kept() -> None:
    """The helper may start first and stop while the program runs `work`;
    the program still prints `work`'s result before it stops, as it would
    on one processor."""
    source = STOPPING + "let s = seed; print(work(s)); print(pick(s + 9));"
    output = compile_source(LOGIC2 + source)
    got, _ = linked(output)
    want = run(lower_source(source), mlog_print=True)
    assert want.printed and want.ending == "stop"
    assert ("".join(got.printed), got.ending) == ("".join(want.printed), "stop")


def scheduled_main(source: str) -> list[str]:
    """The calls and operations of the main program, in order, after `f0`
    moves to a helper and the main program is scheduled before inlining."""
    program = lower_source(source)
    optimize(program)
    call_remotely(program, {"f0": Remote("processor1", 1)})
    schedule(program, movable(program))
    return [
        i.function if isinstance(i, Call) else i.name
        for b in program.main.blocks
        for i in b.instrs
        if isinstance(i, (Call, Mindustry))
    ]


def test_a_pure_call_passes_waits_and_prints_but_not_the_world() -> None:
    """Before inlining, a call to a function that can't stop moves past a
    wait and the prints of its result, which only fill the text buffer, but
    not past `print_flush`: if it ran forever, what was flushed would show."""
    source = chain(3).replace("let s = seed;", "link msg = message1; let s = seed;")
    order = scheduled_main(source)
    assert order.index("f1") < order.index(WAIT) and order.index("f2") < order.index(
        WAIT
    )
    flushed = source.replace(
        "print(f1(s + 1));", "msg.print_flush(); print(f1(s + 1));"
    )
    order = scheduled_main(flushed)
    flush = order.index("Building.print_flush")
    assert order.index(WAIT) < order.index("print") < flush
    assert order.index("f1") > flush and order.index("f2") > flush


def test_a_function_that_touches_the_world_stays() -> None:
    def candidates(source: str) -> list[str]:
        program = lower_source(source)
        optimize(program)
        return offloadable(program)

    assert candidates(
        """
        link msg = message1;
        func shown(x: number) -> number { print(x); x }
        func here(x: number) -> number { x + @thisx }
        func flushed(x: number) -> number { msg.print_flush(); x }
        func pure(x: number) -> number { x * 2 }
        func outer(x: number) -> number { shown(x) }
        func takes(a: Array<number, 2>) -> number { a[0] }
        inline func marked(x: number) -> number { x * 3 }
        let a = [1, 2];
        print(shown(1) + here(2) + flushed(3) + pure(4) + outer(5) + takes(a));
        print(marked(6));
        """
    ) == ["pure"]


def test_without_a_function_to_move_the_error_says_so(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(emit, "LIMIT", 3)
    source = """
        export n: number;
        func f(x: number) { print(x); print(x * 2); }
        let s = n;
        f(s); f(s + 1); f(s + 2);
    """
    with pytest.raises(CodegenError, match="no function could move"):
        compile_source(LOGIC2 + source)


def test_a_helper_cannot_be_a_memory_block() -> None:
    with pytest.raises(ValueError, match="can't also be a memory block"):
        compile_source(LOGIC2 + chain(2), CompileOptions(memory=("processor1",)))


# The attribute (GRAMMAR.md D17, CALLS.md C8).


def test_the_attribute_parses() -> None:
    assert sexpr(parse("#[parallel(micro = 1, hyper = 2)]\nprint(1);")) == (
        "(#parallel (micro 1) (hyper 2))\n(expr (call print 1))"
    )
    with pytest.raises(MistSyntaxError, match="must come at the top of the file"):
        parse("print(1);\n#[parallel(logic = 2)]")


@pytest.mark.parametrize(
    ("attribute", "message"),
    [
        (
            "#[serial(logic = 1)]",
            "unknown attribute 'serial'; the only one is 'parallel'",
        ),
        (
            "#[parallel(logic = 1)] #[parallel(logic = 1)]",
            "attribute 'parallel' is given twice",
        ),
        (
            "#[parallel(fast = 1)]",
            "'parallel' takes 'micro', 'logic' and 'hyper', not 'fast'",
        ),
        ("#[parallel(logic = 1, logic = 2)]", "'logic' is given twice"),
        (
            "#[parallel(logic = 1.5)]",
            "'logic' must be a whole number of processors, at most 32",
        ),
        (
            "#[parallel(logic = 33)]",
            "'logic' must be a whole number of processors, at most 32",
        ),
        ("#[parallel(logic = 0)]", "'parallel' needs at least one processor"),
    ],
)
def test_the_attribute_is_checked(attribute: str, message: str) -> None:
    assert errors(f"{attribute}\nprint(1);") == [message]


def test_cli_writes_each_helpers_program(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    from mist import main

    monkeypatch.setattr(emit, "LIMIT", 100)
    source = tmp_path / "mixed.mist"
    source.write_text(LOGIC4 + MIXED)
    out = tmp_path / "mixed.mlog"
    assert main([str(source), "-o", str(out)]) == 0
    written = sorted(p.name for p in tmp_path.glob("mixed.*.mlog"))
    assert written and all(p.split(".")[1].startswith("processor") for p in written)
    assert "processor" in out.read_text()
    with pytest.raises(SystemExit):
        main([str(source), "--processors", "processor2"])
