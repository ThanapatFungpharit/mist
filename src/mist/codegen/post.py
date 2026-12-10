"""Optimization of the generated MLOG (CODEGEN.md G10; DOCS §8.1).

Runs on the emitted list of instructions and labels, before labels become
line numbers. Each rewrite keeps what the program does and runs no more
instructions on any path:

- **Copy propagation** in a straight run of lines: after ``set t x``, a
  read of ``t`` reads ``x`` while neither changes. ``x`` is a constant or a
  generated variable: a built-in such as ``@tick`` may change between lines.
- **Fusion**: ``op add t a b`` then ``set x t``, with ``t`` dead after,
  becomes ``op add x a b``. The same for any line that writes one variable.
- **Dead lines**: a ``set`` or ``op`` to a generated variable that no path
  reads before it is written again. Liveness follows every jump; a line
  that writes ``@counter`` may go anywhere.
- **Jumps**: a jump to a ``jump … always`` goes to its target; a jump to
  the next line is left out; ``jump A if c`` over a ``jump B always`` right
  before ``A`` becomes ``jump B if not c``.
- **Tail duplication**: ``jump L always`` is replaced by a copy of the lines
  at ``L`` up to their own unconditional jump (or ``end``, ``stop``, a
  return), saving the jump each time it runs. The copies cost lines, so
  they are made while the program fits, the most executed first.

Generated variables (``_v…``, ``_t…``) are only read by the lines that name
them (STORAGE.md §7): no keyed ``read`` reaches them.
"""

from __future__ import annotations

import copy
import re
from itertools import repeat
from typing import TypeIs

from mist.instructions import flow
from mist.instructions.common import Instruction
from mist.instructions.operands import Label, Mlog, Value, Var, serialize
from mist.world import tokens

DUPLICATE_MAX = 12
"""The most lines a ``jump … always`` is replaced by."""

_NUMBER = re.compile(r"-?\d+(\.\d+)?(e-?\d+)?")
_TEMP = re.compile(r"_[vt]\d+")
_GENERATED = re.compile(r"_[A-Za-z0-9_]*")

# The token that each instruction writes, by keyword (``op`` writes after
# its operator). Instructions not listed may write any of their variables.
_WRITES = {
    "set": 1,
    "op": 2,
    "read": 1,
    "sensor": 1,
    "lookup": 2,
    "getlink": 1,
    "packcolor": 1,
    "select": 1,
}
_PURE = {"set", "op", "lookup", "packcolor", "select"}
"""Instructions that do nothing but write their variable (``sensor`` and
``read`` read the world, which a dead result still needn't)."""
_NO_WRITES = {
    "print",
    "format",
    "printflush",
    "drawflush",
    "draw",
    "write",
    "wait",
    "jump",
}

_NEGATE: dict[type, type] = {
    flow.Equal: flow.NotEqual,
    flow.NotEqual: flow.Equal,
    flow.LessThan: flow.GreaterThanEq,
    flow.GreaterThanEq: flow.LessThan,
    flow.LessThanEq: flow.GreaterThan,
    flow.GreaterThan: flow.LessThanEq,
}


_JUMP_TYPES = frozenset(flow.Jump.__subclasses__())
"""The ``jump`` instructions, compared by type: ``isinstance`` on these
abstract classes is slow, and this pass asks it often."""


def _is_jump(i: object) -> TypeIs[flow.Jump]:
    return type(i) in _JUMP_TYPES


class Raw(Instruction):
    """A rewritten line, kept as its tokens."""

    __slots__ = ("tokens",)

    def __init__(self, toks: list[str]):
        self.tokens = toks

    def to_mlog(self) -> Mlog:
        return " ".join(self.tokens)


type Item = Instruction | flow.LabelDef


def _is_var(t: str) -> bool:
    return bool(_GENERATED.fullmatch(t))


def _constant(t: str) -> bool:
    return (
        bool(_NUMBER.fullmatch(t))
        or t.startswith('"')
        or t in ("null", "true", "false")
    )


class _Line:
    """What one instruction reads and writes, from its text."""

    def __init__(self, i: Instruction):
        from mist.codegen.emit import (
            PopReturn,
            PushLabel,
            SetLabel,
            TableJump,
            TableRead,
        )

        self.i = i
        self.targets: list[Label] = []
        """The lines a ``read @counter`` dispatch may go to."""
        self.pushes_label = False
        """Whether the line pushes a return address (``PushLabel``)."""
        self.pops_return = False
        """Whether the line returns to an address ``PushLabel`` pushed."""
        if isinstance(i, (PushLabel, PopReturn)):
            target, address = serialize(i.target), serialize(i.address)
            self.kind = "write" if isinstance(i, PushLabel) else "return"
            self.toks = [self.kind, "", target, address]
            self.dest = None
            self.uses = [target, address]
            self.maybe = []
            self.is_jump = self.is_always = self.is_end = self.is_stop = False
            self.is_set_label = False
            self.pushes_label = isinstance(i, PushLabel)
            self.pops_return = not self.pushes_label
            self.label = i.label if isinstance(i, PushLabel) else None
            self.jumps_anywhere = self.pops_return
            self.ends = self.pops_return
            return
        if isinstance(i, TableRead):
            self.toks = ["read", "@counter", '""', serialize(i.index)]
            self.kind = "dispatch"
            self.dest = None
            self.uses = [self.toks[3]]
            self.maybe = []
            self.jumps_anywhere = False
            self.targets = list(i.labels)
            self.is_jump = self.is_always = self.is_end = self.is_stop = False
            self.is_set_label = False
            self.label = None
            # Its index is proven in range (``dispatch_chain``): it always
            # jumps.
            self.ends = True
            return
        if isinstance(i, SetLabel):
            self.toks = ["set", i.dest.to_mlog(), str(i.label)]
        elif isinstance(i, TableJump):
            self.toks = ["op", "add", "@counter", i.index.to_mlog(), str(i.label)]
        else:
            self.toks = tokens(i.to_mlog())
        k = self.toks[0]
        self.kind = k
        self.dest: str | None = None
        self.uses: list[str]
        self.maybe: list[str] = []
        """Variables the line may write, besides ``dest``."""
        self.jumps_anywhere = False
        cls = type(i)
        self.is_jump = issubclass(cls, flow.Jump)
        self.is_always = cls is flow.Always
        self.is_end = cls is flow.End
        self.is_stop = cls is flow.Stop
        self.is_set_label = cls is SetLabel
        self.label: Label | None = None
        if isinstance(i, (SetLabel, TableJump)):
            self.label = i.label
        elif _is_jump(i) and isinstance(i.address, Label):
            self.label = i.address
        self.ends = self.is_always or self.is_end or self.is_stop

        if self.is_jump:
            self.uses = [] if type(i) is flow.Always else self.toks[3:5]
        elif isinstance(i, SetLabel):
            self.dest = self.toks[1]
            self.uses = []
        elif isinstance(i, TableJump):
            self.uses = [self.toks[3]]
            self.jumps_anywhere = True
        elif k in _WRITES:
            at = _WRITES[k]
            self.dest = self.toks[at]
            self.uses = [t for n, t in enumerate(self.toks[1:], 1) if n != at]
            if k == "op":
                self.uses = self.toks[3:]
        elif k in _NO_WRITES:
            self.uses = self.toks[1:]
        else:
            self.uses = self.toks[1:]
            self.maybe = [t for t in self.toks[1:] if _is_var(t)]
            # An instruction not listed may write any variable it names.
            self.jumps_anywhere = "@counter" in self.toks[1:]
        if self.dest == "@counter":
            self.jumps_anywhere = True
        self.ends = self.ends or self.jumps_anywhere
        """Whether control never falls through to the next line."""

    def writes(self) -> list[str]:
        return ([self.dest] if self.dest else []) + self.maybe


_CACHE: dict[int, tuple[Instruction, _Line]] = {}


def _line(i: Instruction) -> _Line:
    """``_Line(i)``, parsed once per instruction object. Rewrites always
    make new objects, so a cached line stays right."""
    hit = _CACHE.get(id(i))
    if hit is not None and hit[0] is i:
        return hit[1]
    line = _Line(i)
    _CACHE[id(i)] = (i, line)
    return line


class _View:
    """The instructions of ``items`` with their control flow."""

    def __init__(self, items: list[Item]):
        self.items = items
        self.pos: list[int] = []
        """The item index of each instruction."""
        self.at: dict[Label, int] = {}
        """The instruction a label stands before."""
        pending: list[Label] = []
        for k, i in enumerate(items):
            if type(i) is flow.LabelDef:
                pending.append(i.label)
            else:
                for lb in pending:
                    self.at[lb] = len(self.pos)
                pending = []
                self.pos.append(k)
        for lb in pending:
            self.at[lb] = len(self.pos)
        self.lines = [_line(items[k]) for k in self.pos]
        self.everywhere = list(range(len(self.pos)))
        used = {line.label for line in self.lines if line.label is not None}
        used |= {x for line in self.lines for x in line.targets}
        self.leader = [False] * len(self.pos)
        for lb in used:
            if lb in self.at and self.at[lb] < len(self.pos):
                self.leader[self.at[lb]] = True
        if self.pos:
            self.leader[0] = True
        self._returns: list[int] | None = None
        # ``set @counter x`` returns only if every variable it may read was
        # set by ``SetLabel`` or copied from one: the code generator's
        # return addresses (``_ret…``) and the table's return variable.

        labels = {line.dest for line in self.lines if line.is_set_label}
        others = {
            w for line in self.lines if not line.is_set_label for w in line.writes()
        }
        self.returns_only = all(
            line.toks[2] in labels and line.toks[2] not in others
            for line in self.lines
            if line.kind == "set" and line.dest == "@counter"
        )

    def target(self, label: Label) -> int:
        n = self.at[label]
        return 0 if n >= len(self.pos) else n

    def returns(self) -> list[int]:
        """Where ``set @counter x`` may go: a return address, set only by
        ``SetLabel`` (or the start, for a variable never set)."""

        if self._returns is None:
            found = {0}
            for line in self.lines:
                if (line.is_set_label or line.pushes_label) and line.label is not None:
                    found.add(self.target(line.label))
            self._returns = sorted(found)
        return self._returns

    def successors(self, n: int) -> list[int]:
        line = self.lines[n]
        size = len(self.pos)
        if line.jumps_anywhere:
            if line.pops_return or (
                line.kind == "set" and line.dest == "@counter" and self.returns_only
            ):
                return self.returns()
            return self.everywhere
        if line.targets:
            return sorted({self.target(x) for x in line.targets})
        if line.is_stop:
            return []
        if line.is_end:
            return [0]
        if line.is_always:
            assert line.label is not None
            return [self.target(line.label)]
        if line.is_jump:
            assert line.label is not None
            return [self.target(line.label), (n + 1) % size]
        return [(n + 1) % size]

    def live_out(self) -> list[_Bits]:
        """The variables live after each line, as bit sets."""
        size = len(self.pos)
        index: dict[str, int] = {}

        def bits(names: list[str]) -> int:
            b = 0
            for x in names:
                if _is_var(x):
                    b |= 1 << index.setdefault(x, len(index))
            return b

        uses = [bits(line.uses) for line in self.lines]
        kills = [
            ~bits([line.dest]) if line.dest and _is_var(line.dest) else -1
            for line in self.lines
        ]
        anywhere = [False] * size
        succ: list[list[int]] = []
        for n, line in enumerate(self.lines):
            s = self.successors(n)
            if len(s) == size and line.jumps_anywhere:
                anywhere[n] = True
                s = []
            succ.append(s)
        live_in = [0] * size
        out = [0] * size
        changed = True
        while changed:
            changed = False
            total = 0
            for b in live_in:
                total |= b
            for n in reversed(range(size)):
                o = total if anywhere[n] else 0
                for m in succ[n]:
                    o |= live_in[m]
                new = (o & kills[n]) | uses[n]
                if new != live_in[n] or o != out[n]:
                    live_in[n] = new
                    out[n] = o
                    changed = True
        return [_Bits(b, index) for b in out]


class _Bits:
    """A set of variable names as the bits of an int."""

    __slots__ = ("bits", "index")

    def __init__(self, bits: int, index: dict[str, int]):
        self.bits = bits
        self.index = index

    def __contains__(self, name: object) -> bool:
        k = self.index.get(name)  # type: ignore[arg-type]
        return k is not None and bool(self.bits >> k & 1)


def _replace(line: _Line, sub: dict[str, str]) -> Instruction | None:
    """``line`` with its reads substituted, or ``None`` when unchanged."""
    i = line.i
    if not any(u in sub for u in line.uses):
        return None
    if _is_jump(i):
        if type(i) is flow.Always:
            return None
        x = _operand(sub.get(line.toks[3], line.toks[3]), i.x)
        y = _operand(sub.get(line.toks[4], line.toks[4]), i.y)
        if x is i.x and y is i.y:
            # Nothing a jump can hold, such as ``null``: reporting a change
            # would repeat this rewrite forever.
            return None
        new = copy.copy(i)
        new.x, new.y = x, y
        return new
    from mist.codegen.emit import SetLabel, TableJump

    if (
        isinstance(i, (SetLabel, TableJump))
        or line.maybe
        or line.targets
        or line.pushes_label
        or line.pops_return
    ):
        return None
    toks = list(line.toks)
    first = 3 if line.kind == "op" else 1
    for n in range(first, len(toks)):
        if line.dest is not None and n == _WRITES.get(line.kind):
            continue
        if toks[n] in sub:
            toks[n] = sub[toks[n]]
    return None if toks == line.toks else Raw(toks)


def _operand(token: str, old: Value) -> Value:
    if _NUMBER.fullmatch(token):
        v = float(token)
        return int(v) if v.is_integer() and "." not in token and "e" not in token else v
    if _is_var(token):
        return Var(token)
    if token.startswith("@") and token != "@counter":
        from mist.codegen.emit import At

        return At(token[1:])
    return old


def _builtin_reads(items: list[Item]) -> bool:
    """``set X @b`` then a line reading ``X`` once, after which ``X`` is
    dead: that line reads ``@b`` itself. A built-in may change between any
    two lines, so only the very next line takes it, as one read: it then
    observes ``@b`` one line later, which the program can't tell apart."""
    view = _View(items)
    out = view.live_out()
    changed = False
    done: set[int] = set()
    for n, line in enumerate(view.lines[:-1]):
        m = n + 1
        if (
            n in done
            or line.kind != "set"
            or line.is_set_label
            or not line.dest
            or not _is_var(line.dest)
            or not line.toks[2].startswith("@")
            or line.toks[2] == "@counter"
            or view.leader[m]
        ):
            continue
        x = line.dest
        nxt = view.lines[m]
        if nxt.uses.count(x) != 1 or (x in out[m] and nxt.dest != x):
            continue
        new = _replace(nxt, {x: line.toks[2]})
        if new is None:
            continue
        items[view.pos[n]] = flow.LabelDef(Label(f"_lbuiltin{id(line)}"))
        items[view.pos[m]] = new
        done.update({n, m})
        changed = True
    return changed


def _copy_propagation(items: list[Item]) -> bool:
    view = _View(items)
    changed = False
    sub: dict[str, str] = {}
    for n, line in enumerate(view.lines):
        if view.leader[n]:
            sub = {}
        new = _replace(line, sub)
        if new is not None:
            items[view.pos[n]] = new
            line = _line(new)
            view.lines[n] = line
            changed = True
        for w in line.writes():
            sub.pop(w, None)
            for k in [k for k, v in sub.items() if v == w]:
                del sub[k]
        if (
            line.kind == "set"
            and line.dest
            and _TEMP.fullmatch(line.dest)
            and (_constant(line.toks[2]) or _is_var(line.toks[2]))
            and line.toks[2] != line.dest
        ):
            sub[line.dest] = line.toks[2]
        if line.ends:
            sub = {}
    return changed


def _dead(items: list[Item]) -> bool:
    view = _View(items)
    out = view.live_out()
    changed = False
    for n, line in enumerate(view.lines):
        if (
            line.kind in _PURE
            and not type(line.i) in _JUMP_TYPES
            and line.dest
            and _is_var(line.dest)
            and line.dest not in out[n]
            and not line.jumps_anywhere
        ) or (line.kind == "set" and line.dest == line.toks[2] if line.dest else False):
            items[view.pos[n]] = flow.LabelDef(Label(f"_lgone{id(line)}"))
            changed = True
    return changed


FUSE_WINDOW = 8
"""How far ahead fusion looks for the ``set`` that copies a result."""


def _fuse(items: list[Item]) -> bool:
    """``A = …`` then, later in the same straight run, ``set X A``, with
    nothing in between touching ``A`` or ``X``, and ``A`` dead after the
    copy: the line writes ``X`` itself, and the copy goes."""
    view = _View(items)
    out = view.live_out()
    changed = False
    done: set[int] = set()

    for n, a in enumerate(view.lines):
        if (
            n in done
            or not a.dest
            or not _is_var(a.dest)
            or a.kind not in _WRITES
            or a.maybe
            or (type(a.i) in _JUMP_TYPES or a.is_set_label)
            or a.ends
        ):
            continue
        for m in range(n + 1, min(n + 1 + FUSE_WINDOW, len(view.lines))):
            if view.leader[m] or m in done:
                break
            b = view.lines[m]
            if (
                b.kind == "set"
                and not b.is_set_label
                and b.toks[2] == a.dest
                and b.dest
                and _is_var(b.dest)
                and b.dest != a.dest
                and a.dest not in out[m]
                and all(
                    b.dest not in view.lines[k].uses
                    and b.dest not in view.lines[k].writes()
                    for k in range(n + 1, m)
                )
            ):
                toks = list(a.toks)
                toks[_WRITES[a.kind]] = b.dest
                items[view.pos[n]] = Raw(toks)
                items[view.pos[m]] = flow.LabelDef(Label(f"_lfused{id(b)}"))
                done.update(range(n, m + 1))
                changed = True
                break
            # A line in between may not read or write A, nor leave the run.
            if (
                b.ends
                or type(b.i) in _JUMP_TYPES
                or a.dest in b.uses
                or a.dest in b.writes()
            ):
                break
    return changed


def _jumps(items: list[Item]) -> bool:
    view = _View(items)
    changed = False
    touched: set[int] = set()
    for n, line in enumerate(view.lines):
        i = line.i
        if n in touched or not _is_jump(i) or not isinstance(i.address, Label):
            continue
        # Thread through jumps that always jump.
        seen = {i.address}
        address = i.address
        while True:
            t = view.at.get(address)
            if t is None or t >= len(view.pos):
                break
            u = view.lines[t].i
            if (
                not _is_jump(u)
                or type(u) is not flow.Always
                or not isinstance(u.address, Label)
            ):
                break
            if u.address in seen:
                break
            seen.add(u.address)
            address = u.address
        if address is not i.address:
            new = copy.copy(i)
            new.address = address
            items[view.pos[n]] = new
            changed = True
            continue
        # A jump to the next line.
        if view.at.get(i.address) == n + 1 and n + 1 < len(view.pos):
            items[view.pos[n]] = flow.LabelDef(Label(f"_lnext{id(i)}"))
            touched.add(n)
            changed = True
            continue
        # jump A if c; jump B always; A:  ->  jump B if not c
        if (
            type(i) in _NEGATE
            and n + 1 < len(view.pos)
            and n + 1 not in touched
            and type(view.lines[n + 1].i) is flow.Always
            and not view.leader[n + 1]
            and view.at.get(i.address) == n + 2
        ):
            b = view.lines[n + 1].i
            assert _is_jump(b)
            items[view.pos[n]] = _NEGATE[type(i)](b.address, i.x, i.y)
            items[view.pos[n + 1]] = flow.LabelDef(Label(f"_linv{id(b)}"))
            touched.update((n, n + 1))
            changed = True
    return changed


def _constant_jumps(items: list[Item]) -> bool:
    """Fold a conditional jump on two number constants."""
    from mist.ir.interp import evaluate
    from mist.ir.nodes import OpKind

    changed = False
    for k, i in enumerate(items):
        if not _is_jump(i) or type(i) is flow.Always:
            continue
        line = _line(i)
        a, b = line.toks[3], line.toks[4]
        if not (_NUMBER.fullmatch(a) and _NUMBER.fullmatch(b)):
            continue
        holds = evaluate(OpKind(line.toks[2]), [float(a), float(b)])
        items[k] = (
            flow.Always(i.address) if holds else flow.LabelDef(Label(f"_lnever{id(i)}"))
        )
        changed = True
    return changed


_FOLDABLE = {
    "add",
    "sub",
    "mul",
    "idiv",
    "mod",
    "pow",
    "max",
    "min",
    "abs",
    "floor",
    "ceil",
    "equal",
    "notEqual",
    "lessThan",
    "lessThanEq",
    "greaterThan",
    "greaterThanEq",
    "strictEqual",
    "land",
    "or",
    "and",
    "xor",
    "shl",
    "shr",
}
"""Operators folded on constant operands: exact on integers. (``div`` and
the like may give a fraction whose literal the game might read back
differently, OPTIMIZE.md §2.)"""


def _constant_ops(items: list[Item]) -> bool:
    """``op add x 2 3`` becomes ``set x 5`` when the result is an integer
    of at most 2^53, which reads back exactly."""
    from mist.ir.interp import evaluate
    from mist.ir.nodes import OpKind

    changed = False
    for k, i in enumerate(items):
        if type(i) is flow.LabelDef or type(i) in _JUMP_TYPES:
            continue
        line = _line(i)
        if line.kind != "op" or line.toks[1] not in _FOLDABLE or not line.dest:
            continue
        args = line.toks[3:]
        if not args or not all(_NUMBER.fullmatch(a) and "e" not in a for a in args):
            continue
        try:
            kind = OpKind(line.toks[1])
        except ValueError:
            continue
        values: list[object] = [float(a) for a in args]
        unary = kind in (OpKind.ABS, OpKind.FLOOR, OpKind.CEIL)
        result = evaluate(kind, values[:1] if unary else values)
        if isinstance(result, bool):
            result = 1.0 if result else 0.0
        if (
            not isinstance(result, float)
            or not result.is_integer()
            or abs(result) > 2.0**53
        ):
            continue
        items[k] = Raw(["set", line.dest, str(int(result))])
        changed = True
    return changed


def _unreachable(items: list[Item], keep: set[int]) -> bool:
    """Leave out the lines no path from line 0 reaches, except those in
    ``keep`` (by ``id``): keyed names declared after the program are there
    only to be named (CODEGEN.md G7)."""
    view = _View(items)
    if not view.pos:
        return False
    seen = {0}
    work = [0]
    while work:
        n = work.pop()
        for m in view.successors(n):
            if m not in seen:
                seen.add(m)
                work.append(m)
    gone = [
        n
        for n in range(len(view.pos))
        if n not in seen and id(view.lines[n].i) not in keep
    ]
    for n in gone:
        items[view.pos[n]] = flow.LabelDef(Label(f"_lunreached{id(view.lines[n])}"))
    return bool(gone)


def _duplicate(items: list[Item], room: int, weights: dict[Label, int]) -> bool:
    """Replace the most executed ``jump … always`` whose target's tail fits
    ``room``. Returns whether one was replaced."""
    view = _View(items)
    weight_of: list[int] = []
    w = 1
    k = 0
    for idx, it in enumerate(items):
        if type(it) is flow.LabelDef:
            w = weights.get(it.label, w)
        elif k < len(view.pos) and view.pos[k] == idx:
            weight_of.append(w)
            k += 1
    found: list[tuple[int, int, list[int], bool]] = []
    for n, line in enumerate(view.lines):
        i = line.i
        if not type(i) is flow.Always or not isinstance(i.address, Label):
            continue
        start = view.at.get(i.address)
        if start is None or start >= len(view.pos):
            continue
        seg: list[int] = []
        m = start
        while m < len(view.pos) and len(seg) < DUPLICATE_MAX:
            seg.append(m)
            if view.lines[m].ends:
                break
            m += 1
        if not seg or n in seg:
            continue
        closed = view.lines[seg[-1]].ends
        # Open: the copy jumps on to the line after the segment, as often
        # as the original fell through to it. Worth it only if some jump in
        # the segment leaves it.
        if not closed and (
            seg[-1] + 1 >= len(view.pos)
            or not any(type(view.lines[m].i) in _JUMP_TYPES for m in seg)
        ):
            continue
        found.append((weight_of[n], n, seg, closed))
    found.sort(key=lambda x: (-x[0], x[1]))
    chosen: dict[int, tuple[list[int], bool]] = {}
    for _, n, seg, closed in found:
        cost = len(seg) - 1 if closed else len(seg)
        if cost <= room:
            room -= cost
            chosen[n] = (seg, closed)
    if not chosen:
        return False
    replace: dict[int, list[Item]] = {}
    resume: dict[int, list[flow.LabelDef]] = {}
    for n, (seg, closed) in chosen.items():
        copies: list[Item] = [copy.copy(view.lines[m].i) for m in seg]
        if not closed:
            after = Label(f"_lresume{n}_{id(copies[0])}")
            copies.append(flow.Always(after))
            resume.setdefault(view.pos[seg[-1] + 1], []).append(flow.LabelDef(after))
        replace[view.pos[n]] = copies
    new: list[Item] = []
    for k, it in enumerate(items):
        new.extend(resume.get(k, ()))
        new.extend(replace.get(k, [it]))
    items[:] = new
    return True


TEXT_BUFFER = 400
"""``LExecutor.maxTextBuffer``: ``print`` appends no further."""
VALUE_TEXT_MAX = 64
"""The longest text a non-string value prints: a Java ``double`` takes at
most 24 characters, ``null`` 4, a content, block, unit or team name fewer
than 64."""
_UNBOUNDED = 1 << 30


def _literal_text(token: str) -> str | None:
    """What ``print`` appends for a constant operand, or ``None``."""
    from mist.codegen.emulate import _unescape
    from mist.ir.interp import mlog_text

    if token.startswith('"'):
        return _unescape(token)
    if _NUMBER.fullmatch(token):
        return mlog_text(float(token))
    if token == "null":
        return "null"
    return None


def _text_bounds(view: _View) -> list[int]:
    """An upper bound on the text buffer's length before each line, along
    every path. ``printflush`` empties it; past ``TEXT_BUFFER`` it is
    unbounded."""
    size = len(view.lines)
    succ = [view.successors(n) for n in range(size)]
    before = [-1] * size
    work: list[int] = []
    if size:
        before[0] = 0
        work.append(0)
    while work:
        n = work.pop()
        line = view.lines[n]
        b = before[n]
        if line.kind == "printflush":
            after = 0
        elif line.kind == "print":
            text = _literal_text(line.toks[1])
            after = b + (len(text) if text is not None else VALUE_TEXT_MAX)
        elif line.kind == "format":
            after = b + VALUE_TEXT_MAX
        else:
            after = b
        if after >= TEXT_BUFFER:
            after = _UNBOUNDED
        for m in succ[n]:
            if after > before[m]:
                before[m] = after
                work.append(m)
    return before


_BETWEEN_PRINTS = frozenset(_WRITES)
"""What may stand between merged prints: lines that only write a variable."""


def _merge_prints(items: list[Item], use_format: bool) -> bool:
    """Merge the prints of a straight run of lines. Adjacent constants
    always become one string: ``print`` truncates the same either way. With
    ``use_format``, the run's constants become one string with ``{0}`` for
    each value, filled in by ``format`` where the value was printed, when
    the buffer is known to stay within ``TEXT_BUFFER`` (where ``format``,
    unlike ``print``, would not truncate). The caller guarantees no printed
    text contains a placeholder."""
    view = _View(items)
    bounds = _text_bounds(view) if use_format else []
    n = 0
    changed = False
    from mist.instructions.operands import String

    while n < len(view.lines):
        line = view.lines[n]
        if line.kind != "print":
            n += 1
            continue
        group = [n]
        m = n + 1
        while m < len(view.lines) and not view.leader[m]:
            k = view.lines[m]
            if k.kind == "print":
                group.append(m)
            elif not (k.kind in _BETWEEN_PRINTS and k.dest and not k.maybe):
                break
            if k.ends:
                break
            m += 1
        texts = [_literal_text(view.lines[g].toks[1]) for g in group]
        consts = [g for g, t in zip(group, texts, strict=True) if t is not None]
        total = sum(len(t) if t is not None else VALUE_TEXT_MAX for t in texts)
        if use_format and len(consts) >= 2 and bounds[group[0]] + total < TEXT_BUFFER:
            template = "".join(t if t is not None else "{0}" for t in texts)
            first = view.pos[group[0]]
            for g, t in zip(group, texts, strict=True):
                at = view.pos[g]
                if t is not None:
                    items[at] = flow.LabelDef(Label(f"_lmerged{id(view.lines[g])}"))
                else:
                    items[at] = Raw(["format", view.lines[g].toks[1]])
            head = Raw(["print", String(template).to_mlog()])
            if texts[0] is None:
                items[first : first + 1] = [head, items[first]]
            else:
                items[first] = head
            return True
        # Runs of adjacent constants only.
        run: list[int] = []
        for g, t in [*zip(group, texts, strict=True), (None, None)]:
            adjacent = run and g is not None and g == run[-1] + 1
            if g is not None and t is not None and (not run or adjacent):
                run.append(g)
                continue
            if len(run) >= 2:
                text = "".join(_literal_text(view.lines[r].toks[1]) or "" for r in run)
                items[view.pos[run[0]]] = Raw(["print", String(text).to_mlog()])
                for r in run[1:]:
                    items[view.pos[r]] = flow.LabelDef(
                        Label(f"_lmerged{id(view.lines[r])}")
                    )
                changed = True
            run = [g] if t is not None and g is not None else []
        n = m if m > n else n + 1
    return changed


def _merge_waits(items: list[Item]) -> bool:
    """``wait a`` then ``wait b`` with constant times, on adjacent lines that
    no jump enters between, become one ``wait`` of their total. A time of 0
    or less still yields one tick, so it counts as 0. The game rounds each
    wait up to whole ticks, so the merged wait can be shorter by less than a
    tick for each wait merged (CODEGEN.md G10)."""
    view = _View(items)
    changed = False
    n = 0
    while n + 1 < len(view.lines):
        a, b = view.lines[n], view.lines[n + 1]
        if (
            a.kind == "wait"
            and b.kind == "wait"
            and not view.leader[n + 1]
            and _NUMBER.fullmatch(a.toks[1])
            and _NUMBER.fullmatch(b.toks[1])
        ):
            total = max(float(a.toks[1]), 0.0) + max(float(b.toks[1]), 0.0)
            items[view.pos[n]] = Raw(["wait", serialize(total)])
            items[view.pos[n + 1]] = flow.LabelDef(Label(f"_lwait{id(b)}"))
            changed = True
            n += 2
        else:
            n += 1
    return changed


def optimize_mlog(
    items: list[Item],
    limit: int,
    weights: dict[Label, int],
    duplicate: bool = True,
    keep: set[int] | None = None,
    use_format: bool = False,
) -> None:
    """Apply the rewrites above to ``items`` in place until none applies.
    Tail duplication keeps the program within ``limit`` lines."""

    def size() -> int:
        return sum(1 for i in items if type(i) is not flow.LabelDef)

    for _ in repeat(None, 10_000):
        if (
            _constant_ops(items)
            | _constant_jumps(items)
            | _unreachable(items, keep or set())
        ):
            continue
        if _copy_propagation(items) | _dead(items):
            continue
        if (
            _fuse(items)
            or _jumps(items)
            or _builtin_reads(items)
            or _merge_prints(items, use_format)
            or _merge_waits(items)
        ):
            continue
        if duplicate and _duplicate(items, limit - size(), weights):
            continue
        return
