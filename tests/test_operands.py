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
def test_serialize(value, expected):
    assert serialize(value) == expected


# 1e20 is past a long, so the game reads its digits as a variable name.
@pytest.mark.parametrize("value", [float("nan"), float("inf"), float("-inf"), 1e20])
def test_non_finite_numbers_rejected(value):
    with pytest.raises(ValueError):
        serialize(value)


@pytest.mark.parametrize("value", ["x", b"x", object(), [1], Label("l")])
def test_unsupported_operands_rejected(value):
    with pytest.raises(TypeError):
        serialize(value)


@pytest.mark.parametrize(
    "name",
    ["", "1x", "@x", "a b", "a;b", "a#b", 'a"b', "true", "false", "null", "x:"],
)
def test_invalid_variable_names(name):
    with pytest.raises(ValueError):
        Var(name)


def test_non_string_variable_name():
    with pytest.raises(TypeError):
        Var(3)


def test_string_escapes_confirmed_in_game():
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
def test_string_backslashes_escaped(text, expected):
    assert String(text).to_mlog() == expected


@pytest.mark.parametrize("name", ["Copper", "", "@copper", "a b"])
def test_invalid_content_names(name):
    with pytest.raises(ValueError):
        Item(name)


def test_abstract_content_rejected():
    with pytest.raises(TypeError):
        Content("copper")


def test_content_equality_is_by_type():
    assert Item("copper") == Item("copper")
    assert Item("copper") != BlockType("copper")


def test_builtin_equality_ignores_writable():
    assert Builtin("this") == THIS


def test_dest():
    assert serialize_dest(Var("x")) == "x"
    assert serialize_dest(COUNTER) == "@counter"
    for bad in (THIS, Building("cell1"), 3, String("x"), Item("copper")):
        with pytest.raises(TypeError):
            serialize_dest(bad)


def test_memory_target():
    assert serialize_target(Building("cell1")) == "cell1"
    assert serialize_target(Var("mem")) == "mem"
    assert serialize_target(THIS) == "@this"
    for bad in (COUNTER, 1, String("cell1"), Item("copper")):
        with pytest.raises(TypeError):
            serialize_target(bad)


def test_memory_address():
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
        serialize_memory_address(cell, Item("copper"))


def test_jump_address():
    assert serialize_address(0) == "0"
    assert serialize_address(Label("loop")) == "loop"
    with pytest.raises(ValueError):
        serialize_address(-1)
    for bad in (True, 1.5, Var("x"), "loop"):
        with pytest.raises(TypeError):
            serialize_address(bad)
