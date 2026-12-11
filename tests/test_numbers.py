"""Number literals as the game reads them (mist.numbers, OPTIMIZER-RESEARCH C1)."""

import math
import random
from itertools import repeat

import pytest

from mist.numbers import game_value, literal_value, representable, spell


@pytest.mark.parametrize(
    ("text", "value"),
    [
        ("0.1", 0.1),
        ("0.30000000000000004", 0.1 + 0.2),
        ("0.3333333333333333", 1 / 3),  # these three were confirmed in game
        ("-2.5", -2.5),
        ("7", 7.0),
        ("3.", 3.0),
        # Not correctly rounded: the numerator passes 2^53 before dividing.
        ("0.9452706955539223", 0.9452706955539224),
        # Fractional digits past the 18th are ignored.
        ("0.1234567890123456789999", 0.123456789012345678),
    ],
)
def test_game_value(text: str, value: float) -> None:
    assert game_value(text) == value


@pytest.mark.parametrize("text", ["", "-", "1.2.3", "1e5", "x", "1.5x"])
def test_not_a_plain_decimal(text: str) -> None:
    assert game_value(text) is None


def test_every_spelling_reads_back_exactly() -> None:
    rng = random.Random(3)
    spelled = 0
    for _ in repeat(None, 3000):
        x = rng.random() * 10 ** rng.randint(-6, 12)
        text = spell(x)
        if text is not None:
            spelled += 1
            assert game_value(text) == x
            assert "e" not in text
    assert spelled > 2000  # most values have an exact spelling


def test_a_value_without_a_spelling_is_not_representable() -> None:
    rng = random.Random(5)
    missing = [
        x for x in (rng.random() for _ in repeat(None, 2000)) if spell(x) is None
    ]
    assert missing
    assert not any(representable(x) for x in missing)


def test_literal_value_is_what_the_game_reads() -> None:
    assert literal_value("0.9452706955539223") == 0.9452706955539224
    assert literal_value("1.5e3") == 1500.0
    assert literal_value("1e400") == math.inf  # unreadable: the nearest double


def test_folding_never_produces_an_unwritable_constant() -> None:
    from mist.opt.fold import number

    rng = random.Random(9)
    for _ in repeat(None, 500):
        x = rng.random()
        c = number(x)
        assert (c is not None) == representable(x)
