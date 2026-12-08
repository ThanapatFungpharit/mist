from enum import StrEnum


class RadarTarget(StrEnum):
    """Unit filters for ``radar`` and ``uradar``."""

    ANY = "any"
    ENEMY = "enemy"
    ALLY = "ally"
    PLAYER = "player"
    ATTACKER = "attacker"
    FLYING = "flying"
    BOSS = "boss"
    GROUND = "ground"


class RadarSort(StrEnum):
    """Sort keys for ``radar`` and ``uradar``."""

    DISTANCE = "distance"
    HEALTH = "health"
    SHIELD = "shield"
    ARMOR = "armor"
    MAX_HEALTH = "maxHealth"
