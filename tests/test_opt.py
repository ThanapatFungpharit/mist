"""The optimizer (OPTIMIZE.md): folding semantics and passes."""

import math
import re
import textwrap
from itertools import repeat
from typing import override

import pytest
from test_ir import VALID

from mist.compiler import compile_source
from mist.ir import lower_source, print_function, verify
from mist.ir.nodes import Const, Edge, Operand, OpKind, Program, Symbol, Undef, Value
from mist.opt import optimize
from mist.opt.fold import fold
from mist.opt.ranges import Ranges, _Step
from mist.semantics.types import BOOL, ITEM, NUMBER, STR, UNIT_REF


def n(x: float) -> Const:
    return Const(x, NUMBER)


def folded(kind: OpKind, *args: float | Const | Symbol) -> float | None:
    result = fold(kind, [a if isinstance(a, (Const, Symbol)) else n(a) for a in args])
    if result is None:
        return None
    assert isinstance(result, Const)
    assert isinstance(result.value, (int, float))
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
def test_fold_matches_mlog(
    kind: OpKind, args: tuple[float, ...], expected: float | None
) -> None:
    result = folded(kind, *args)
    if expected is None or isinstance(expected, bool):
        assert result == expected
    else:
        assert result is not None and math.isclose(result, expected, rel_tol=0)
        assert result == expected


def test_fold_typed_constants() -> None:
    assert fold(OpKind.NOT, [Const(True, BOOL)]) == Const(False, BOOL)
    true, false = Const(True, BOOL), Const(False, BOOL)
    assert fold(OpKind.AND, [true, false]) == false
    assert fold(OpKind.AND, [true, true]) == true
    assert fold(OpKind.OR, [false, true]) == true
    assert fold(OpKind.OR, [false, false]) == false
    assert fold(OpKind.AND, [true, n(1)]) is None
    assert fold(OpKind.EQUAL, [Const("a", STR), Const("a", STR)]) == Const(True, BOOL)
    copper, lead = Symbol("copper", ITEM), Symbol("lead", ITEM)
    assert fold(OpKind.EQUAL, [copper, lead]) == Const(False, BOOL)
    assert fold(OpKind.NOT_EQUAL, [copper, copper]) == Const(False, BOOL)
    # Built-ins such as @unit change at run time.
    unit = Symbol("unit", UNIT_REF)
    assert fold(OpKind.EQUAL, [unit, unit]) is None


# The pipeline.


def optimized(source: str, name: str = "main") -> str:
    program = lower_source(source)
    optimize(program, check=True)
    f = program.main if name == "main" else program.functions[name]
    return print_function(f)


def golden(text: str) -> str:
    return textwrap.dedent(text).strip()


@pytest.mark.parametrize("source", VALID)
def test_valid_programs_optimize(source: str) -> None:
    program = lower_source(source)
    optimize(program, check=True)
    verify(program)


def test_constants_fold_through_branches() -> None:
    assert optimized(
        "let x = 2 * 3; if x > 5 then { print(1); } else { print(2); }"
    ) == golden("""
        func main() -> () effects {
        b0:
          mindustry print(1) writes
          end
        }
    """)


def test_match_on_a_constant_folds() -> None:
    text = optimized(
        "enum E { A, B, C } let e = E::B; "
        "print(match e { E::A => 1, E::B => 2, E::C => 3 });"
    )
    assert "print(2)" in text
    assert "branch" not in text


def test_constant_survives_a_join() -> None:
    # Both sides assign the same constant: SCCP sees through the join.
    text = optimized(
        "func f(c: bool) -> number { let mut x = 0; "
        "if c then { x = 4; } else { x = 4; } x + 1 }",
        "f",
    )
    assert "return 5" in text


def test_loop_with_varying_value_is_kept() -> None:
    assert optimized(
        "func f() -> number { let mut i = 0; while i < 10 do { i += 1; } i }", "f"
    ) == golden("""
        func f() -> (number) {
        b0:
          jump b1(0)
        b1(i.0: number int [0, 10]):
          branch lessThan i.0, 10 ? b2 : b3
        b2:
          i.1: number int [1, 10] = add i.0, 1
          jump b1(i.1)
        b3:
          return i.0
        }
    """)


def test_null_results_are_not_folded() -> None:
    text = optimized("print(1 / 0);")
    assert "div 1, 0" in text


def test_identities_that_hold_for_null() -> None:
    text = optimized(
        "func f(x: number) -> number { let a = x - x; let b = x * 0; a + b }", "f"
    )
    assert "return 0" in text


def test_identities_that_need_non_null() -> None:
    # x may be null, and `null + 0` prints 0: kept.
    assert "add x.0, 0" in optimized("func f(x: number) -> number { x + 0 }", "f")
    # A range-seeded counter can't be null: simplified.
    text = optimized("for i in 0..3 do { print(i + 0); print(i * 1); }")
    assert "add i.0, 0" not in text
    assert "mul" not in text


def test_constant_chains_merge_when_exact() -> None:
    # An integer counter's sums and products round once either way (O14).
    text = optimized(
        "for i in 0..10 do { print(i + 1 + 2); print(i - 4 + 1); print(i * 2 * 3); }"
    )
    assert "add i.0, 3" in text
    assert "add i.0, -3" in text
    assert "mul i.0, 6" in text
    # Multiplying by a power of two first only scales: exact for any number.
    assert "mul x.0, 6" in optimized("let x = rand(10); print(x * 2 * 3);")


def test_constant_chains_that_could_round_differently_stay() -> None:
    # Sums of a non-integer, and a power of two applied after a non-integer
    # product, could round twice where the merged step rounds once.
    text = optimized("let x = rand(10); print(x + 1 + 2); print(x * 3 * 0.5);")
    assert re.search(r"add v\d+, 2", text)
    assert re.search(r"mul v\d+, 0.5", text)
    # Without a range, the value could be null or too large.
    text = optimized("func f(x: number) -> number { x + 1 + 2 }", "f")
    assert "add x.0, 3" not in text


def test_bitwise_chains_merge_when_exact() -> None:
    # A counter's range is within 2^53, so every step converts back to a
    # double exactly (O14).
    text = optimized(
        "for i in 0..10 do { print(i | 1 | 4); print(i & 7 & 13); "
        "print(i ^ 3 ^ 5); print(i | -8 | 2); }"
    )
    assert "or i.0, 5" in text
    assert "and i.0, 5" in text
    assert "xor i.0, 6" in text
    assert "or i.0, -6" in text


def test_bitwise_chains_that_could_round_differently_stay() -> None:
    # Without a range, or past 2^53, a step's result may round.
    text = optimized("func f(x: number) -> number { x | 1 | 2 }", "f")
    assert "or x.0, 3" not in text
    text = optimized("let x = rand(10); print(x | 1 | 9007199254740992);")
    assert "9007199254740993" not in text
    text = optimized("let x = rand(10) * 9007199254740992; print(x | 1 | 2);")
    assert re.search(r"or v\d+, 2", text)
    # Different operators don't chain.
    text = optimized("for i in 0..10 do { print((i | 1) & 4); }")
    assert "and" in text


def test_a_branch_on_one_shifted_bit_tests_a_mask() -> None:
    # `(w >> k) & 1` tested in a branch: `w & 2^k` against 0 (O9).
    text = optimized(
        "let w = floor(rand(1000)); "
        "if (w >> 5) & 1 == 1 then { print(1); } else { print(2); } "
        "if (w >> 6) & 1 == 0 then { print(3); }"
    )
    assert "shr" not in text
    assert re.search(r"(v\d+): .* = and w\.\d+, 32\n  branch notEqual \1, 0", text)
    assert re.search(r"(v\d+): .* = and w\.\d+, 64\n  branch equal \1, 0", text)


def test_a_shifted_bit_used_elsewhere_or_past_bit_52_stays() -> None:
    # The bit is printed too, so it must stay 0 or 1 (CODEGEN.md G2).
    text = optimized(
        "let w = floor(rand(1000)); let b = (w >> 6) & 1; if b == 1 then { print(b); }"
    )
    assert "shr w" in text
    # 2^53 is past the masks tested.
    text = optimized(
        "let w = floor(rand(1000)); if (w >> 53) & 1 == 1 then { print(1); }"
    )
    assert "shr w" in text


def test_a_chain_back_to_zero_is_the_value() -> None:
    text = optimized("for i in 0..3 do { print(i - 1 + 1); }")
    assert "print(i.0)" in text


def test_floor_of_a_quotient_is_idiv() -> None:
    # floor(x / d) and idiv x d floor the same double quotient (O16).
    text = optimized(
        "let x = rand(100) - 50; print(floor(x / 3)); print(floor(x / -2.5));"
    )
    assert "idiv x.1, 3" in text
    assert "idiv x.1, -2.5" in text
    assert "floor" not in text
    assert " div " not in text
    # A divisor below 1 is fine when the dividend's range can't overflow.
    assert "floor" not in optimized("let x = rand(100); print(floor(x / 0.25));")
    # A divisor ranged away from 0, at least 1 in magnitude.
    text = optimized("for i in 1..5 do { print(floor(rand(10) / i)); }")
    assert "idiv" in text
    assert "floor" not in text


def test_floor_of_a_quotient_that_may_be_null_stays() -> None:
    # A zero divisor or an overflow stores null, whose floor prints 0 where
    # idiv keeps null (O16).
    for source in (
        "func f(x: number, d: number) -> number { floor(x / d) }",
        "func f(x: number, d: number) -> number { floor(x / 0.5) }",
        "func f(x: number, d: number) -> number { floor(x / 0) }",
    ):
        text = optimized(source, "f")
        assert "floor" in text
        assert "idiv" not in text


def test_dead_code_is_removed() -> None:
    text = optimized("func f(x: number) -> number { let unused = x * 7; x }", "f")
    assert "mul" not in text


def test_writes_are_kept() -> None:
    text = optimized("let a = 1; print(a); print(a);")
    assert text.count("print(1)") == 2


def test_out_of_range_elem_is_kept() -> None:
    # An unused element read with an unknown index may stop the program
    # (IR.md §4.2), so its `elem` stays.
    text = optimized("func f(a: Array<number, 3>, i: number) { let x = a[i]; }", "f")
    assert "elem" in text
    assert "load" not in text


def test_in_range_elem_is_removed() -> None:
    text = optimized("func f(a: Array<number, 3>) { let x = a[1]; }", "f")
    assert "elem" not in text


def test_jump_only_blocks_are_threaded_and_merged() -> None:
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


def test_while_true_loop_stays() -> None:
    text = optimized("while true do { print(1); }")
    assert "print(1)" in text
    assert "end" not in text


def test_changing_builtins_are_not_propagated() -> None:
    # The snapshot of @unit is kept; @copper is a true constant.
    text = optimized("let u = @unit; let c = @copper; print(u); print(c == @copper);")
    assert "builtin(@unit) reads" in text
    assert "print(u.0)" in text
    assert "print(true)" in text


def test_forwarding_blocks_with_parameters_are_threaded() -> None:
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


# Logical operations (O18).


def test_and_or_of_bools_become_logical_operations() -> None:
    text = optimized("func f(p: bool, q: bool) { print(p and q); print(p or q); }", "f")
    assert text == golden("""
        func f(p.0: bool, q.1: bool) -> () effects {
        b0:
          v2: bool = land p.0, q.1
          mindustry print(v2) writes
          v3: bool = lor p.0, q.1
          mindustry print(v3) writes
          return
        }
    """)


def test_inner_term_of_a_chain_becomes_a_logical_operation() -> None:
    # The outer diamond's middle now computes `land`: it stays a branch.
    text = optimized("func f(p: bool, q: bool, s: bool) { print(p and q and s); }", "f")
    assert "land q.1, s.2" in text
    assert text.count("branch") == 1


@pytest.mark.parametrize(
    "source",
    [
        # A comparison would need an `op` of its own.
        "func f(p: bool, x: number) { print(p and x < 3); }",
        # So would a `not`.
        "func f(p: bool, q: bool) { print(not p and q); }",
        # A tested result is left to branch threading (O9).
        "func f(p: bool, q: bool) { let r = p or q; if r then { print(1); } print(r); }",
        # A returned one may be tested where the function is inlined.
        "func f(p: bool, q: bool) -> bool { p and q }",
    ],
)
def test_short_circuit_diamonds_that_stay(source: str) -> None:
    text = optimized(source, "f")
    assert "land" not in text
    assert "lor" not in text


# Range analysis (O10).


def test_while_counter_gets_a_range_from_its_test() -> None:
    text = optimized(
        "func f() -> number { let mut i = 0; while i < 10 do { i += 1; } i + 0 }", "f"
    )
    assert "b1(i.0: number int [0, 10])" in text
    # The range proves i.0 not null: `i + 0` is i.
    assert "return i.0" in text


def test_overflowing_value_gets_no_range() -> None:
    # x doubles until it overflows to null: no range, so `x + 0` stays.
    text = optimized(
        "func f() -> number { let mut x = 1; while x > 0 do { x = x * 2; } x + 0 }", "f"
    )
    assert "b1(x.0: number):" in text
    assert "add x.0, 0" in text


def test_branch_proves_an_index_in_bounds() -> None:
    text = optimized(
        "func f(a: Array<number, 4>) -> number { let mut s = 0; let mut i = 0; "
        "while i < 4 do { s += a[i]; i += 1; } s }",
        "f",
    )
    # i.0 is [0, 4] at the header, [0, 3] in the body.
    assert "elem a.a0[i.0] unchecked" in text


def test_unproven_index_stays_checked() -> None:
    text = optimized(
        "func f(a: Array<number, 4>) -> number { let mut s = 0; let mut i = 0; "
        "while i <= 4 do { s += a[i]; i += 1; } s }",
        "f",
    )
    assert "unchecked" not in text


def test_a_tested_parameter_needs_no_bounds_check() -> None:
    # i may be null, so it gets no range, but null reads as 0 in the tests
    # and in the index alike (O20).
    text = optimized(
        "func f(a: Array<number, 4>, i: number) -> number "
        "{ if i >= 0 and i < 4 then { a[i] } else { 0 } }",
        "f",
    )
    assert "unchecked" in text


def test_range_rules() -> None:
    from mist.ir.nodes import Range
    from mist.opt.ranges import apply

    r = Range
    assert apply(OpKind.ADD, [r(0, 3, True), r(1, 1, True)]) == r(1, 4, True)
    assert apply(OpKind.MUL, [r(-2, 3, True), r(-1, 4, True)]) == r(-8, 12, True)
    assert apply(OpKind.DIV, [r(1, 2), r(-1, 1)]) is None  # may divide by 0
    assert apply(OpKind.DIV, [r(1, 2, True), r(2, 4, True)]) == r(0.25, 1)
    assert apply(OpKind.IDIV, [r(-7, 7, True), r(2, 2, True)]) == r(-4, 3, True)
    assert apply(OpKind.MOD, [r(-7, 7, True), r(3, 3, True)]) == r(-2, 2, True)
    assert apply(OpKind.MOD, [r(-7, 7), r(3, 3, True)]) == r(-3, 3)  # 6.5 % 3 = 0.5..
    assert apply(OpKind.MOD, [r(0, 20, True), r(4, 4, True)]) == r(0, 3, True)
    assert apply(OpKind.FLOOR, [r(-1.5, 2.5)]) == r(-2, 2, True)
    assert apply(OpKind.CEIL, [r(-1.5, 2.5)]) == r(-1, 3, True)
    assert apply(OpKind.FLOOR, [None]) is None  # floor(inf) is null
    assert apply(OpKind.ABS, [r(-3, 2, True)]) == r(0, 3, True)
    assert apply(OpKind.ABS, [r(-3, -1)]) == r(1, 3)
    assert apply(OpKind.MIN, [r(0, 5, True), r(2, 3, True)]) == r(0, 3, True)
    assert apply(OpKind.MAX, [r(0, 5, True), r(2, 3)]) == r(2, 5)
    from mist.opt.ranges import rand_range

    below_5 = rand_range(r(5, 5, True))
    assert below_5 is not None and below_5.lo == 0 and below_5.hi < 5
    assert apply(OpKind.FLOOR, [below_5]) == r(0, 4, True)
    assert rand_range(r(-1, 3, True)) is None  # rand of a negative is negative
    assert rand_range(None) is None
    assert apply(OpKind.MOD, [r(0, 2, True), r(5, 5, True)]) == r(0, 2, True)
    assert apply(OpKind.MUL, [r(1, 1e200), r(1, 1e200)]) is None  # overflow
    assert apply(OpKind.POW, [r(2, 2), r(3, 3)]) is None
    assert apply(OpKind.ADD, [None, r(0, 0, True)]) is None  # may be null
    # Bitwise results are always finite integers, null reading as 0.
    assert apply(OpKind.BIT_AND, [None, r(0, 7, True)]) == r(0, 7, True)
    assert apply(OpKind.BIT_NOT, [r(0, 3, True)]) == r(-4, -1, True)


def test_interpreter_catches_a_wrong_range() -> None:
    from mist.ir.interp import run
    from mist.ir.nodes import Range

    program = lower_source("let mut i = 0; while i < 3 do { i += 1; } print(i);")
    header = program.main.blocks[1]
    header.params[0].range = Range(0, 1, True)
    with pytest.raises(AssertionError, match="has range"):
        run(program)


# Common subexpressions and dynamic-key reuse (§3, §4.3).


def test_common_subexpressions_are_merged() -> None:
    text = optimized(
        "func f(x: number, y: number) { print(x * y); print(y * x); print(x - y); "
        "print(y - x); }",
        "f",
    )
    assert text.count("mul") == 1
    assert text.count("sub") == 2


def test_element_is_selected_once() -> None:
    text = optimized(
        "func f(a: &mut Array<number, 4>, i: number) -> number { a[i] += 1; a[i] }",
        "f",
    )
    assert text == golden("""
        func f(a.a0: [number; 4], i.0: number) -> (number) {
        b0:
          v1 = elem a.a0[i.0]
          v2: number = load v1
          v3: number = add v2, 1
          store v1, v3
          return v3
        }
    """)


def test_reads_of_changing_builtins_are_not_merged() -> None:
    text = optimized("let u = @unit; let v = @unit; print(u); print(v);")
    assert text.count("builtin(@unit)") == 2


def test_only_dominating_twins_are_merged() -> None:
    text = optimized(
        "func f(c: bool, x: number) { if c then { print(x + 1); } print(x + 1); }", "f"
    )
    assert text.count("add") == 2


# Load and store elimination (O5) and call summaries (O6).


def test_read_only_call_keeps_known_values() -> None:
    text = optimized(
        "func peek(a: &Array<number, 2>) -> number { a[0] } "
        "func f(a: &mut Array<number, 2>) -> number { a[0] = 5; let p = peek(a); a[0] + p }",
        "f",
    )
    assert "load" not in text
    assert "add 5, " in text


def test_writing_call_forgets_known_values() -> None:
    text = optimized(
        "func poke(a: &mut Array<number, 2>) { a[0] = 9; } "
        "func f(a: &mut Array<number, 2>) -> number { a[0] = 5; poke(a); a[0] }",
        "f",
    )
    assert "load" in text


def test_aliasing_store_forgets_known_values() -> None:
    text = optimized(
        "func f(a: &mut Array<number, 3>, i: number, j: number) -> number "
        "{ a[i] = 1; a[j] = 2; a[i] }",
        "f",
    )
    assert "load" in text
    # Different constant indices never alias.
    text = optimized(
        "func f(a: &mut Array<number, 3>) -> number { a[0] = 1; a[1] = 2; a[0] }", "f"
    )
    assert "load" not in text
    assert "return 1" in text


def test_overwritten_store_is_removed() -> None:
    text = optimized(
        "func f(a: &mut Array<number, 3>, i: number) { a[i] = 1; a[i] = 2; }", "f"
    )
    assert "store v1, 1" not in text
    assert "store v1, 2" in text


def test_array_nobody_reads_is_removed() -> None:
    text = optimized("let mut a = [0; 3]; a[1] = 5; print(1);")
    assert "store" not in text
    assert "elem" not in text


def test_parameter_array_stores_are_kept() -> None:
    text = optimized("func f(a: &mut Array<number, 3>) { a[1] = 5; }", "f")
    assert "store" in text


def test_calls_that_change_nothing_are_removed() -> None:
    text = optimized("func sq(x: number) -> number { x * x } let y = sq(3); print(1);")
    assert "call" not in text


@pytest.mark.parametrize(
    "source",
    [
        # Might stop: the index isn't proven in range.
        (
            "func g(a: &Array<number, 2>, i: number) -> number { a[i] } "
            "let a = [1, 2]; let y = g(&a, 5); print(1);"
        ),
        # Might never return: a loop, or recursion.
        (
            "func spin(n: number) -> number { let mut i = 0; while i < 1 do { i += n; } i } "
            "let y = spin(0); print(1);"
        ),
        (
            "func down(n: number) -> number { if n > 0 then { down(n + 1) } else { 0 } } "
            "let y = down(1); print(1);"
        ),
        # World effects.
        "func say(x: number) -> number { print(x); x } let y = say(3); print(1);",
    ],
)
def test_calls_that_might_not_come_back_are_kept(source: str) -> None:
    assert "call" in optimized(source)


def test_summaries() -> None:
    from mist.opt.summary import summarize

    program = lower_source(
        "func peek(a: &Array<number, 2>) -> number { a[0] } "
        "func poke(a: &mut Array<number, 2>, b: &mut Array<number, 2>) { b[0] = 1; } "
        "func via(a: &mut Array<number, 2>, b: &mut Array<number, 2>) { poke(b, a); } "
        "func loop(n: number) { while n > 0 do { } } "
        "func rec(n: number) -> number { rec(n) } "
    )
    s = summarize(program)
    assert s["peek"].writes == frozenset() and not s["peek"].may_stop
    assert s["poke"].writes == {1}
    assert s["via"].writes == {0}
    assert s["loop"].may_stop
    assert s["rec"].may_stop


# Loops (O7, O8).


def test_invariant_code_leaves_the_loop() -> None:
    text = optimized(
        "func f(a: Array<number, 4>, n: number) -> number { let mut s = 0; "
        "for i in 0..4 do { s += a[1] + n * n; } s }",
        "f",
    )
    assert text == golden("""
        func f(a.a0: [number; 4], n.0: number) -> (number) {
        b0:
          v1 = elem a.a0[1] unchecked
          v2: number = load v1
          v3: number = mul n.0, n.0
          v4: number = add v2, v3
          jump b1(0, 0)
        b1(i.5: number int [0, 4], s.6: number):
          branch lessThan i.5, 4 ? b2 : b3
        b2:
          s.7: number = add s.6, v4
          i.8: number int [1, 4] = add i.5, 1
          jump b1(i.8, s.7)
        b3:
          return s.6
        }
    """)


def test_unproven_elem_stays_in_the_loop() -> None:
    # a[k] might stop; the loop might run zero times.
    text = optimized(
        "func f(a: Array<number, 4>, n: number, k: number) -> number { let mut s = 0; "
        "for i in 0..n do { s += a[k]; } s }",
        "f",
    )
    body = text.split("b2:")[1]
    assert "elem a.a0[k.1]" in body


def test_load_of_a_written_array_stays_in_the_loop() -> None:
    text = optimized(
        "func f(a: &mut Array<number, 3>) -> number { let mut s = 0; "
        "for i in 0..3 do { s += a[1]; a[i] = 7; } s }",
        "f",
    )
    body = text.split("b2:")[1]
    assert "load" in body


def test_multiply_by_counter_is_strength_reduced() -> None:
    assert optimized("for i in 0..10 do { print(i * 3); }") == golden("""
        func main() -> () effects {
        b0:
          jump b1(0)
        b1(i*3.0: number):
          branch lessThan i*3.0, 30 ? b2 : b3
        b2:
          mindustry print(i*3.0) writes
          i*3.1: number = add i*3.0, 3
          jump b1(i*3.1)
        b3:
          end
        }
    """)


def test_negative_factor_flips_the_test() -> None:
    text = optimized("for i in 2..7 do { print(i * -2); }")
    assert "branch greaterThan i*-2.0, -14" in text
    assert "mul" not in text


def test_counter_used_elsewhere_is_not_reduced() -> None:
    text = optimized("for i in 0..4 do { print(i * 3); print(i); }")
    assert "mul" in text


@pytest.mark.parametrize(
    "source",
    [
        "func f() -> number { let mut i = 0; while i < 10 do { print(i * 3); i += 1; } i }",
        (
            "func f(c: bool) -> number { let mut i = 0; while i < 10 do "
            "{ print(i * 3); i += 1; if c then { return i; } } 0 }"
        ),
    ],
)
def test_returned_counter_is_not_reduced(source: str) -> None:
    assert "mul" in optimized(source, "f")


@pytest.mark.parametrize("seed", range(4))
def test_bounds_derived_from_a_result_hold_for_rounded_arithmetic(
    seed: int,
) -> None:
    """A value x that makes ``fl(x op k) cmp b`` true, computed in doubles
    as MLOG does, is always within the bound derived for x."""
    import random

    from mist.ir.nodes import Cmp, Op, Range, Value
    from mist.opt.ranges import Ranges

    rng = random.Random(seed)
    ops = {
        OpKind.ADD: lambda x, k: x + k,
        OpKind.SUB: lambda x, k: x - k,
        OpKind.MUL: lambda x, k: x * k,
    }
    for _ in repeat(None, 3000):
        kind = rng.choice([*ops, "square", "rsub"])
        scale = 10.0 ** rng.randint(-3, 15)
        x = rng.uniform(-1, 1) * scale
        k = (
            abs(rng.uniform(-1, 1)) * scale + 1e-9
            if kind is OpKind.MUL
            else (rng.uniform(-1, 1) * scale)
        )
        if kind == "square":
            t_value = x * x
        elif kind == "rsub":
            t_value = k - x
        else:
            assert isinstance(kind, OpKind)
            t_value = ops[kind](x, k)
        cmp = rng.choice(
            [Cmp.LESS_THAN, Cmp.LESS_THAN_EQ, Cmp.GREATER_THAN, Cmp.GREATER_THAN_EQ]
        )
        # A bound the computed result satisfies, often right at it.
        b = (
            t_value
            if cmp in (Cmp.LESS_THAN_EQ, Cmp.GREATER_THAN_EQ)
            else (
                math.nextafter(t_value, math.inf if cmp is Cmp.LESS_THAN else -math.inf)
            )
        )
        big = 1e40
        xv = Value(NUMBER, range=Range(-big, big, False))
        kv = Value(NUMBER, range=Range(k, k, False))
        tv = Value(NUMBER, range=Range(-1e90, 1e90, False))
        bv = Value(NUMBER, range=Range(b, b, False))
        if kind == "square":
            op = Op(tv, OpKind.MUL, [xv, xv])
        elif kind == "rsub":
            op = Op(tv, OpKind.SUB, [kv, xv])
        else:
            assert isinstance(kind, OpKind)
            op = Op(tv, kind, [xv, kv])
        ranges = Ranges.__new__(Ranges)
        ranges.value = {}
        ranges.defs = {tv: op}
        assert xv.range is not None
        r = ranges._derived(xv.range, xv, cmp, tv, bv)
        assert r.lo <= x <= r.hi, (kind, x, k, cmp, b, r)


# Dead stores to whole arrays (O5): unread elements, overwritten arrays.


def _stores(program: Program) -> int:
    from mist.ir.nodes import Store

    return sum(
        isinstance(i, Store)
        for f in [program.main, *program.functions.values()]
        for b in f.blocks
        for i in b.instrs
    )


def _same_behavior(source: str) -> int:
    """Optimize ``source``; check it prints what the unoptimized program
    does, and return the stores left."""
    from mist.ir.interp import run

    before = run(lower_source(source))
    program = lower_source(source)
    optimize(program, check=True)
    after = run(program)
    assert (after.printed, after.ending) == (before.printed, before.ending)
    return _stores(program)


T = "floor(@time % 3)"


@pytest.mark.parametrize(
    ("source", "most"),
    [
        # Only a[2] and a[5] are read: the other initial stores go.
        (f"let mut a = [7; 9]; a[2] += {T}; print(a[2] + a[5]);", 2),
        # Written by a loop over every index before any read.
        (
            (
                "let mut a = [7; 9]; for i in 0..9 do { a[i] = i * i; } "
                f"print(a[{T}] + a[8]);"
            ),
            1,
        ),
        # ...also when the covering loop is inside another loop.
        (
            (
                "let mut a = [7; 9]; let mut s = 0; for r in 0..3 do { "
                f"for i in 0..9 do {{ a[i] = i + r; }} s += a[{T} + r]; }} print(s);"
            ),
            1,
        ),
        # A store nothing reads before the program ends.
        (f"let mut a = [7; 9]; print(a[{T}]); a[{T}] = 1;", 9),
    ],
)
def test_dead_array_stores_are_removed(source: str, most: int) -> None:
    assert _same_behavior(source) <= most


@pytest.mark.parametrize(
    "source",
    [
        # Read at a run-time index: every element may be read.
        f"let mut a = [7; 9]; a[2] += 1; print(a[{T}]);",
        # The loop reads before it writes.
        f"let mut a = [7; 9]; for i in 0..9 do {{ a[i] = a[i] + i; }} print(a[{T}]);",
        # The loop may leave early.
        "let mut a = [7; 9]; for i in 0..9 do { if i == " + T + " + 4 then { break; } "
        "a[i] = i; } print(a[8]);",
        # Not every iteration stores.
        "let mut a = [7; 9]; for i in 0..9 do { if i != " + T + " then { a[i] = i; } } "
        "print(a[0] + a[1] + a[2]);",
        # Doesn't start at 0, or stops short.
        f"let mut a = [7; 9]; for i in 1..9 do {{ a[i] = i; }} print(a[{T}]);",
        f"let mut a = [7; 9]; for i in 0..8 do {{ a[i] = i; }} print(a[{T} + 6]);",
        # Read between the stores and the loop.
        (
            f"let mut a = [7; 9]; print(a[{T}]); for i in 0..9 do {{ a[i] = i; }} "
            f"print(a[{T}]);"
        ),
        # Read on one path to the loop.
        (
            f"let mut a = [7; 9]; if {T} == 1 then {{ print(a[{T}]); }} "
            f"for i in 0..9 do {{ a[i] = i; }} print(a[{T}]);"
        ),
        # Stored to an element other than a[i].
        f"let mut a = [7; 9]; for i in 0..9 do {{ a[8 - i] = i; }} print(a[{T}]);",
        # Passed to a function that reads it.
        (
            "func f(a: &Array<number, 9>) -> number { a[4] } "
            f"let mut a = [7; 9]; print(f(&a)); for i in 0..9 do {{ a[i] = i; }} "
            f"print(a[{T}]);"
        ),
    ],
)
def test_array_stores_that_may_be_read_stay(source: str) -> None:
    _same_behavior(source)


# Dead stores across blocks (O5): a store is removed when, on every path from
# it, its element is written again, or the function's own array is gone,
# before anything could read it. Only ``lse`` runs, so the functions keep
# their parameters and branches, and the printed output is asserted as is.


def _lse_only(source: str, function: str) -> tuple[list[str], int, int]:
    """Run ``lse`` alone on every function of ``source``: the output it
    prints, and the stores in ``function`` before and after."""
    from mist.ir.interp import run
    from mist.ir.nodes import Store
    from mist.opt.lse import lse

    program = lower_source(source)
    before = run(program).printed

    def stores() -> int:
        f = program.functions[function]
        return sum(isinstance(i, Store) for b in f.blocks for i in b.instrs)

    initially = stores()
    for f in [program.main, *program.functions.values()]:
        lse(f)
    verify(program)
    after = run(program).printed
    assert after == before
    return after, initially, stores()


CALLS = "for k in 0..4 do { print(f(k)); }"


@pytest.mark.parametrize(
    ("source", "printed", "removed"),
    [
        # Both arms of the branch store a[0] again: the initial 0 and the 1
        # go.
        (
            "func f(t: number) -> number { let mut a = [0; 3]; a[0] = 1; "
            "if t > 1 then { a[0] = t; } else { a[0] = 2 * t; } "
            "return a[0] + a[floor(t % 3)]; } " + CALLS,
            ["0", "2", "2", "6"],
            2,
        ),
        # Overwritten after the join, past a block that doesn't touch it.
        (
            "func f(t: number) -> number { let mut a = [0; 3]; let mut s = 0; "
            "a[1] = t; if t > 1 then { s = 10; } a[1] = s + t; "
            "return a[1] + a[floor(t % 3)]; } " + CALLS,
            ["0", "2", "12", "13"],
            2,
        ),
        # Overwritten on one path; on the other the function returns, and
        # its own array is gone.
        (
            "func f(t: number) -> number { let mut a = [0; 3]; a[0] = 1; "
            "if t > 1 then { a[0] = t; return a[0] + a[floor(t % 3)]; } "
            "return t; } " + CALLS,
            ["0", "1", "2", "6"],
            2,
        ),
    ],
)
def test_dead_stores_across_blocks_are_removed(
    source: str, printed: list[str], removed: int
) -> None:
    after, initially, left = _lse_only(source, "f")
    assert after == printed
    assert initially - left == removed


@pytest.mark.parametrize(
    ("source", "printed", "removed"),
    [
        # Only one arm stores a[0] again: the 1 is read on the other path.
        (
            "func f(t: number) -> number { let mut a = [0; 3]; a[0] = 1; "
            "if t > 1 then { a[0] = t; } return a[0] + a[floor(t % 3)]; } " + CALLS,
            ["2", "1", "2", "6"],
            1,
        ),
        # Read in between, on one path (at a run-time index, so that the
        # load isn't forwarded).
        (
            "func f(t: number) -> number { let mut a = [0; 3]; let mut s = 0; "
            "a[0] = t; if t > 1 then { s = a[floor(t % 2)]; } a[0] = 5; "
            "return s + a[floor(t % 3)]; } " + CALLS,
            ["5", "0", "2", "5"],
            1,
        ),
        # A parameter: the caller sees the last store, copied out.
        (
            "func g(a: &mut Array<number, 3>, t: number) { a[0] = t; "
            "if t > 1 then { a[0] = 2 * t; } } "
            "func f(t: number) -> number { let mut a = [0; 3]; g(&mut a, t); "
            "return a[0]; } " + CALLS,
            ["0", "1", "4", "6"],
            0,
        ),
        # Returned: the caller reads it.
        (
            "func h(t: number) -> Array<number, 3> { let mut a = [0; 3]; "
            "a[1] = t; if t > 1 then { a[2] = t; } return a; } "
            "func f(t: number) -> number { let a = h(t); return a[1] + a[2]; } "
            + CALLS,
            ["0", "1", "4", "6"],
            0,
        ),
        # Stored on every iteration, but the last one's is read after the
        # loop; a store of the same index on the next iteration is another
        # element, a[i] holding the next number.
        (
            "func f(t: number) -> number { let mut a = [0; 5]; "
            "for i in 0..t do { a[i] = i + 1; a[0] = i; } "
            "return a[0] + a[1] + a[2] + a[3]; } " + CALLS,
            ["0", "0", "3", "7"],
            1,  # a[4]'s initial 0: no load reads it
        ),
    ],
)
def test_stores_that_may_be_read_across_blocks_stay(
    source: str, printed: list[str], removed: int
) -> None:
    after, initially, left = _lse_only(source, "f")
    assert after == printed
    assert initially - left <= removed


BISECTION = """
let mut s = 0;
for c in 1..@links do {{
    let mut lo = 1;
    let mut hi = 10;
    for k in 0..{} do {{
        let mid = (lo + hi) / 2;
        if mid * mid * mid - mid - c > 0 then {{ hi = mid; }} else {{ lo = mid; }}
    }}
    s += floor(lo * 1000);
}}
print(s);
"""


def test_ranges_settle_past_hundreds_of_thresholds() -> None:
    # The counter's range grew to one constant of the loop at a time, a sweep
    # for each (OPTIMIZE.md O10).
    tests = "".join(f"if c > {n}.5 then {{ s += {n}; }}" for n in range(0, 2000, 10))
    program = lower_source(
        f"let mut s = 0; for c in 1..@links do {{ {tests} }} print(s);"
    )
    assert Ranges(program.main).sweeps < 60


class _FullSweeps(Ranges):
    """``Ranges`` that runs every step in every sweep."""

    @override
    def _solve(self) -> None:
        self.sweeps, changed = 0, True
        while changed:
            self.sweeps += 1
            self.changed_before, self.changed_in = self.changed_in, set()
            changed = False
            for b in self.dom.rpo:
                for i in b.instrs:
                    changed = self._step(_Step(b, i)) or changed
                assert b.terminator is not None
                args: list[tuple[Edge, Value, Operand]] = [
                    (e, p, a)
                    for e in b.terminator.edges()
                    for p, a in zip(e.target.params, e.args, strict=True)
                ]
                for e, p, a in args:
                    if p.type == NUMBER and not isinstance(a, Undef):
                        changed = self._step(_Step(b, None, e, p, a)) or changed


@pytest.mark.parametrize("source", VALID)
def test_skipping_steps_finds_the_same_ranges(source: str) -> None:
    program = lower_source(source)
    for _ in range(2):  # as lowered, then optimized
        for f in [program.main, *program.functions.values()]:
            skipping, full = Ranges(f), _FullSweeps(f)
            assert skipping.value == full.value
            assert skipping.sweeps == full.sweeps
        optimize(program)


def test_an_unrolled_bisection_compiles() -> None:
    # Its joins double with every step; copied one at a time, with the
    # function optimized after each, they took hours (OPTIMIZE.md O13).
    assert compile_source(BISECTION.format(12)).lines <= 1000
