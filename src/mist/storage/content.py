"""Content tables: the names ``lookup`` + ``sensor @name`` give for each index
of a category, per game version (STORAGE.md M5, DOCS §5.5)."""

from __future__ import annotations

import json
from dataclasses import dataclass
from importlib import resources

DEFAULT_VERSION = "146"
CATEGORIES = ("item", "liquid", "block", "unit")


@dataclass(frozen=True)
class ContentTable:
    version: str
    categories: dict[str, tuple[str, ...]]
    """The names of each category with a table, in ``lookup`` order."""
    confirmed: bool
    """Whether the order and names were checked in game (STORAGE.md §8.1)."""

    def names(self) -> frozenset[str]:
        """Every content name of every category: none may be a generated
        variable name (STORAGE.md M7)."""
        return frozenset(n for names in self.categories.values() for n in names)


def versions() -> list[str]:
    folder = resources.files("mist.storage") / "content"
    return sorted(
        p.name.removesuffix(".json")
        for p in folder.iterdir()
        if p.name.endswith(".json")
    )


def load(version: str = DEFAULT_VERSION) -> ContentTable:
    """The content table of a game version."""
    path = resources.files("mist.storage") / "content" / f"{version}.json"
    if not path.is_file():
        raise ValueError(
            f"no content table for game version '{version}'; known: {', '.join(versions())}"
        )
    data = json.loads(path.read_text())
    categories = {c: tuple(data[c]) for c in CATEGORIES if c in data}
    return ContentTable(str(data["version"]), categories, bool(data["confirmed"]))
