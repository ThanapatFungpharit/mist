"""``unsafe`` blocks (SEMANTICS.md S20). What each program prints is written
out, as the interpreter and the compiler share their lowering."""

import re

import pytest
from test_checker import errors
from test_codegen import generate, planned

from mist.codegen.emulate import Emulator
from mist.compiler import compile_program
from mist.ir import lower_source
from mist.ir.interp import Outcome
from mist.ir.nodes import Elem, Value
from mist.ir.printer import print_program
from mist.syntax import parse
from mist.syntax.ast import ExprStmt
from mist.syntax.printer import sexpr
from mist.syntax.tokens import MistSyntaxError

CHECK = re.compile(r"jump \d+ (lessThanEq \S+ -1|greaterThanEq \S+ \d+)$")


def text_of(source: str) -> str:
    return generate(planned(source)).text


def checks(source: str) -> list[str]:
    """The sides of bounds checks ``source`` runs, in order."""
    lines = text_of(source).splitlines()
    found = [x.split() for x in lines if CHECK.match(x)]
    return [x[2] for x in found if lines[int(x[1])] == "stop"]


def behaves(source: str, time: float = 1.0) -> Outcome:
    """The run of the compiled program with ``@time`` as given."""
    program, output = compile_program(source)
    assert program.storage is not None
    return Emulator(
        output.text,
        content=program.storage.content,
        builtins={"time": time},
        keeps_object=program.storage.keeps_object,
        restarts_at_zero=output.restarts_at_zero,
    ).run()


def printed(source: str, time: float = 1.0) -> str:
    out = behaves(source, time)
    assert out.ending == "end"
    return "".join(out.printed)


# unsafe blocks (GRAMMAR.md D18, SEMANTICS.md S20).

UNKNOWN = "let mut a = [10, 20, 30]; let i = @time; "


def test_an_unsafe_block_checks_no_index() -> None:
    assert checks(UNKNOWN + "a[i] = 7; print(a[0]);") != []
    source = UNKNOWN + "unsafe { a[i] = 7; } print(a[0]); print(a[1]);"
    assert checks(source) == []
    assert printed(source) == "107"


def test_an_unsafe_block_has_a_value() -> None:
    assert printed(UNKNOWN + "let x = unsafe { a[i] }; print(x + 1);") == "21"
    assert printed(UNKNOWN + "print(1 + unsafe { let j = i + 1; a[j] });") == "31"


def test_blocks_inside_an_unsafe_block_are_unsafe() -> None:
    source = UNKNOWN + (
        "let mut s = 0; unsafe { while s < 40 do { if s >= 0 then "
        "{ s += a[i]; } } } print(s);"
    )
    assert checks(source) == []
    assert printed(source) == "40"


def test_checks_outside_an_unsafe_block_stay() -> None:
    # Before it, after it, and in a function it calls.
    after = UNKNOWN + "unsafe { a[i] = 1; } a[i] += 2; print(a[1]);"
    assert len(checks(after)) >= 1
    assert printed(after) == "3"
    assert behaves(after, 3).ending == "stop"
    called = (
        "func at(a: &Array<number, 3>, i: number) -> number { a[i] } "
        + UNKNOWN
        + "a[i % 3] = 5; print(unsafe { at(&a, i) });"
    )
    assert printed(called) == "5"
    assert behaves(called, 5).ending == "stop"


def test_an_unsafe_access_is_not_a_proof() -> None:
    # GVN may not let the unsafe element stand for the checked one.
    source = UNKNOWN + "let x = unsafe { a[i] }; let y = a[i]; print(x + y);"
    assert len(checks(source)) == 2
    assert behaves(source, 4).ending == "stop"
    assert printed(source) == "40"


def test_an_unsafe_block_still_checks_everything_else() -> None:
    assert errors("let a = [1, 2]; print(unsafe { a[2] });") == [
        "index 2 is out of range for Array<number, 2> (valid: 0 to 1)"
    ]
    assert errors("let x = unsafe { 1 }; unsafe { x = 2; }") != []
    assert errors('let mut x = 1; unsafe { x = "a"; }') != []


def test_unsafe_is_a_keyword_before_a_block_only() -> None:
    for source in ("let unsafe = 1;", "unsafe print(1);", "unsafe func f() { }"):
        with pytest.raises(MistSyntaxError):
            parse(source)
    statement = parse("unsafe { print(1); }").body[0]
    assert isinstance(statement, ExprStmt)
    assert sexpr(statement.expr).startswith("(unsafe")


def test_the_ir_marks_unsafe_elements() -> None:
    program = lower_source(UNKNOWN + "print(unsafe { a[i] }); print(a[i]);")
    marks = [
        i.unsafe
        for b in program.main.blocks
        for i in b.instrs
        if isinstance(i, Elem) and isinstance(i.indices[0], Value)
    ]
    assert marks == [True, False]
    assert print_program(program).count(" unsafe") == 1


def test_an_unsafe_sub_array_is_copied_without_checks() -> None:
    source = (
        "func last(r: &Array<number, 2>) -> number {{ r[1] }} "
        "let mut m = [[1, 2], [3, 4]]; let i = @time; m[@links % 2][0] = 9; {}"
    )
    assert printed(source.format("print(unsafe { last(&m[i]) });")) == "4"
    assert behaves(source.format("print(last(&m[i]));"), 2).ending == "stop"
