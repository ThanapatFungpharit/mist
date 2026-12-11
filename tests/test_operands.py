from typing import Any, cast

import pytest

from mist.instructions.operands import (
    COUNTER,
    THIS,
    BlockType,
    Building,
    Builtin,
    Content,
    Item,
    Label,
    Liquid,
    String,
    Team,
    UnitType,
    Value,
    Var,
    serialize,
    serialize_address,
    serialize_dest,
    serialize_memory_address,
    serialize_target,
)


@pytest.mark.parametrize(
    ("value", "expected"),
    [
        (0, "0"),
        (-3, "-3"),
        (1.5, "1.5"),
        (2.0, "2"),
        (-0.25, "-0.25"),
        (1e-7, "0.0000001"),
        (2.0**60, "1152921504606847000"),  # read as a long, then exactly 2^60
        (0.9452706955539223, "0.94527069555392229"),  # the shortest reads 1 ulp off
        (True, "true"),
        (False, "false"),
        (None, "null"),
        (Var("x"), "x"),
        (Building("cell1"), "cell1"),
        (THIS, "@this"),
        (COUNTER, "@counter"),
        (Item("copper"), "@copper"),
        (Liquid("water"), "@water"),
        (UnitType("poly"), "@poly"),
        (BlockType("large-logic-display"), "@large-logic-display"),
        (Team("sharded"), "@sharded"),
        (String("hi"), '"hi"'),
        (String(""), '""'),
        (String("a\nb"), '"a\\nb"'),
        (String("{0} #; x"), '"{0} #; x"'),
        (String('say "hi"'), '"say \\"hi\\""'),
    ],
)
def test_serialize(value: Value, expected: str) -> None:
    assert serialize(value) == expected


# 1e20 is past a long, so the game reads its digits as a variable name.
@pytest.mark.parametrize("value", [float("nan"), float("inf"), float("-inf"), 1e20])
def test_non_finite_numbers_rejected(value: float) -> None:
    with pytest.raises(ValueError):
        serialize(value)


@pytest.mark.parametrize("value", ["x", b"x", object(), [1], Label("l")])
def test_unsupported_operands_rejected(value: object) -> None:
    with pytest.raises(TypeError):
        serialize(cast(Any, value))


@pytest.mark.parametrize(
    "name",
    ["", "1x", "@x", "a b", "a;b", "a#b", 'a"b', "true", "false", "null", "x:"],
)
def test_invalid_variable_names(name: str) -> None:
    with pytest.raises(ValueError):
        Var(name)


def test_non_string_variable_name() -> None:
    with pytest.raises(TypeError):
        Var(cast(Any, 3))


def test_string_escapes_confirmed_in_game() -> None:
    """`set result "f\\"\\\\."` was verified in game."""
    assert String('f"\\.').to_mlog() == '"f\\"\\\\."'


@pytest.mark.parametrize(
    ("text", "expected"),
    [
        ("C:\\path", '"C:\\\\path"'),
        ("a\\", '"a\\\\"'),
        ("\\n", '"\\\\n"'),
        ('x\\"', '"x\\\\\\""'),
    ],
)
def test_string_backslashes_escaped(text: str, expected: str) -> None:
    assert String(text).to_mlog() == expected


@pytest.mark.parametrize("name", ["Copper", "", "@copper", "a b"])
def test_invalid_content_names(name: str) -> None:
    with pytest.raises(ValueError):
        Item(name)


def test_abstract_content_rejected() -> None:
    with pytest.raises(TypeError):
        Content("copper")


def test_content_equality_is_by_type() -> None:
    assert Item("copper") == Item("copper")
    other: object = BlockType("copper")
    assert Item("copper") != other


def test_builtin_equality_ignores_writable() -> None:
    assert Builtin("this") == THIS


def test_dest() -> None:
    assert serialize_dest(Var("x")) == "x"
    assert serialize_dest(COUNTER) == "@counter"
    for bad in (THIS, Building("cell1"), 3, String("x"), Item("copper")):
        with pytest.raises(TypeError):
            serialize_dest(cast(Any, bad))


def test_memory_target() -> None:
    assert serialize_target(Building("cell1")) == "cell1"
    assert serialize_target(Var("mem")) == "mem"
    assert serialize_target(THIS) == "@this"
    for bad in (COUNTER, 1, String("cell1"), Item("copper")):
        with pytest.raises(TypeError):
            serialize_target(cast(Any, bad))


def test_memory_address() -> None:
    cell = Building("cell1")
    assert serialize_memory_address(cell, 5) == "5"
    assert serialize_memory_address(cell, Var("i")) == "i"
    assert serialize_memory_address(THIS, String("k")) == '"k"'
    assert serialize_memory_address(THIS, Var("k")) == "k"
    with pytest.raises(TypeError):
        serialize_memory_address(THIS, 0)
    with pytest.raises(TypeError):
        serialize_memory_address(cell, True)
    with pytest.raises(TypeError):
        serialize_memory_address(cell, cast(Any, Item("copper")))


def test_jump_address() -> None:
    assert serialize_address(0) == "0"
    assert serialize_address(Label("loop")) == "loop"
    with pytest.raises(ValueError):
        serialize_address(-1)
    for bad in (True, 1.5, Var("x"), "loop"):
        with pytest.raises(TypeError):
            serialize_address(cast(Any, bad))
