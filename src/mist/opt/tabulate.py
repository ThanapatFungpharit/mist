"""Pure work on one small integer, as one read of a constant string
(OPTIMIZE.md O15).

``read v "<codes>" x`` gives character ``x`` of a string in one instruction
(build 160). So two or more operations that depend on nothing but ``x``, an
integer proven in ``0..LENGTH_MAX - 1``, become one read, when each result
is an integer a character can hold, or a bool:

```text
t = mul x, x            ; d = text_read [0, 1, 4, 9, 5, ...], x
d = mod t, 11
```

So do tests of ``x`` whose every arm only passes constants to one block
(``match x { 0 => 31, 1 => 28, ... }``): each parameter is a read.

Every result is computed here as the game would (``evaluate``), and only
with operations that are exact in both: not the trigonometry, logarithms
and float functions, as in constant folding (O4).

It runs after storage selection, so loops are unrolled and joins duplicated
(O12, O13) first: they may settle the same work at compile time.
"""

from __future__ import annotations

import math
from collections.abc import Mapping

from mist.ir.interp import evaluate
from mist.ir.nodes import (
    Block,
    Branch,
    Const,
    Edge,
    Function,
    Instr,
    Jump,
    Op,
    Operand,
    OpKind,
    Program,
    TextRead,
    Value,
)
from mist.opt.ranges import integral_values
from mist.opt.util import predecessors, reorder
from mist.semantics.types import BOOL, NUMBER, EnumType

LENGTH_MAX = 1024
"""The longest string: one character per value of the integer."""
TOTAL_MAX = 4096
"""The most characters of all the strings made here: the game takes 100 KB
of code, a character is written in up to six, and constant arrays may take
half (STORAGE.md §5.8)."""
CHARACTERS = 1 << 16
GAIN_MIN = 8.0
"""The least estimated steps to save a run: a program with constant strings
pays a few on its first run, and one on each (CODEGEN.md G9)."""

_INEXACT = frozenset(
    {
        OpKind.ANGLE,
        OpKind.LEN,
        OpKind.SIN,
        OpKind.COS,
        OpKind.TAN,
        OpKind.ASIN,
        OpKind.ACOS,
        OpKind.ATAN,
        OpKind.LOG,
        OpKind.LOG10,
    }
)


def _compute(kind: OpKind, args: list[object]) -> object:
    """``kind`` of ``args`` where that is certainly what the game computes,
    else ``None``."""
    if kind in _INEXACT:
        return None
    if kind in (OpKind.SHL, OpKind.SHR):
        count = args[1]
        if not isinstance(count, float) or not 0 <= count <= 63:
            return None  # unconfirmed (OPTIMIZE.md §2)
    result = evaluate(kind, args)
    if kind is OpKind.POW:
        # Java's is exact only for integers with an exact result.
        x, y = args
        whole = (
            isinstance(x, float)
            and isinstance(y, float)
            and x.is_integer()
            and y.is_integer()
            and 0 <= y <= 64
        )
        if not whole or not isinstance(result, float) or abs(result) >= 2.0**53:
            return None
    return result


def _code(x: object, boolean: bool) -> int | None:
    """The character that stands for a result."""
    if boolean:
        return int(x) if isinstance(x, bool) else None
    if isinstance(x, bool) or not isinstance(x, (int, float)):
        return None
    if not 0 <= x < CHARACTERS or not float(x).is_integer():
        return None
    return int(x)


def _domain(x: Value) -> tuple[int, int] | None:
    """The values of ``x``, if it is an integer small enough to index."""
    r = x.range
    if x.type != NUMBER or r is None or not r.integer:
        return None
    if r.lo < 0 or r.hi >= LENGTH_MAX:
        return None
    return int(r.lo), int(r.hi)


class _Cones:
    """The operations of one block, and what depends on what."""

    def __init__(self, b: Block, uses: Mapping[Value, int]):
        self.defs: dict[Value, Op | TextRead] = {
            i.dest: i for i in b.instrs if isinstance(i, (Op, TextRead))
        }
        self.uses = uses

    def cone(self, d: Value, x: Value) -> list[Value] | None:
        """What computes ``d`` from ``x`` alone, in order, or ``None``."""
        order: list[Value] = []
        seen: set[Value] = {x}
        work: list[tuple[Value, bool]] = [(d, False)]
        while work:
            v, done = work.pop()
            if done:
                order.append(v)
                continue
            if v in seen:
                continue
            i = self.defs.get(v)
            if i is None:
                return None
            seen.add(v)
            work.append((v, True))
            for a in i.uses():
                if isinstance(a, Value):
                    work.append((a, False))
                elif not isinstance(a, Const) or a.type not in (NUMBER, BOOL):
                    return None
        return order

    def saved(self, cone: list[Value]) -> int:
        """How many of ``cone``'s operations nothing else needs."""
        inside: dict[Value, int] = {}
        needed = {cone[-1]}
        count = 0
        for v in reversed(cone):
            if v not in needed and inside.get(v, 0) != self.uses.get(v, 0):
                continue  # something outside reads it: it stays
            count += 1
            for a in self.defs[v].uses():
                if isinstance(a, Value):
                    inside[a] = inside.get(a, 0) + 1
        return count

    def best(self, d: Value) -> tuple[int, Value, list[Value]] | None:
        """The operations saved, the integer and the operations computed,
        where reading ``d`` from a string saves the most."""
        found: tuple[int, Value, list[Value]] | None = None
        seen: set[Value] = set()
        work = [a for a in self.defs[d].uses() if isinstance(a, Value)]
        while work:
            x = work.pop()
            if x in seen:
                continue
            seen.add(x)
            if x in self.defs:
                work += [a for a in self.defs[x].uses() if isinstance(a, Value)]
            if _domain(x) is None:
                continue
            cone = self.cone(d, x)
            if cone is None:
                continue
            n = self.saved(cone)
            if n >= 2 and (found is None or n > found[0]):
                found = (n, x, cone)
        return found

    def codes(self, x: Value, cone: list[Value]) -> tuple[int, ...] | None:
        """Each result of the last of ``cone``, by ``x``, or ``None`` if a
        character can't stand for one."""
        domain = _domain(x)
        assert domain is not None
        lo, hi = domain
        out: list[int] = []
        for k in range(lo, hi + 1):
            at: dict[Value, object] = {x: float(k)}
            for v in cone:
                i = self.defs[v]
                result: object
                if isinstance(i, TextRead):
                    index = self.value(i.index, at)
                    assert isinstance(index, float)
                    j = math.trunc(index)
                    if not 0 <= j < len(i.codes) or v.type not in (NUMBER, BOOL):
                        return None
                    c = i.codes[j]
                    result = c != 0 if v.type == BOOL else float(c)
                else:
                    result = _compute(i.kind, [self.value(a, at) for a in i.args])
                if result is None:
                    return None  # null, or not certainly what the game gives
                if v.type == BOOL and not isinstance(result, bool):
                    result = result != 0  # ``and 1`` into a bool (§5.5)
                at[v] = result
            code = _code(at[cone[-1]], cone[-1].type == BOOL)
            if code is None:
                return None
            out.append(code)
        # Below its least value, ``x`` never goes.
        return (out[0],) * lo + tuple(out)

    @staticmethod
    def value(a: Operand, at: Mapping[Value, object]) -> object:
        if isinstance(a, Value):
            return at[a]
        assert isinstance(a, Const)
        return a.value if isinstance(a.value, bool) else float(a.value)


def _use_counts(f: Function) -> dict[Value, int]:
    uses: dict[Value, int] = {}
    for b in f.blocks:
        assert b.terminator is not None
        for x in [*(u for i in b.instrs for u in i.uses()), *b.terminator.uses()]:
            if isinstance(x, Value):
                uses[x] = uses.get(x, 0) + 1
    return uses


type _Change = tuple[float, Block, Instr, TextRead]
"""Estimated steps saved, and the read that replaces an instruction."""


def _operations(f: Function, weights: Mapping[Block, float]) -> list[_Change]:
    uses = _use_counts(f)
    found: list[_Change] = []
    for b in f.blocks:
        cones = _Cones(b, uses)
        gone: set[Value] = set()
        for i in reversed(b.instrs):
            if not isinstance(i, (Op, TextRead)) or i.dest in gone:
                continue
            if i.dest.type not in (NUMBER, BOOL):
                continue
            best = cones.best(i.dest)
            if best is None:
                continue
            n, x, cone = best
            codes = cones.codes(x, cone)
            if codes is None:
                continue
            gone.update(cone)
            read = TextRead(i.dest, codes, x)
            found.append(((n - 1) * weights.get(b, 1.0), b, i, read))
    return found


def _constant_arms(
    f: Function, program: Program, weights: Mapping[Block, float]
) -> tuple[float, list[tuple[Block, list[Instr], Jump]]]:
    """Tests whose every arm only passes constants to one block."""
    from mist.codegen.dispatch import Dispatches

    assert program.storage is not None
    dispatches = Dispatches(
        predecessors(f), integral_values(f), program.enums, program.storage.content
    )
    gain = 0.0
    found: list[tuple[Block, list[Instr], Jump]] = []
    for b in f.blocks:
        d = dispatches.find(b, 1)
        if d is None or d.outside is not None or d.offset or d.content:
            continue
        edges = [e for _, e in d.table]
        target = edges[0].target
        if not target.params or any(e.target is not target for e in edges):
            continue
        reads: list[Instr] = []
        args: list[Operand] = []
        for k, p in enumerate(target.params):
            passed = [e.args[k] for e in edges]
            if all(a is passed[0] or a == passed[0] for a in passed):
                args.append(passed[0])
                continue
            codes = [_constant_code(a, p, program) for a in passed]
            if any(c is None for c in codes):
                break
            v = Value(p.type, p.hint)
            reads.append(TextRead(v, tuple(c for c in codes if c is not None), d.value))
            args.append(v)
        else:
            gain += weights.get(b, 1.0)
            found.append((b, reads, Jump(Edge(target, args))))
    return gain, found


def _constant_code(a: Operand, p: Value, program: Program) -> int | None:
    if not isinstance(a, Const):
        return None
    if isinstance(p.type, EnumType):
        return program.enums[p.type.name].index(str(a.value))
    if p.type == BOOL:
        return _code(a.value, True)
    return _code(a.value, False) if p.type == NUMBER else None


def tabulate(
    program: Program, weights: Mapping[Function, Mapping[Block, float]]
) -> bool:
    """Replace work on one small integer by reads of constant strings, where
    ``weights`` (how often each block runs) says that saves enough. Returns
    whether ``program`` changed; the operations replaced are left for
    dead-code elimination."""
    functions = [program.main, *program.functions.values()]
    total = 0.0
    changes: list[_Change] = []
    arms: list[tuple[Function, list[tuple[Block, list[Instr], Jump]]]] = []
    for f in functions:
        found = _operations(f, weights[f])
        total += sum(c[0] for c in found)
        changes += found
        gain, tests = _constant_arms(f, program, weights[f])
        total += gain
        arms.append((f, tests))
    if total < GAIN_MIN:
        return False
    # The strings that save the most first, while they fit.
    made: dict[tuple[int, ...], float] = {}
    for gain, _, _, read in changes:
        made[read.codes] = made.get(read.codes, 0.0) + gain
    kept: set[tuple[int, ...]] = set()
    room = TOTAL_MAX
    for codes in sorted(made, key=lambda c: -made[c]):
        if len(codes) <= room:
            kept.add(codes)
            room -= len(codes)
    for _, b, old, read in changes:
        if read.codes not in kept:
            continue
        b.instrs[next(k for k, i in enumerate(b.instrs) if i is old)] = read
    for f, tests in arms:
        for b, reads, jump in tests:
            assert isinstance(b.terminator, Branch)
            b.instrs += reads
            b.terminator = jump
        if tests:
            reorder(f)
    return True


__all__ = ("tabulate",)
