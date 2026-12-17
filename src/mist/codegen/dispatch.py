"""Tests of one value that become one ``read @counter`` (CODEGEN.md G4).

A ``match``, or an ``if`` chain, tests one value against constants, one
``jump`` a test. On build 160, ``read @counter "<lines>" x`` goes straight
to the arm: character ``x`` of the string is the arm's line.

``read`` truncates its index, so the arm it picks is the one the tests
would pick only for an integer (or ``null``, which reads as 0 in both), or
where every test is ``x < c`` or ``x >= c`` with an integer ``c`` and ``x``
isn't negative: truncating such an ``x`` changes none of them.

Past either end of the string, ``read`` gives NaN, ``@counter`` keeps its
value, and the next line runs. So the value needs no proven range: where it
may lie outside the string, the arm for it, usually the default, comes
right after the ``read``.
"""

from __future__ import annotations

import math
from collections.abc import Iterable, Mapping
from dataclasses import dataclass

from mist.ir.interp import evaluate
from mist.ir.nodes import (
    Block,
    Branch,
    Cmp,
    Const,
    Edge,
    Operand,
    OpKind,
    Symbol,
    Value,
)
from mist.opt.cfg import _MIRRORED
from mist.semantics.types import (
    BLOCK,
    ITEM,
    LIQUID,
    NUMBER,
    UNIT_TYPE,
    EnumType,
    Type,
)

TESTS_MIN = 3
"""The fewest tests worth a dispatch: two cost two jumps at most, as the
dispatch and its arm's jump would."""
TESTS_MIN_INDEXED = 4
"""The same where the index takes an instruction of its own: an offset, or
``sensor @id`` for content."""
LENGTH_MAX = 512
"""The longest dispatch string: one character per value of the index."""

CATEGORY: dict[Type, str] = {
    ITEM: "item",
    LIQUID: "liquid",
    BLOCK: "block",
    UNIT_TYPE: "unit",
}
"""The ``lookup`` category of each content type."""

type Arm = tuple[Block, Edge]
"""An edge out of the tests, and the block whose branch it belongs to."""


@dataclass
class Dispatch:
    value: Value
    table: list[Arm]
    """The arm for each character."""
    offset: int
    """What is subtracted from the value to get the index."""
    outside: Arm | None
    """Where a value past either end goes, when there may be one."""
    tests: list[Block]
    """The blocks of the tests after the first, which emit nothing."""
    content: bool
    """Whether the index is ``sensor @id`` of the value."""
    absent: Arm | None = None
    """For content, where a value without an index goes when that isn't where
    the content with index 0 does. ``@id`` of ``null`` is ``null``, which
    reads as 0, and ``@id`` of content ``lookup`` doesn't know, such as
    ``@air``, floors and missiles, is 0 itself (``GlobalVars``)."""
    first: str | None = None
    """With ``absent``, the name of the content with index 0."""


@dataclass
class _Test:
    cmp: Cmp
    constant: float
    then: Edge
    otherwise: Edge


def _same(a: Edge, b: Edge) -> bool:
    """Whether two edges do the same: go to one block, passing nothing."""
    return a is b or (a.target is b.target and not a.args)


class Dispatches:
    """Finds the dispatches of a function."""

    def __init__(
        self,
        preds: Mapping[Block, list[Block]],
        integral: set[Value],
        enums: Mapping[str, tuple[str, ...]],
        content: Mapping[str, tuple[str, ...]],
    ):
        self.preds = preds
        self.integral = integral
        """Values that are integers or ``null`` (``integral_values``)."""
        self.enums = enums
        self.content = content

    def number(self, x: Operand, t: Type) -> float | None:
        """The number that stands for constant ``x`` of type ``t``."""
        if isinstance(x, Symbol):
            names = self.content.get(CATEGORY.get(t, ""), ())
            return float(names.index(x.name)) if x.name in names else None
        if not isinstance(x, Const) or x.type != t:
            return None
        if isinstance(t, EnumType):
            return float(self.enums[t.name].index(str(x.value)))
        if t == NUMBER and isinstance(x.value, (int, float)):
            return float(x.value)
        return None

    def test(self, b: Block, value: Value | None) -> tuple[Value, _Test] | None:
        """The test ``b`` ends in, of ``value`` (or of any value)."""
        t = b.terminator
        if not isinstance(t, Branch):
            return None
        for v, cmp, c in (
            (t.left, t.cmp, t.right),
            (t.right, _MIRRORED[t.cmp], t.left),
        ):
            if not isinstance(v, Value) or (value is not None and v is not value):
                continue
            n = self.number(c, v.type)
            if n is None or not math.isfinite(n):
                continue
            if v.type != NUMBER and cmp not in (Cmp.EQUAL, Cmp.NOT_EQUAL):
                continue
            return v, _Test(cmp, n, t.then, t.otherwise)
        return None

    def tests(self, b: Block) -> tuple[Value, dict[Block, _Test]] | None:
        """``b``'s test and those after it: each alone in a block reached
        only from another of them."""
        first = self.test(b, None)
        if first is None:
            return None
        value, t = first
        found = {b: t}
        work = [b]
        while work:
            cur = work.pop()
            for e in (found[cur].then, found[cur].otherwise):
                s = e.target
                if s.params or s.instrs or s in found or self.preds.get(s) != [cur]:
                    continue
                more = self.test(s, value)
                if more is not None:
                    found[s] = more[1]
                    work.append(s)
        return value, found

    def all(self, order: list[Block]) -> dict[Block, Dispatch]:
        """Every dispatch, by the block it starts in, for the blocks in
        reverse postorder: a chain's first test comes before the others."""
        found: dict[Block, Dispatch] = {}
        taken: set[Block] = set()
        for b in order:
            if b not in taken and (d := self.find(b)) is not None:
                found[b] = d
                taken.update(d.tests)
        return found

    def find(self, b: Block, least: int = TESTS_MIN) -> Dispatch | None:
        """The dispatch that the tests starting at ``b`` become, if there
        are ``least`` of them."""
        found = self.tests(b)
        if found is None or len(found[1]) < least:
            return None
        value, tests = found

        def arm(x: float) -> Arm:
            cur = b
            while True:
                t = tests[cur]
                holds = evaluate(OpKind(t.cmp.value), [x, t.constant])
                e = t.then if holds else t.otherwise
                if e.target not in tests or e.target is b:
                    return cur, e
                cur = e.target

        content = value.type in CATEGORY
        constants = [t.constant for t in tests.values()]
        if not content and not self.truncates(value, tests.values()):
            return None
        first, last = math.floor(min(constants)), math.ceil(max(constants))
        # Where the value may lie: below the string, above it, or neither.
        lo, hi = self.bounds(value)
        low, high = arm(first - 1), arm(last + 1)
        if lo is not None and hi is not None and hi - lo < LENGTH_MAX:
            # Every value has a character.
            start, end, outside = lo, hi, None
        else:
            start, end = first, last
            below = lo is None or lo < first
            above = hi is None or hi > last
            if below and above and not _same(low[1], high[1]):
                # One of the two sides must fit the string.
                if lo is not None and last - lo < LENGTH_MAX:
                    start, below = lo, False
                elif hi is not None and hi - first < LENGTH_MAX:
                    end, above = hi, False
                else:
                    return None
            outside = high if above else low if below else None
        offset = 0
        if start < 0 or end >= LENGTH_MAX:
            offset = start
        elif start > 0 and lo is not None and lo >= 0:
            start = 0  # characters no value reads, or those below the tests
        elif start > 0 and outside is not None and arm(0)[1] is outside[1]:
            start = 0
        else:
            offset = start
        if end - start >= LENGTH_MAX or end < start:
            return None
        if offset and value not in self.integral:
            return None  # subtracting may round a fraction up to an integer
        if (offset or content) and len(tests) < TESTS_MIN_INDEXED:
            return None
        absent = first_name = None
        if content and start == 0 and 0.0 in constants:
            # Equal to no content tested: every test fails.
            absent = high
            first_name = self.content[CATEGORY[value.type]][0]
        return Dispatch(
            value,
            [arm(float(x)) for x in range(start, end + 1)],
            offset,
            outside,
            [s for s in tests if s is not b],
            content,
            absent,
            first_name,
        )

    def truncates(self, value: Value, tests: Iterable[_Test]) -> bool:
        """Whether truncating ``value`` changes none of ``tests``."""
        if value in self.integral or isinstance(value.type, EnumType):
            return True
        r = value.range
        return (
            r is not None
            and r.lo >= 0
            and all(
                t.cmp in (Cmp.LESS_THAN, Cmp.GREATER_THAN_EQ)
                and t.constant.is_integer()
                for t in tests
            )
        )

    def bounds(self, value: Value) -> tuple[int | None, int | None]:
        """The least and greatest index ``value`` may have, where known."""
        if isinstance(value.type, EnumType):
            return 0, len(self.enums[value.type.name]) - 1
        if value.type in CATEGORY:
            return 0, None
        r = value.range
        if r is None:
            return None, None
        return math.floor(r.lo), math.floor(r.hi)


__all__ = ("Dispatch", "Dispatches")
