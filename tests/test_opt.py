"""The optimizer (OPTIMIZE.md): folding semantics and passes."""

import math
import textwrap

import pytest
from test_ir import VALID

from mist.ir import lower_source, print_function, verify
from mist.ir.nodes import Const, OpKind, Symbol
from mist.opt import optimize
from mist.opt.fold import fold
from mist.semantics.types import BOOL, ITEM, NUMBER, STR, UNIT_REF


def n(x):
    return Const(x, NUMBER)


def folded(kind, *args):
    result = fold(kind, [a if isinstance(a, (Const, Symbol)) else n(a) for a in args])
    if result is None:
        return None
    assert isinstance(result, Const)
    return result.value


# O4: the folding rules of OPTIMIZE.md §2. Most rows were confirmed in game;
# the caveat there lists the few that are only consistent with the game.


@pytest.mark.parametrize(
    ("kind", "args", "expected"),
    [
        # Non-finite results are null in MLOG: never folded.
        (OpKind.DIV, (1, 0), None),
        (OpKind.DIV, (0, 0), None),
        (OpKind.MUL, (1e308, 10), None),
        (OpKind.POW, (0, -1), None),
        (OpKind.POW, (-8, 0.3333333333), None),
        (OpKind.POW, (-8, 0.5), None),
        (OpKind.IDIV, (1e308, 1e-308), None),
        (OpKind.IDIV, (7, 0), None),
        (OpKind.MOD, (7, 0), None),
        # idiv is the floor; mod keeps the dividend's sign.
        (OpKind.IDIV, (-7, 2), -4),
        (OpKind.IDIV, (7, -2), -4),
        (OpKind.IDIV, (7.5, 2), 3),
        (OpKind.IDIV, (-7.5, 2), -4),
        (OpKind.MOD, (-7, 3), -1),
        (OpKind.MOD, (7, -3), 1),
        (OpKind.MOD, (7.5, 2), 1.5),
        (OpKind.MOD, (7.5, -2), 1.5),
        (OpKind.MOD, (-0.5, 1), -0.5),
        # pow.
        (OpKind.POW, (0, 0), 1),
        (OpKind.POW, (-8, 3), -512),
        (OpKind.POW, (2, 0.5), 1.4142135623730951),
        # Float arithmetic.
        (OpKind.ADD, (0.1, 0.2), 0.30000000000000004),
        (OpKind.DIV, (1, 3), 0.3333333333333333),
        (OpKind.DIV, (1, 10), 0.1),
        (OpKind.MUL, (1e-300, 1e-300), 0),
        (OpKind.MUL, (1e308, 0), 0),
        # equal has a tolerance: fold only outside the band.
        (OpKind.EQUAL, (1, 1.000000001), None),
        (OpKind.EQUAL, (1, 1.0000000000001), True),
        (OpKind.EQUAL, (0.1, 0.1000001), None),
        (OpKind.EQUAL, (1, 1.001), None),
        (OpKind.EQUAL, (0.1, 0.11), False),
        (OpKind.NOT_EQUAL, (1, 1.01), True),
        # Ordering is exact.
        (OpKind.LESS_THAN, (1, 1.0000001), True),
        (OpKind.LESS_THAN_EQ, (1.0000001, 1), False),
        (OpKind.GREATER_THAN, (1.0000001, 1), True),
        (OpKind.GREATER_THAN_EQ, (1, 1.0000001), False),
        # Bitwise: truncate toward zero, 64-bit, clamp, shift count 0..63.
        (OpKind.SHL, (1.5, 1), 2),
        (OpKind.SHL, (1, 64), None),  # confirmed 1, but folds only 0..63
        (OpKind.SHL, (1, -1), None),  # unconfirmed
        (OpKind.SHR, (-5, 1), -3),
        (OpKind.BIT_AND, (5.7, 3), 1),
        (OpKind.BIT_AND, (-5.7, 3), 3),
        (OpKind.BIT_OR, (1.9, 2), 3),
        (OpKind.BIT_XOR, (5, 3), 6),
        (OpKind.BIT_NOT, (6,), -7),
        (OpKind.BIT_NOT, (3.4,), -4),
        (OpKind.BIT_NOT, (-4,), 3),
        (OpKind.SHR, (1e19, 62), 1),
        (OpKind.BIT_AND, (-1e19, 1), 0),
        # No folded constant above 2^53: its literal might not read back.
        (OpKind.ADD, (9007199254740992, 2), None),
        (OpKind.SHL, (1, 62), None),
        (OpKind.ADD, (9007199254740991, 1), 9007199254740992),
    ],
)
def test_fold_matches_mlog(kind, args, expected):
    result = folded(kind, *args)
    if expected is None or isinstance(expected, bool):
        assert result == expected
    else:
        assert result is not None and math.isclose(result, expected, rel_tol=0)
        assert result == expected


def test_fold_typed_constants():
    assert fold(OpKind.NOT, [Const(True, BOOL)]) == Const(False, BOOL)
    assert fold(OpKind.EQUAL, [Const("a", STR), Const("a", STR)]) == Const(True, BOOL)
    copper, lead = Symbol("copper", ITEM), Symbol("lead", ITEM)
    assert fold(OpKind.EQUAL, [copper, lead]) == Const(False, BOOL)
    assert fold(OpKind.NOT_EQUAL, [copper, copper]) == Const(False, BOOL)
    # Built-ins such as @unit change at run time.
    unit = Symbol("unit", UNIT_REF)
    assert fold(OpKind.EQUAL, [unit, unit]) is None


# The pipeline.


def optimized(source, name="main"):
    program = lower_source(source)
    optimize(program, check=True)
    f = program.main if name == "main" else program.functions[name]
    return print_function(f)


def golden(text):
    return textwrap.dedent(text).strip()


@pytest.mark.parametrize("source", VALID)
def test_valid_programs_optimize(source):
    program = lower_source(source)
    optimize(program, check=True)
    verify(program)


def test_constants_fold_through_branches():
    assert optimized(
        "let x = 2 * 3; if x > 5 then { print(1); } else { print(2); }"
    ) == golden("""
        func main() -> () effects {
        b0:
          mindustry print(1) writes
          end
        }
    """)


def test_match_on_a_constant_folds():
    text = optimized(
        "enum E { A, B, C } let e = E::B; "
        "print(match e { E::A => 1, E::B => 2, E::C => 3 });"
    )
    assert "print(2)" in text
    assert "branch" not in text


def test_constant_survives_a_join():
    # Both sides assign the same constant: SCCP sees through the join.
    text = optimized(
        "func f(c: bool) -> number { let mut x = 0; "
        "if c then { x = 4; } else { x = 4; } x + 1 }",
        "f",
    )
    assert "return 5" in text


def test_loop_with_varying_value_is_kept():
    assert optimized(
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


def test_null_results_are_not_folded():
    text = optimized("print(1 / 0);")
    assert "div 1, 0" in text


def test_identities_that_hold_for_null():
    text = optimized(
        "func f(x: number) -> number { let a = x - x; let b = x * 0; a + b }", "f"
    )
    assert "return 0" in text


def test_identities_that_need_non_null():
    # x may be null, and `null + 0` prints 0: kept.
    assert "add x.0, 0" in optimized("func f(x: number) -> number { x + 0 }", "f")
    # A range-seeded counter can't be null: simplified.
    text = optimized("for i in 0..3 do { print(i + 0); print(i * 1); }")
    assert "add i.0, 0" not in text
    assert "mul" not in text


def test_dead_code_is_removed():
    text = optimized("func f(x: number) -> number { let unused = x * 7; x }", "f")
    assert "mul" not in text


def test_writes_are_kept():
    text = optimized("let a = 1; print(a); print(a);")
    assert text.count("print(1)") == 2


def test_out_of_range_elem_is_kept():
    # An unused element read with an unknown index may stop the program
    # (IR.md §4.2), so its `elem` stays.
    text = optimized("func f(a: Array<number, 3>, i: number) { let x = a[i]; }", "f")
    assert "elem" in text
    assert "load" not in text


def test_in_range_elem_is_removed():
    text = optimized("func f(a: Array<number, 3>) { let x = a[1]; }", "f")
    assert "elem" not in text


def test_jump_only_blocks_are_threaded_and_merged():
    text = optimized("func f(c: bool) { if c then { print(1); } print(2); }", "f")
    assert text == golden("""
        func f(c.0: bool) -> () effects {
        b0:
          branch equal c.0, true ? b1 : b2
        b1:
          mindustry print(1) writes
          jump b2
        b2:
          mindustry print(2) writes
          return
        }
    """)


def test_while_true_loop_stays():
    text = optimized("while true do { print(1); }")
    assert "print(1)" in text
    assert "end" not in text


def test_changing_builtins_are_not_propagated():
    # The snapshot of @unit is kept; @copper is a true constant.
    text = optimized("let u = @unit; let c = @copper; print(u); print(c == @copper);")
    assert "builtin(@unit) reads" in text
    assert "print(u.0)" in text
    assert "print(true)" in text


def test_forwarding_blocks_with_parameters_are_threaded():
    text = optimized(
        "func clamp01(x: number) -> number "
        "{ if x < 0 then { 0 } else if x > 1 then { 1 } else { x } }",
        "clamp01",
    )
    assert text == golden("""
        func clamp01(x.0: number) -> (number) {
        b0:
          branch lessThan x.0, 0 ? b2(0) : b1
        b1:
          branch greaterThan x.0, 1 ? b2(1) : b2(x.0)
        b2(v1: number):
          return v1
        }
    """)
