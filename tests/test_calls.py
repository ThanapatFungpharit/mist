"""Call lowering (CALLS.md)."""

import pytest
from test_behavior import PROGRAMS
from test_ir import VALID

from mist.calls import call_graph, inline_calls, plan_calls, prepare_calls, tail_loops
from mist.ir import lower_source, print_function, verify
from mist.ir.interp import Outcome, run
from mist.ir.nodes import Call, Keyed, Memory, Program, Restore, Save
from mist.opt import optimize
from mist.storage import Options, StorageError, select_storage
from mist.storage.names import name_values

FIB = (
    "func fib(n: number) -> number { if n < 2 then { n } else "
    "{ fib(n - 1) + fib(n - 2) } } print(fib(10));"
)


def compiled(
    source: str, options: Options | None = None, stack: str | None = None
) -> tuple[Program, Outcome]:
    """Through every stage up to code generation."""
    program = lower_source(source)
    before = run(program)
    optimize(program, check=True)
    prepare_calls(program)
    verify(program)
    select_storage(program, options or Options())
    plan_calls(program, stack)
    verify(program)
    return program, before


def static_run(program: Program) -> Outcome:
    return run(program, names=name_values(program).values, static=True)


def calls_in(program: Program) -> list[Call]:
    return [
        i
        for f in [program.main, *program.functions.values()]
        for b in f.blocks
        for i in b.instrs
        if isinstance(i, Call)
    ]


# The whole pipeline keeps behavior, with static frames as in MLOG (§7).


@pytest.mark.parametrize("source", PROGRAMS + VALID)
def test_static_frames_keep_behavior(source: str) -> None:
    program, before = compiled(
        source, Options(memory=("cell1",), memory_keeps_object=True), stack="bank1"
    )
    assert static_run(program) == before


@pytest.mark.parametrize("source", PROGRAMS + VALID)
def test_keyed_stack_keeps_behavior_or_overflows(source: str) -> None:
    # A keyed stack has 22 slots in the seeded table: deep recursion stops.
    program, before = compiled(source)
    after = static_run(program)
    if after != before:
        assert after.ending == "stop"
        assert after.overflow
        assert before.printed[: len(after.printed)] == after.printed


def test_missing_saves_are_caught() -> None:
    program, before = compiled(FIB, Options(memory_keeps_object=True), stack="bank1")
    for f in program.functions.values():
        for b in f.blocks:
            b.instrs = [i for i in b.instrs if not isinstance(i, (Save, Restore))]
    assert static_run(program) != before


# The call graph (§2).


def test_call_graph_finds_cycles() -> None:
    program = lower_source(
        "func a(n: number) -> number { if n > 0 then { b(n - 1) } else { 0 } } "
        "func b(n: number) -> number { a(n) + c() } func c() -> number { 1 } "
        "func d(n: number) -> number { d(n) } print(a(3) + d(1));"
    )
    g = call_graph(program)
    assert g.recursive == {"a", "b", "d"}
    assert g.same_cycle("a", "b")
    assert not g.same_cycle("b", "c")
    assert g.postorder.index("c") < g.postorder.index("b")


# Inlining (§3, C2).


def test_single_call_site_is_inlined() -> None:
    program = lower_source("func sq(x: number) -> number { x * x } print(sq(3));")
    optimize(program)
    assert inline_calls(program)
    assert "sq" not in program.functions
    optimize(program)
    assert "print(9)" in print_function(program.main)


def test_large_function_called_often_is_kept() -> None:
    body = " ".join(f"print(x + {k});" for k in range(10))
    program = lower_source(
        f"func big(x: number) {{ {body} }} big(1); big(2); big(3); big(4);"
    )
    optimize(program)
    assert not inline_calls(program)
    assert "big" in program.functions


def test_inline_functions_are_always_inlined() -> None:
    body = " ".join(f"print(x + {k});" for k in range(10))
    program = lower_source(
        f"inline func big(x: number) {{ {body} }} big(1); big(2); big(3); big(4);"
    )
    optimize(program)
    assert inline_calls(program)
    assert not program.functions


def test_local_arrays_are_not_inlined_into_recursion() -> None:
    program, before = compiled(
        "func get(i: number) -> number { let a = [10, 20, 30]; a[i] } "
        "func rec(n: number) -> number { if n <= 0 then { 0 } else "
        "{ get(n % 3) + rec(n - 1) } } print(rec(5));"
    )
    assert "get" in program.functions
    assert static_run(program) == before


def test_mutual_recursion_saves_across_functions() -> None:
    program, before = compiled(
        "func a(n: number) -> number { if n > 0 then { 1 + b(n - 1) } else { 0 } } "
        "func b(n: number) -> number { 2 + a(n) } print(a(4));",
        Options(memory_keeps_object=True),
        stack="bank1",
    )
    assert any(
        isinstance(i, Save)
        for f in program.functions.values()
        for b in f.blocks
        for i in b.instrs
    )
    assert static_run(program) == before


WALK = (
    "func walk(n: number) -> number { let mut a = [n, n * 2, n * 3]; "
    "if n <= 0 then { 0 } else { let r = walk(n - 1); a[n % 3] += r; "
    "a[0] + a[1] + a[2] } } print(walk(4));"
)


def test_local_arrays_of_recursive_functions_are_saved() -> None:
    program, before = compiled(
        WALK, Options(memory=("cell1",), memory_keeps_object=True), stack="bank1"
    )
    saves = [
        i
        for b in program.functions["walk"].blocks
        for i in b.instrs
        if isinstance(i, Save)
    ]
    assert [len(s.arrays) for s in saves] == [1]
    assert saves[0].slots == 1 + 3 + 1  # n, the array, the return address
    assert static_run(program) == before
    for s in saves:
        s.arrays = []
    for b in program.functions["walk"].blocks:
        for i in b.instrs:
            if isinstance(i, Restore):
                i.arrays = []
    assert static_run(program) != before


def test_recursive_call_cant_take_a_local_array() -> None:
    program = lower_source(
        "func f(a: &mut Array<number, 2>, n: number) { if n > 0 then { "
        "let mut b = [n, n]; f(&mut b, n - 1); a[0] = b[0] + b[1]; } } "
        "let mut x = [0, 0]; f(&mut x, 3); print(x[0]);"
    )
    optimize(program)
    prepare_calls(program)
    with pytest.raises(StorageError):
        select_storage(program)
        plan_calls(program)


def test_recursive_functions_are_not_inlined() -> None:
    program = lower_source(FIB)
    optimize(program)
    inline_calls(program)
    assert "fib" in program.functions


def test_inlined_arrays_are_the_callers() -> None:
    program, before = compiled(
        "func bump(a: &mut Array<number, 2>, i: number) { a[i] += 1; } "
        "func f(i: number) -> number { i } let mut x = [1, 2]; "
        "bump(&mut x, f(1)); print(x[1]);"
    )
    assert not program.functions
    assert run(program) == before


# Recursive tail calls (§4, C3).


def test_tail_self_call_becomes_a_loop() -> None:
    program = lower_source(
        "func gcd(a: number, b: number) -> number "
        "{ if b == 0 then { a } else { gcd(b, a % b) } } print(gcd(48, 18));"
    )
    optimize(program)
    assert tail_loops(program.functions["gcd"])
    optimize(program, check=True)
    assert "call" not in print_function(program.functions["gcd"])
    assert "gcd" not in call_graph(program).recursive
    assert run(program).printed == ["6"]


def test_swapped_array_arguments_stay_a_call() -> None:
    program = lower_source(
        "func f(a: &Array<number, 2>, b: &Array<number, 2>, n: number) -> number "
        "{ if n > 0 then { f(b, a, n - 1) } else { a[0] } } "
        "let x = [1, 2]; let y = [3, 4]; print(f(&x, &y, 3));"
    )
    optimize(program)
    assert not tail_loops(program.functions["f"])


def test_tail_call_with_mut_reference() -> None:
    program = lower_source(
        "func count(n: number, acc: &mut number) { if n > 0 then { *acc += n; "
        "count(n - 1, acc); } } let mut t = 0; count(4, &mut t); print(t);"
    )
    optimize(program)
    assert tail_loops(program.functions["count"])
    optimize(program, check=True)
    assert run(program).printed == ["10"]


# Planning (§5, §6).


def test_fib_saves_only_live_values() -> None:
    program, _ = compiled(FIB, Options(memory_keeps_object=True), stack="bank1")
    text = print_function(program.functions["fib"])
    assert "[stack]" in text
    assert text.count("save") == 2
    assert "save n.0, @ret" in text
    assert "save v2, @ret" in text
    assert program.stack is not None
    assert program.stack.layout == Memory("bank1", 0)


UNCHANGED = (
    "func walk(n: number, m: number, limit: number) -> number { if n >= limit "
    "then { 0 } else { (walk(n + 1, m, limit) * 3 + n) % m } } "
    "print(walk(0, 1000, 8));"
)


def test_parameters_passed_on_unchanged_are_not_saved() -> None:
    # `m` is live after the call, but every call passes it on as it came
    # (CALLS.md C9).
    program, before = compiled(UNCHANGED, Options(memory_keeps_object=True), "bank1")
    walk = program.functions["walk"]
    assert [p.hint for p in walk.unchanged_params] == ["m", "limit"]
    text = print_function(walk)
    assert "save n.0, @ret" in text
    assert text.count("save") == 1
    assert before.printed == ["324"]
    assert static_run(program).printed == ["324"]


def test_unchanged_parameters_follow_their_position_through_a_cycle() -> None:
    # `m` is f's second parameter and g's first; `k` changes on the way.
    program, before = compiled(
        "func f(k: number, m: number) -> number { if k <= 0 then { 1 } else "
        "{ (g(m, k) * 2 + k) % m } } "
        "func g(m: number, k: number) -> number { (f(k - 1, m) + m) % 97 } "
        "print(f(6, 1000));",
        Options(memory_keeps_object=True),
        "bank1",
    )
    f, g = program.functions["f"], program.functions["g"]
    assert [p.hint for p in f.unchanged_params] == ["m"]
    assert [p.hint for p in g.unchanged_params] == ["m"]
    assert "save k.0, @ret" in print_function(f)
    assert "save @ret" in print_function(g)
    # g's `m` is dead after its last use, where naming would give its slot
    # to another value: it must keep it, or the caller's `m` is overwritten.
    assert before.printed == ["84"]
    assert static_run(program).printed == ["84"]


def test_swapped_parameters_are_still_saved() -> None:
    program, before = compiled(
        "func h(a: number, b: number, n: number) -> number { if n <= 0 then "
        "{ a * 10 + b } else { h(b, a, n - 1) * 100 + a * 10 + b } } print(h(1, 2, 3));",
        Options(memory_keeps_object=True),
        "bank1",
    )
    h = program.functions["h"]
    assert h.unchanged_params == []
    assert "save a.0, b.1, @ret" in print_function(h)
    assert static_run(program).printed == before.printed == ["21122112"]


def test_non_recursive_calls_are_by_address_and_save_nothing() -> None:
    body = " ".join(f"print(x + {k});" for k in range(10))
    program, _ = compiled(f"func big(x: number) {{ {body} }} big(1); big(2); big(3);")
    assert program.functions["big"].strategy == "address"
    assert program.stack is None


def test_mutual_tail_calls_are_marked_and_save_nothing() -> None:
    program, before = compiled(
        "func even(n: number) -> bool { if n == 0 then { true } else { odd(n - 1) } } "
        "func odd(n: number) -> bool { if n == 0 then { false } else { even(n - 1) } } "
        "print(even(10)); print(even(7));"
    )
    inner = [c for c in calls_in(program) if c.function in ("even", "odd")]
    tails = [c for c in inner if c.tail]
    assert len(tails) >= 1
    assert program.stack is None or all(
        not isinstance(i, Save)
        for f in program.functions.values()
        for b in f.blocks
        for i in b.instrs
    )
    assert static_run(program) == before


def saves_checked(program: Program) -> list[bool]:
    return [
        i.checked
        for f in program.functions.values()
        for b in f.blocks
        for i in b.instrs
        if isinstance(i, Save)
    ]


@pytest.mark.parametrize(
    ("calls", "stack", "checked"),
    [
        # Each frame saves only the return address. The bound counts
        # depth(n) as n + 1 frames, one more than it is.
        ("print(depth(261));", None, False),  # 262 slots fit the 262 of `block`
        ("print(depth(262));", None, True),
        # In memory, returns live on the stack: the outermost call pushes one
        # more (CALLS.md C5).
        ("print(depth(62));", "cell1", False),  # 63 + 1 fit the 64 of cell1
        ("print(depth(63));", "cell1", True),
        ("print(depth(@tick));", "cell1", True),  # no bound on the argument
    ],
)
def test_bounded_recursion_needs_no_overflow_check(
    calls: str, stack: str | None, checked: bool
) -> None:
    source = (
        "func depth(n: number) -> number { if n <= 0 then { 0 } else "
        "{ 1 + depth(n - 1) } } " + calls
    )
    program, before = compiled(source, Options(memory_keeps_object=True), stack)
    assert set(saves_checked(program)) == {checked}
    assert static_run(program) == before  # an unchecked save asserts it fits


def test_fib_fits_a_keyed_stack_unchecked() -> None:
    program, before = compiled(FIB)
    assert saves_checked(program) == [False, False]
    assert static_run(program) == before


def test_a_proved_keyed_stack_declares_only_what_it_needs() -> None:
    program, before = compiled(FIB)
    assert program.stack is not None and program.storage is not None
    assert isinstance(program.stack.layout, Keyed)
    category = program.storage.content[program.stack.layout.category]
    assert program.stack.capacity < len(category)
    assert len(program.storage.declared) == program.stack.capacity
    assert static_run(program) == before


def test_no_bound_when_the_argument_can_grow() -> None:
    program, _ = compiled(
        "func up(n: number) -> number { if n >= 5 then { 0 } else "
        "{ 1 + up(n + 1) } } print(up(3));",
        Options(memory_keeps_object=True),
        "bank1",
    )
    assert saves_checked(program) == [True]


def test_stack_is_keyed_when_a_saved_value_may_be_null() -> None:
    # Memory that holds numbers only, as before build 160.
    program, _ = compiled(FIB, Options(memory_keeps_object=False), stack="bank1")
    assert program.stack is not None
    assert isinstance(program.stack.layout, Keyed)


def test_deep_recursion_overflows_and_stops() -> None:
    program, before = compiled(
        "func depth(n: number) -> number { if n <= 0 then { 0 } else "
        "{ 1 + depth(n - 1) } } print(depth(3)); print(depth(300));"
    )
    assert before.printed == ["3", "300"]
    after = static_run(program)
    assert after.printed == ["3"]
    assert after.ending == "stop"
    assert after.overflow


def test_no_stack_available_names_the_functions() -> None:
    source = (
        # One keyed array in each of the four categories.
        "let i = @tick; let mut a = [0; 3]; let mut b = [0; 3]; "
        "let mut c = [0; 3]; let mut d = [0; 3]; "
        "a[i] = 1; b[i] = 2; c[i] = 3; d[i] = 4; "
        "print(a[i - 1] + b[i + 1] + c[i + 2] + d[i + 3]); " + FIB
    )
    program = lower_source(source)
    optimize(program)
    prepare_calls(program)
    select_storage(program, Options(prefer="keyed"))
    with pytest.raises(StorageError, match="recursive functions fib need a stack"):
        plan_calls(program)


def test_stack_block_cant_hold_arrays_too() -> None:
    program = lower_source(
        "let i = @tick; let mut a = [0; 3]; a[i] = 1; print(a[i + 1]); " + FIB
    )
    optimize(program)
    prepare_calls(program)
    select_storage(program, Options(memory=("cell1",), memory_keeps_object=True))
    with pytest.raises(StorageError, match="also used for arrays"):
        plan_calls(program, "cell1")
