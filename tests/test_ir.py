"""The IR: lowering, printing and verification (IR.md)."""

import re
import textwrap
from collections.abc import Callable
from pathlib import Path

import pytest
import test_checker
import test_flow

from mist.ir import IRError, lower_source, print_function, print_program, verify
from mist.ir.nodes import (
    ELEM_REF,
    Block,
    Const,
    End,
    Function,
    Jump,
    Load,
    Program,
    Return,
    Store,
    Value,
)
from mist.semantics.types import NUMBER

ROOT = Path(__file__).resolve().parent.parent


def ir(source: str) -> str:
    program = lower_source(source)
    verify(program)
    return print_program(program)


def function(source: str, name: str = "main") -> str:
    program = lower_source(source)
    verify(program)
    f = program.main if name == "main" else program.functions[name]
    return print_function(f)


def golden(text: str) -> str:
    return textwrap.dedent(text).strip()


# Every program the checker accepts lowers to valid IR.


def _cases(test: Callable[..., None]) -> list[str]:
    """The sources a test is parametrized with."""
    marks: list[pytest.Mark] = vars(test)["pytestmark"]
    cases: list[str] = marks[0].args[1]
    return cases


VALID = [
    *_cases(test_checker.test_valid_programs),
    *_cases(test_flow.test_valid),
    *_cases(test_flow.test_moves_valid),
]


@pytest.mark.parametrize("source", VALID)
def test_valid_programs_lower(source: str) -> None:
    verify(lower_source(source))


def test_grammar_example_lowers() -> None:
    text = (ROOT / "docs" / "GRAMMAR.md").read_text()
    example = re.search(
        r"## 8\. A complete example\n\n```mist\n(.*?)```", text, re.DOTALL
    )
    assert example is not None
    verify(lower_source(example.group(1)))


# What lowering produces.


def test_straight_line_code() -> None:
    assert function("let x = 1 + 2; let y = x * x; print(y);") == golden("""
        func main() -> () effects {
        b0:
          x.0: number = add 1, 2
          y.1: number = mul x.0, x.0
          mindustry print(y.1) writes
          end
        }
    """)


def test_if_joins_with_block_parameters() -> None:
    assert function(
        "func f(c: bool) -> number { let mut x = 1; if c then { x = 2; } x }", "f"
    ) == golden("""
        func f(c.0: bool) -> (number) {
        b0:
          branch equal c.0, true ? b1 : b2
        b1:
          jump b3(2)
        b2:
          jump b3(1)
        b3(x.1: number):
          return x.1
        }
    """)


def test_if_value_and_short_circuit() -> None:
    assert function(
        "func f(a: bool, b: bool) -> number { if a and b then { 1 } else { 2 } }", "f"
    ) == golden("""
        func f(a.0: bool, b.1: bool) -> (number) {
        b0:
          branch equal a.0, true ? b1 : b3
        b1:
          branch equal b.1, true ? b2 : b3
        b2:
          jump b4(1)
        b3:
          jump b4(2)
        b4(v2: number):
          return v2
        }
    """)


def test_comparison_condition_is_the_branch() -> None:
    text = function("func f(x: number) { if not (x < 3) then { print(x); } }", "f")
    assert "branch lessThan x.0, 3 ? b1 : b2\nb1:\n  jump b3" in text
    assert "lessThan x.0, 3\n" not in text  # no separate `op`


def test_while_loop() -> None:
    assert function(
        "func f() -> number { let mut i = 0; while i < 10 do { i += 1; } i }", "f"
    ) == golden("""
        func f() -> (number) {
        b0:
          jump b1(0)
        b1(i.0: number):
          branch lessThan i.0, 10 ? b2 : b3
        b2:
          i.1: number = add i.0, 1
          jump b1(i.1)
        b3:
          return i.0
        }
    """)


def test_repeat_continue_goes_to_the_condition() -> None:
    text = function(
        "func f() { let mut t = 0; repeat { t += 1; if t == 2 then { continue; } "
        "print(t); } until t > 3; }",
        "f",
    )
    # Both the end of the body and `continue` reach the one condition block.
    assert text.count("branch greaterThan") == 1
    assert text.count("print(") == 1


def test_for_range_counter_has_a_seeded_range() -> None:
    text = function("for i in 0..4 do { print(i); }")
    assert "i.0: number int [0, 4]" in text
    assert "branch lessThan i.0, 4" in text


def test_for_bounds_evaluated_once() -> None:
    text = function(
        "func f(n: number) { let mut m = n; for i in 0..m do { m = 0; print(i); } }",
        "f",
    )
    assert "branch lessThan i.1, n.0" in text


def test_match_tests_each_arm_but_the_last() -> None:
    text = function(
        "enum E { A, B, C } func f(e: E) -> number "
        "{ match e { E::A => 1, E::B => 2, E::C => 3 } }",
        "f",
    )
    assert text.count("branch equal e.0") == 2
    assert "E::C" not in text


def test_structs_are_split_into_fields() -> None:
    assert ir(
        "struct P { x: number, y: number } "
        "func swap(p: P) -> P { P { x: p.y, y: p.x } }"
    ).startswith(
        golden("""
        func swap(p.x.0: number, p.y.1: number) -> (number, number) {
        b0:
          return p.y.1, p.x.0
        }
    """)
    )


def test_mut_reference_is_copied_in_and_out_through_one_elem() -> None:
    text = function(
        "func bump(r: &mut number) { *r += 1; } "
        "let mut a = [1, 2]; let i = 1; bump(&mut a[i]);"
    )
    assert text.count("elem a.a0[1]") == 2  # the literal's store, then the call
    assert re.search(
        r"(v\d+) = elem a\.a0\[1\]\n  (v\d+): number = load \1\n"
        r"  (v\d+): number = call bump\(\2\)\n  store \1, \3",
        text,
    ), text


def test_mut_reference_function_returns_final_value() -> None:
    assert function("func bump(r: &mut number) { *r += 1; }", "bump") == golden("""
        func bump(r.0: number) -> (number) {
        b0:
          r.1: number = add r.0, 1
          return r.1
        }
    """)


def test_compound_assignment_selects_the_element_once() -> None:
    text = function("let mut a = [1, 2]; let i = 0; a[i] += 5;")
    assert re.search(
        r"(v\d+) = elem a\.a0\[0\]\n  (v\d+): number = load \1\n"
        r"  (v\d+): number = add \2, 5\n  store \1, \3",
        text,
    ), text


def test_nested_arrays_are_multi_dimensional() -> None:
    text = function("let g = [[1, 2], [3, 4]]; let i = 1; print(g[i][0]);")
    assert "elem g.a2[1, 0]" in text


def test_arrays_of_structs_are_split_by_field() -> None:
    text = function(
        "struct P { x: number, y: number } "
        "let ps = [P { x: 1, y: 2 }, P { x: 3, y: 4 }]; print(ps[1].y);"
    )
    assert "ps.y.a1" in text
    assert "elem ps.y.a1[1]" in text


def test_array_move_copies_and_temporaries_are_adopted() -> None:
    text = function("let a = [1, 2]; let b = a; print(b[0]);")
    assert "copy_array b.a1[], a.a0[]" in text
    assert "a.a0" in text  # the literal's temporary became `a` itself


def test_values_keep_source_types() -> None:
    text = function(
        'enum E { A, B } let e = E::B; let b = e == E::A; let s = "hi"; '
        "print(b); print(s);"
    )
    assert "b.0: bool = equal E::B, E::A" in text
    assert 'print("hi")' in text


def test_world_effects() -> None:
    text = ir("func pure(x: number) -> number { x + 1 } func loud() { print(1); }")
    assert "func pure(x.0: number) -> (number) {" in text
    assert "func loud() -> () effects {" in text


def test_code_after_an_infinite_loop_is_dropped() -> None:
    text = function("while true do { print(1); } print(2);")
    assert "print(2)" not in text
    assert "end" not in text


# The verifier.


def _program(*blocks: Block) -> Program:
    f = Function("main", [], [], list(blocks))
    return Program({}, f)


def test_verifier_accepts_minimal_program() -> None:
    verify(_program(Block(terminator=End())))


def test_verifier_rejects_missing_terminator() -> None:
    with pytest.raises(IRError, match="no terminator"):
        verify(_program(Block()))


def test_verifier_rejects_unreachable_block() -> None:
    with pytest.raises(IRError, match="unreachable"):
        verify(_program(Block(terminator=End()), Block(terminator=End())))


def test_verifier_rejects_wrong_argument_count() -> None:
    target = Block(params=[Value(NUMBER)], terminator=End())
    from mist.ir.nodes import Edge

    entry = Block(terminator=Jump(Edge(target, [])))
    with pytest.raises(IRError, match="passes 0 arguments for 1 parameters"):
        verify(_program(entry, target))


def test_verifier_rejects_use_before_definition() -> None:
    v = Value(NUMBER)
    e = Value(ELEM_REF)
    entry = Block(instrs=[Load(v, e)], terminator=End())
    with pytest.raises(IRError, match="never defined"):
        verify(_program(entry))


def test_verifier_rejects_non_dominating_definition() -> None:
    from mist.ir.nodes import Branch, Cmp, Copy, Edge

    v = Value(NUMBER)
    left = Block(instrs=[Copy(v, Const(1, NUMBER))])
    right = Block()
    join = Block(instrs=[Copy(Value(NUMBER), v)], terminator=End())
    left.terminator = Jump(Edge(join))
    right.terminator = Jump(Edge(join))
    entry = Block(
        terminator=Branch(
            Cmp.EQUAL, Const(1, NUMBER), Const(1, NUMBER), Edge(left), Edge(right)
        )
    )
    with pytest.raises(IRError, match="doesn't dominate"):
        verify(_program(entry, left, right, join))


def test_verifier_rejects_return_from_main() -> None:
    with pytest.raises(IRError, match="entry function returns"):
        verify(_program(Block(terminator=Return([]))))


def test_verifier_rejects_store_to_a_number() -> None:
    entry = Block(instrs=[Store(Value(NUMBER), Const(1, NUMBER))], terminator=End())
    with pytest.raises(IRError, match="store to a non-elemref"):
        verify(_program(entry))


def test_unary_operators_use_mlog_names() -> None:
    text = function("func f(x: number, b: bool) { print(~x); print(not b); }", "f")
    assert "= not x.0" in text  # MLOG's bitwise `op not r a 0`
    assert "= lnot b.1" in text  # logical not, which MLOG lacks


def test_changing_builtins_are_read_once() -> None:
    # @unit changes with `ubind`: `u` keeps the value it had when read.
    text = function("let u = @unit; print(u); print(u);")
    assert "u.0: Unit = mindustry builtin(@unit) reads" in text
    assert text.count("print(u.0)") == 2


def test_fixed_constants_stay_operands() -> None:
    text = function("let c = @copper; let t = @this; print(c); print(t);")
    assert "print(@copper)" in text
    assert "print(@this)" in text


def test_for_range_with_a_fractional_bound() -> None:
    # The counter reaches 3 at the header before 3 < 2.5 ends the loop.
    assert "i.0: number int [0, 3]" in function("for i in 0..2.5 do { print(i); }")


def test_for_array_counter_range() -> None:
    text = function("let a = [1, 2, 3]; for x in a do { print(x); }")
    assert re.search(r"x\.\d+: number int \[0, 3\]", text), text
