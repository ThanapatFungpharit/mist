"""Storage selection (STORAGE.md)."""

import re
import textwrap

import pytest
from test_behavior import PROGRAMS
from test_ir import VALID

from mist.ir import IRError, lower_source, print_function, verify
from mist.ir.interp import Outcome, run
from mist.ir.nodes import (
    ELEM_REF,
    Array,
    Const,
    CopyArray,
    Elem,
    Keyed,
    Memory,
    Operand,
    Program,
    Scalar,
    TextRead,
    Value,
)
from mist.opt import optimize
from mist.semantics.types import NUMBER
from mist.storage import Options, StorageError, load, select_storage
from mist.storage.moves import eliminate_moves
from mist.storage.names import Names

DEFAULT = Options()


def planned_storage(program: Program, options: Options) -> None:
    """Storage selection, then call planning: a recursive function's local
    arrays live in storage shared by its activations, so they need the
    saves of call planning (CALLS.md §6)."""
    from mist.calls import plan_calls

    select_storage(program, options)
    plan_calls(program)


def same_or_overflow(after: Outcome, before: Outcome) -> bool:
    """The same behavior, or a stop on a full stack after the same output: a
    keyed stack has few slots (CALLS.md C6)."""
    if after == before:
        return True
    return after.overflow and before.printed[: len(after.printed)] == after.printed


def selected(
    source: str, options: Options = DEFAULT, name: str = "main"
) -> tuple[Program, str, dict[str, Array]]:
    """The program after selection, the text of function ``name``, and its
    arrays by source name, found before the ``elem``s are rewritten."""
    program = lower_source(source)
    optimize(program, check=True)
    found = arrays(program)
    select_storage(program, options)
    verify(program)
    f = program.main if name == "main" else program.functions[name]
    return program, print_function(f), found


def arrays(program: Program) -> dict[str, Array]:
    found: dict[str, Array] = {}
    for f in [*program.functions.values(), program.main]:
        for p in f.params:
            if isinstance(p, Array):
                found[p.hint] = p
        for b in f.blocks:
            for i in b.instrs:
                for a in (
                    getattr(i, "array", None),
                    getattr(i, "dest", None),
                    getattr(i, "src", None),
                ):
                    if isinstance(a, Array) and a.hint:
                        found.setdefault(a.hint, a)
    return found


def golden(text: str) -> str:
    return textwrap.dedent(text).strip()


DYNAMIC = "func f(i: number) -> number { i } "


# Behavior is kept, whatever the strategy (M3–M5).

CONFIGS = [
    Options(),
    Options(memory=("cell1", "bank1")),
    Options(prefer="scalar"),
    Options(memory=("cell1", "bank1"), prefer="memory"),
    Options(prefer="keyed"),
    # Every bool array packed: its words keyed, then in memory.
    Options(pack=True),
    Options(memory=("bank1",), pack=True),
    # Experimental tables (STORAGE.md §5.7), wherever they are possible.
    Options(tables="both", prefer="table"),
    Options(tables="both", prefer="hybrid"),
]


@pytest.mark.parametrize(
    "options", CONFIGS, ids=lambda o: f"{o.prefer}-{len(o.memory)}"
)
@pytest.mark.parametrize("source", PROGRAMS + VALID)
def test_storage_keeps_behavior(source: str, options: Options) -> None:
    program = lower_source(source)
    before = run(program)
    optimize(program, check=True)
    planned_storage(program, options)
    verify(program)
    assert same_or_overflow(run(program), before)


# Content tables (M5).


def test_content_table() -> None:
    table = load()
    assert table.version == "v8"
    assert table.confirmed  # read in game (STORAGE.md §8.1)
    assert table.categories["item"][:3] == ("copper", "lead", "metaglass")
    assert table.categories["liquid"][:3] == ("water", "slag", "oil")
    sizes = {c: len(n) for c, n in table.categories.items()}
    assert sizes == {"item": 20, "liquid": 11, "block": 262, "unit": 56}
    assert table.categories["unit"][21] == "poly"
    assert table.categories["block"][-1] == "target-dummy"
    assert "copper" in table.names()
    assert not load("146").confirmed


def test_unknown_game_version() -> None:
    with pytest.raises(ValueError, match="no content table for game version"):
        load("0")


# Moves (M1).


def test_whole_array_move_is_merged() -> None:
    program = lower_source(
        "let a = [1, 2, 3]; let mut b = a; b[0] = 9; print(b[0] + b[1]);"
    )
    main = program.main
    assert any(isinstance(i, CopyArray) for b in main.blocks for i in b.instrs)
    before = run(program)
    assert eliminate_moves(main)
    assert not any(isinstance(i, CopyArray) for b in main.blocks for i in b.instrs)
    assert run(program) == before


def test_sub_array_copy_is_retargeted() -> None:
    program = lower_source(
        DYNAMIC
        + "let mut g = [[1, 2], [3, 4]]; let i = f(1); g[i] = [5, 6]; print(g[1][0]);"
    )
    optimize(program)
    before = run(program)
    eliminate_moves(program.main)
    text = print_function(program.main)
    assert "copy_array" not in text
    assert re.search(r"elem g\.a\d+\[i\.\d+, 0\]", text)
    assert run(program) == before


# Choosing a strategy (M6).


def test_constant_indices_are_scalarized() -> None:
    _program, text, found = selected(
        "func bump(a: &mut Array<number, 3>) { a[0] += 1; a[2] += 1; } "
        "let mut a = [1, 2, 3]; bump(&mut a); bump(&mut a); print(a[0] + a[2]);"
    )
    assert isinstance(found["a"].layout, Scalar)
    assert "slot a.a0, 2" in text
    assert "elem" not in text


def test_memory_is_used_when_given() -> None:
    _program, text, found = selected(
        DYNAMIC + "let mut a = [0; 3]; a[f(1)] = 5; print(a[f(2)]);",
        Options(memory=("cell1",)),
    )
    assert found["a"].layout == Memory("cell1", 0)
    assert "address cell1" in text


def test_keyed_without_memory() -> None:
    _program, text, found = selected(
        DYNAMIC + "let mut a = [0; 3]; a[f(1)] = 5; print(a[f(2)]);"
    )
    assert isinstance(found["a"].layout, Keyed)
    assert 'key "graphite-press"' in text  # a[0] = 0: block is the largest
    assert "mindustry lookup(" in text
    assert "mindustry sensor(" in text


@pytest.mark.parametrize("keeps", [False, True])
def test_value_that_may_be_null_goes_in_memory_only_if_it_keeps_object(
    keeps: bool,
) -> None:
    _program, _, found = selected(
        DYNAMIC + "let mut a = [0; 3]; a[f(1)] = 1 / f(0); print(a[f(1)]);",
        Options(memory=("cell1",), memory_keeps_object=keeps),
    )
    assert isinstance(found["a"].layout, Memory if keeps else Keyed)


@pytest.mark.parametrize("keeps", [False, True])
def test_strings_go_in_memory_only_if_it_keeps_any_value(keeps: bool) -> None:
    source = (
        DYNAMIC + 'let mut s = ["a", "b", "c"]; s[f(1)] = "z"; print(s[f(1)]); '
        "print(s[f(2)]);"
    )
    options = Options(memory=("cell1",), memory_keeps_object=keeps)
    program, _, found = selected(source, options)
    assert isinstance(found["s"].layout, Memory if keeps else Keyed)
    before = run(lower_source(source))
    assert run(program) == before


def test_bools_and_enums_go_in_memory() -> None:
    _program, _, found = selected(
        DYNAMIC + "enum E { A, B } let mut e = [E::A; 2]; let mut b = [true; 2]; "
        "e[f(1)] = E::B; b[f(0)] = false; print(e[f(1)] == E::B); print(b[f(0)]);",
        Options(memory=("cell1",)),
    )
    layouts = {a.layout for a in found.values()}
    assert layouts == {Memory("cell1", 0), Memory("cell1", 2)}


def test_memory_is_packed_and_overflows_to_keys() -> None:
    _program, _, found = selected(
        DYNAMIC + "let mut a = [0; 40]; let mut b = [1; 20]; let mut c = [2; 10]; "
        "a[f(1)] = 1; b[f(1)] = 2; c[f(1)] = 3; print(a[f(1)] + b[f(1)] + c[f(1)]);",
        Options(memory=("cell1",)),
    )
    assert found["a"].layout == Memory("cell1", 0)
    assert found["b"].layout == Memory("cell1", 40)
    assert isinstance(found["c"].layout, Keyed)


def test_keyed_arrays_share_a_category_when_they_run_out() -> None:
    program, _, found = selected(
        # Only `block` (262 names) holds 100: a and b share it.
        DYNAMIC + "let mut a = [1; 100]; let mut b = [2; 100]; let mut c = [3; 50]; "
        "let i = f(3); a[i] = 10; b[i] = 20; c[i] = 30; print(a[f(0)] + b[f(1)] + c[f(2)]);"
    )
    layouts = sorted(
        (a.layout for a in found.values() if isinstance(a.layout, Keyed)),
        key=lambda k: (k.category, k.base),
    )
    assert layouts == [Keyed("block"), Keyed("block", 100), Keyed("unit")]
    assert program.storage is not None
    assert len(program.storage.declared) == 250


SHARED = """
    let x = @links;
    let mut a = [1; 130]; let mut b = [2; 130];
    for i in 0..3 do { a[(x + i) % 130] += i; }
    for i in 0..40 do { b[(x * i) % 130] += i; }
    print(a[(x + 1) % 130]); print(" "); print(b[(x * 2) % 130]);
"""


def test_the_array_used_most_has_base_0() -> None:
    _program, _, found = selected(SHARED)
    assert found["b"].layout == Keyed("block")
    assert found["a"].layout == Keyed("block", 130)


def test_arrays_of_different_sizes_fill_a_category() -> None:
    # 200 and 60 fit the 262 blocks together, though not twice 200; `unit`
    # is too small for 60.
    _program, _, found = selected(
        DYNAMIC + "let mut a = [1; 200]; let mut b = [2; 60]; let i = f(3); "
        "a[i] = 10; b[i] = 20; print(a[f(0)] + b[f(1)]);"
    )
    layouts = [found["a"].layout, found["b"].layout]
    assert sorted(x.base for x in layouts if isinstance(x, Keyed)) in (
        [0, 60],
        [0, 200],
    )
    assert {x.category for x in layouts if isinstance(x, Keyed)} == {"block"}


def test_an_unproven_index_off_base_0_reads_a_string() -> None:
    # One read gives the content index, truncated, and null past the ends.
    program, _, found = selected(
        DYNAMIC + "let mut a = [1; 130]; let mut b = [2; 130]; "
        "a[f(1)] = 3; b[f(2)] = 4; print(a[f(3)] + b[f(4)]);"
    )
    off = next(x for a in found.values() if isinstance(x := a.layout, Keyed) and x.base)
    reads = [
        i.codes
        for f in [program.main, *program.functions.values()]
        for b in f.blocks
        for i in b.instrs
        if isinstance(i, TextRead)
    ]
    assert reads == [tuple(range(off.base, off.base + 130))] * 2


def test_old_builds_add_the_base() -> None:
    program, _, found = selected(
        DYNAMIC + "let mut a = [1; 130]; let mut b = [2; 130]; "
        "a[f(1)] = 3; b[f(2)] = 4; print(a[f(3)] + b[f(4)]);",
        Options(memory_keeps_object=False),
    )
    assert any(isinstance(a.layout, Keyed) and a.layout.base for a in found.values())
    assert not any(
        isinstance(i, TextRead)
        for f in [program.main, *program.functions.values()]
        for b in f.blocks
        for i in b.instrs
    )


def test_array_that_is_only_checked_needs_no_storage() -> None:
    _program, text, _found = selected(
        "func f(i: number) { let mut a = [0; 30]; a[i] = 1; print(a[i]); } f(3);",
        name="f",
    )
    assert text == golden("""
        func f(i.0: number) -> () effects {
        b0:
          check i.0, 30
          mindustry print(1) writes
          return
        }
    """)


def test_index_is_truncated_unless_it_is_an_integer() -> None:
    # Combined with another index, a fractional index is truncated first.
    _, text, _ = selected(
        DYNAMIC
        + "let mut a = [[0, 0, 0], [0, 0, 0]]; a[f(1)][f(0)] = 5; print(a[f(1)][f(2)]);",
        Options(memory=("cell1",)),
    )
    assert "or " in text
    # Alone, it goes straight into `read`, `write` or `lookup`, which
    # truncate it the same way.
    for options in (Options(memory=("cell1",)), Options()):
        _, text, _ = selected(
            DYNAMIC + "let mut a = [0; 3]; a[f(1)] = 5; print(a[f(2)]);", options
        )
        assert "or " not in text
    _, text, _ = selected(
        "let mut a = [0; 4]; for i in 0..4 do { a[i] = i; } print(a[2]);",
        Options(memory=("cell1",)),
    )
    assert "or " not in text
    assert "check" not in text


@pytest.mark.parametrize(
    ("source", "options", "message"),
    [
        (
            (
                # Past the table fallback's 800 elements (STORAGE.md §5.7).
                "func f(i: number) { let mut a = [0; 300]; a[i] = 1; print(a[i]); } "
                "f(3); func g(i: number) -> number { let mut b = [0; 900]; b[i] = i; b[0] }"
            ),
            Options(),
            "no storage fits array 'b'.*more keys than a content category has",
        ),
        (
            "func g(i: number) -> number { let mut b = [0; 900]; b[i] = i; b[0] }",
            Options(memory=("cell1",)),
            "900 elements don't fit a memory block",
        ),
        (
            (
                "func f(a: &Array<number, 2>, b: &Array<number, 2>, n: number) -> number "
                "{ if n > 0 then { f(b, a, n - 1) } else { a[0] } } "
                "let x = [1, 2]; let y = [3, 4]; print(f(&x, &y, 3));"
            ),
            Options(),
            "'f' is recursive and is passed different arrays",
        ),
        ("print(1);", Options(memory=("switch1",)), "must start with 'cell'"),
    ],
)
def test_storage_errors(source: str, options: Options, message: str) -> None:
    program = lower_source(source)
    optimize(program)
    with pytest.raises(StorageError, match=message):
        select_storage(program, options)


# Arrays across calls (M2).


def test_parameter_with_one_argument_shares_its_layout() -> None:
    _program, text, found = selected(
        DYNAMIC + "func inc(a: &mut Array<number, 2>, i: number) { a[i] += 1; } "
        "let mut x = [1, 2]; inc(&mut x, f(0)); print(x[0]);"
    )
    assert found["a"].layout == found["x"].layout
    assert "copy_array" not in text


def test_parameter_with_several_arguments_copies_in_and_out() -> None:
    _, text, _ = selected(
        DYNAMIC + "func inc(a: &mut Array<number, 2>, i: number) { a[i] += 1; } "
        "let mut x = [1, 2]; let mut y = [3, 4]; inc(&mut x, f(0)); inc(&mut y, f(1)); "
        "print(x[0] + y[1]);"
    )
    assert len(re.findall(r"copy_array a\.a\d+\[\], [xy]\.", text)) == 2
    assert len(re.findall(r"copy_array [xy]\.a\d+\[\], a\.", text)) == 2


def test_read_only_parameter_isnt_copied_out() -> None:
    _, text, _ = selected(
        "func sum(a: &Array<number, 2>) -> number { a[0] + a[1] } "
        "let x = [1, 2]; let y = [5, 6]; print(sum(&x) + sum(&y));"
    )
    assert len(re.findall(r"copy_array a\.a\d+\[\], [xy]\.", text)) == 2
    assert not re.search(r"copy_array [xy]\.a\d+\[\], a\.", text)


# The IR after selection (M3).


def test_verifier_rejects_elem_after_selection() -> None:
    program, _, found = selected(
        DYNAMIC + "let mut a = [0; 3]; a[f(1)] = 5; print(a[f(2)]);"
    )
    program.main.blocks[0].instrs.insert(0, Elem(*_any_elem(found)))
    with pytest.raises(IRError, match="elem after storage selection"):
        verify(program)


def _any_elem(found: dict[str, Array]) -> tuple[Value, Array, list[Operand]]:
    a = found["a"]
    return Value(ELEM_REF), a, [Const(0, NUMBER)]


def test_selection_runs_once() -> None:
    program, _, _found = selected("print(1);")
    with pytest.raises(ValueError, match="already selected"):
        select_storage(program)


def test_undeclared_key_is_unreachable() -> None:
    # A write to a name the program doesn't declare is lost (DOCS §5.5).
    from mist.ir.nodes import ELEM_REF, Const, Key, Load, Mindustry, Store, Value
    from mist.ir.nodes import Effect as E
    from mist.semantics.types import NUMBER, STR

    program, _, _found = selected("print(1);")
    main = program.main
    e, x = Value(ELEM_REF), Value(NUMBER)
    main.blocks[0].instrs[:0] = [
        Key(e, Const("sand", STR)),
        Store(e, Const(7, NUMBER)),
        Load(x, e),
        Mindustry([], "print", [x], E.WRITES),
    ]
    assert run(program).printed == ["null", "1"]


# Names (M7).


def named(source: str, options: Options = DEFAULT) -> tuple[Program, Outcome, Names]:
    from mist.storage.names import name_values

    program = lower_source(source)
    before = run(program)
    optimize(program)
    planned_storage(program, options)
    return program, before, name_values(program)


@pytest.mark.parametrize(
    "options", CONFIGS, ids=lambda o: f"{o.prefer}-{len(o.memory)}"
)
@pytest.mark.parametrize(
    "source",
    [
        *PROGRAMS,
        *VALID,
        DYNAMIC + "let mut a = [0; 3]; let i = f(1); a[i] += 5; print(a[f(1)]);",
        DYNAMIC + "let mut a = [0, 1, 2]; let i = f(1); a[i] = a[f(2)] * 2 + a[i]; "
        "print(a[f(1)]);",
    ],
)
def test_values_keep_their_names_while_live(source: str, options: Options) -> None:
    # Each value lives in its named variable: a name shared by two values
    # that are live at once would change what the program prints.
    program, before, names = named(source, options)
    assert same_or_overflow(run(program, names=names.values), before)


def test_named_run_catches_a_bad_allocation() -> None:
    program, before, names = named(
        "func f(x: number, y: number) -> number { x - y } print(f(5, 2));"
    )
    bad = dict.fromkeys(names.values, "_same")
    assert run(program, names=bad) != before


def test_names_are_generated_and_reused() -> None:
    from mist.storage.content import load as load_table
    from mist.storage.names import color

    program, _, names = named(
        "func f(a: number) -> number { let b = a * 2; let c = b + 1; "
        "let d = c * c; d - 1 }"
    )
    content = load_table().names()
    for name in names.values.values():
        assert name.startswith("_v")
        assert name not in content
    # a, b, c, d and the result: never more than two live at once.
    assert len(set(color(program.functions["f"]).values())) <= 2


def test_functions_that_cant_be_active_together_share_names() -> None:
    from mist.ir.nodes import Value
    from mist.storage.names import name_values

    program = lower_source(
        "func a(x: number) { print(x * @tick); print(x); } "
        "func b(y: number) { print(y * @tick); print(y); } "
        "func c(z: number) { a(z); b(z + 1); a(z * @tick); b(z * 3); print(z * @tick); } "
        "c(1); c(@tick); a(4); b(@tick); a(5); b(6);"
    )
    optimize(program)
    select_storage(program)
    names = name_values(program).values

    def used(name: str) -> set[str]:
        f = program.functions[name]
        return {
            names[v]
            for b in f.blocks
            for i in b.instrs
            for v in [*i.defs(), *i.uses()]
            if isinstance(v, Value) and v in names
        } | {names[p] for p in f.params if isinstance(p, Value) and p in names}

    assert used("a") & used("b")  # siblings share
    assert not used("c") & (used("a") | used("b"))  # c is active during both


def test_loop_variables_share_their_parameter_names() -> None:
    from mist.storage.names import color

    program, _, _ = named(
        "func f(n: number) -> number { let mut s = 0; let mut i = 0; "
        "while i < n do { s += i; i += 1; } s }"
    )
    f = program.functions["f"]
    slots = color(f)
    header = next(b for b in f.blocks if b.params)
    latch = next(
        b
        for b in f.blocks
        if b.terminator is not None
        and any(e.target is header for e in b.terminator.edges())
        and b is not f.entry
    )
    assert latch.terminator is not None
    edge = next(e for e in latch.terminator.edges() if e.target is header)
    # The values passed around the loop take their parameters' slots: no
    # copy is needed on the back edge.
    for p, a in zip(header.params, edge.args, strict=True):
        assert isinstance(a, Value)
        assert slots[p] == slots[a]


def test_array_passed_on_through_a_parameter_shares_its_layout() -> None:
    # `get` receives `x` directly and `b`, which is `x` passed on by `twice`:
    # both are the same array, so nothing is copied (M2).
    program, _, found = selected(
        DYNAMIC + "func get(a: &Array<number, 4>, i: number) -> number "
        "{ a[i] * 2 + a[3 - i] } "
        "func twice(b: &Array<number, 4>, i: number) -> number "
        "{ get(b, i) + get(b, i + 1) + b[i] } "
        "let x = [1, 2, 3, 4]; print(get(&x, f(0)) + twice(&x, f(1)));"
    )
    assert found["a"].layout == found["b"].layout == found["x"].layout
    for f in [*program.functions.values(), program.main]:
        assert "copy_array" not in print_function(f)


def test_dominated_bounds_check_is_dropped() -> None:
    # One check of `p` against 5 covers both of its arrays, and `q`'s check
    # against 4 (for `c`) covers its later one against 5 (for `b`).
    _, text, _ = selected(
        DYNAMIC
        + "let mut a = [0; 5]; let mut b = [1, 2, 3, 4, 5]; let c = [7, 8, 9, 1]; "
        "let p = f(1); let q = f(2); a[p] = b[p] + c[q]; b[q] = a[p]; print(a[0] + b[1]);"
    )
    checks = re.findall(r"check (\w+)\.\d+, (\d+)", text)
    assert sorted(checks) == [("p", "5"), ("q", "4")]


def test_local_arrays_come_in_program_order() -> None:
    # An Array hashes by identity: ordered by a set or by id, arrays would
    # take names and lines by address, differently from run to run.
    from mist.storage.select import _local_arrays

    program = lower_source(
        "let mut a = [0; 4]; let mut b = [0; 4]; let mut c = [0; 4]; "
        "let i = @tick % 4; c[i] = 1; a[i] = 2; b[i] = 3; "
        "print(a[i] + b[i] + c[i]);"
    )
    assert [x.hint for x in _local_arrays(program.main)] == ["a", "b", "c"]


@pytest.mark.parametrize("k", [59, 60, 67])
def test_storage_never_depends_on_addresses(
    k: int, monkeypatch: pytest.MonkeyPatch
) -> None:
    # An Array hashes by its address, which changes from run to run: these
    # programs once compiled two ways in different processes. Reversing
    # ``id`` and scrambling the hash stand in for other addresses.
    import builtins

    from test_codegen import generate, planned

    from mist.storage import select

    before = generate(planned(PROGRAMS[k])).text
    monkeypatch.setattr(select, "id", lambda o: -builtins.id(o), raising=False)
    monkeypatch.setattr(Array, "__hash__", lambda a: builtins.id(a) * 2654435761 % 997)
    assert generate(planned(PROGRAMS[k])).text == before
