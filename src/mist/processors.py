"""Processor kinds, their speeds, and a program's allocation of processors
(CALLS.md C7, C8; DOCS §6.1).

``#[parallel(micro = 1, logic = 1, hyper = 1)]`` at the top of a file says
which processors the program may use. The entry program runs on one of the
fastest kind; the others are helpers, linked to it as ``processor<n>``.
"""

from __future__ import annotations

import re
from collections.abc import Iterable
from dataclasses import dataclass
from enum import StrEnum


class Kind(StrEnum):
    MICRO = "micro"
    LOGIC = "logic"
    HYPER = "hyper"


IPT: dict[Kind, int] = {Kind.MICRO: 2, Kind.LOGIC: 8, Kind.HYPER: 25}
"""Instructions each kind runs per tick (DOCS §6.1)."""

FASTEST_FIRST = (Kind.HYPER, Kind.LOGIC, Kind.MICRO)


@dataclass(frozen=True)
class Helper:
    """A helper processor: the name the entry processor links it under, and
    its kind."""

    name: str
    kind: Kind

    @property
    def ipt(self) -> int:
        return IPT[self.kind]


@dataclass(frozen=True)
class Allocation:
    """How many processors of each kind the program may use, the one that
    runs the entry program included (CALLS.md C8)."""

    micro: int = 0
    logic: int = 0
    hyper: int = 0

    def count(self, kind: Kind) -> int:
        return {Kind.MICRO: self.micro, Kind.LOGIC: self.logic, Kind.HYPER: self.hyper}[
            kind
        ]

    @property
    def total(self) -> int:
        return self.micro + self.logic + self.hyper

    @property
    def main(self) -> Kind:
        """The kind that runs the entry program: the fastest given."""
        for kind in FASTEST_FIRST:
            if self.count(kind):
                return kind
        raise ValueError("an allocation has at least one processor")

    def helpers(self, links: Iterable[str] = ()) -> tuple[Helper, ...]:
        """The helpers, fastest first, named ``processor<n>`` in the order
        they must be linked, numbered after any processor the program links
        itself (MINDUSTRY.md W1): the game names a processor of any kind
        ``processor<n>``, with the lowest free ``n``, as it is linked."""
        taken = [int(m[1]) for x in links if (m := _PROCESSOR.fullmatch(x))]
        n = max(taken, default=0)
        out: list[Helper] = []
        for kind in FASTEST_FIRST:
            count = self.count(kind) - (1 if kind == self.main else 0)
            for _ in range(count):
                n += 1
                out.append(Helper(f"processor{n}", kind))
        return tuple(out)


_PROCESSOR = re.compile(r"processor(\d+)")
