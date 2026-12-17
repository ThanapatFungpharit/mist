"""Optimization of the generated MLOG (CODEGEN.md G10; DOCS §8.1).

Runs on the emitted list of instructions and labels, before labels become
line numbers. Each rewrite keeps what the program does and runs no more
instructions on any path:

- **Constant content**: ``lookup`` at a constant index, ``sensor @name``
  of a constant content, and ``read``/``write`` of a keyed element by its
  constant name fold to ``set`` (``_constant_content``).
- **Copy propagation** in a straight run of lines: after ``set t x``, a
  read of ``t`` reads ``x`` while neither changes. ``x`` is a constant or a
  generated variable: a built-in such as ``@tick`` may change between lines.
- **Fusion**: ``op add t a b`` then ``set x t``, with ``t`` dead after,
  becomes ``op add x a b``. The same for any line that writes one variable.
  An exported variable (MINDUSTRY.md W6) is fused only from the very next
  line, so its write moves by no more than a line.
- **Dead lines**: a ``set`` or ``op`` to a generated variable that no path
  reads before it is written again. Liveness follows every jump; a line
  that writes ``@counter`` may go anywhere.
- **Return addresses**: a call whose return address is a ``jump … always``
  returns to that jump's target (``_thread_returns``).
- **Values kept**: ``set X v`` where ``X`` already holds ``v`` goes, known
  along a straight run and, once tail duplication is done, across a call
  that doesn't write ``X`` (``_redundant_sets``).
- **Jumps**: a jump to a ``jump … always`` goes to its target; a jump to
  the next line is left out; ``jump A if c`` over a ``jump B always`` right
  before ``A`` becomes ``jump B if not c``.
- **Call frames out of loops**: once, before tail duplication, a ``set``
  in a loop that every pass runs, of a variable nothing else the loop runs
  writes (its calls included) to a value that doesn't change, moves into a
  preheader: a call's arguments and return address (``_hoist_frames``,
  CODEGEN.md G14).
- **Tail duplication**: ``jump L always`` is replaced by a copy of the lines
  at ``L`` up to their own unconditional jump (or ``end``, ``stop``, a
  return), saving the jump each time it runs. The copies cost lines, so
  they are made while the program fits, chosen by a beam search over
  which jumps to replace (``_beam``, CODEGEN.md G10).

Generated variables (``_v…``, ``_t…``) are only read by the lines that name
them (STORAGE.md §7): no keyed ``read`` reaches them.
"""

from __future__ import annotations

import operator
import re
from collections.abc import Callable
from itertools import count, repeat
from typing import Self, TypeIs, override

from mist.instructions import flow
from mist.instructions.common import Instruction
from mist.instructions.operands import ContentName, Label, Mlog, Value, Var, serialize
from mist.opt.freq import solve_linear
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
_OUTPUTS: dict[tuple[str, str], tuple[int, ...]] = {
    ("ucontrol", "getBlock"): (4, 5, 6),
    ("ucontrol", "within"): (5,),
    ("ucontrol", ""): (),
    ("ulocate", ""): (5, 6, 7, 8),
    ("uradar", ""): (7,),
    ("radar", ""): (7,),
    ("unpackcolor", ""): (1, 2, 3, 4),
    ("control", ""): (),
    ("ubind", ""): (),
}
"""The tokens of other instructions that name their results, by keyword and
subcommand (``""`` for any other). Without a unit, some are left as they
were, so a line may write them and never surely does (MINDUSTRY.md §5.3)."""


def _outputs(toks: list[str]) -> tuple[int, ...] | None:
    """Where ``toks`` names its results, or ``None`` if that isn't known."""
    exact = _OUTPUTS.get((toks[0], toks[1])) if len(toks) > 1 else None
    return exact if exact is not None else _OUTPUTS.get((toks[0], ""))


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

    @override
    def copy(self) -> Self:
        return type(self)(self.tokens)

    @override
    def to_mlog(self) -> Mlog:
        return " ".join(self.tokens)


type Item = Instruction | flow.LabelDef


def _is_var(t: str) -> bool:
    return bool(_GENERATED.fullmatch(t))


_PLAIN = re.compile(r"[A-Za-z][A-Za-z0-9_-]*")


def _is_shared(t: str) -> bool:
    """A variable that isn't generated: an exported variable, which other
    processors may read and write at any time (MINDUSTRY.md W6), a keyed
    element, which an access by a run-time key may also reach (STORAGE.md
    §5.3), or a linked block's name."""
    return bool(_PLAIN.fullmatch(t)) and t not in ("null", "true", "false")


def _constant(t: str) -> bool:
    return (
        bool(_NUMBER.fullmatch(t))
        or t.startswith('"')
        or t in ("null", "true", "false")
    )


class _Line:
    """What one instruction reads and writes, from its text. Lines are
    shared between views and states (``_Parsed``) and never change."""

    dest: str | None
    """The variable the line writes, if any."""
    uses: list[str]
    """The tokens the line reads."""
    maybe: list[str]
    """Variables the line may write, besides ``dest``."""
    label: Label | None
    """The label the line jumps to or pushes, if any."""

    def __init__(self, i: Instruction):
        self._read(i)
        self.written = ([self.dest] if self.dest is not None else []) + self.maybe
        """What ``writes`` gives."""
        self.var_uses = [u for u in self.uses if _is_var(u)]
        """The generated variables the line reads: those liveness follows."""
        self.var_dest = (
            self.dest if self.dest is not None and _is_var(self.dest) else None
        )
        """``dest`` if it is a generated variable."""

    def _read(self, i: Instruction) -> None:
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
            # An index that may be past the string falls through, as a
            # conditional jump does.
            self.ends = not i.falls
            return
        if isinstance(i, SetLabel):
            self.toks = ["set", i.dest.to_mlog(), str(i.label)]
        elif isinstance(i, TableJump):
            self.toks = ["op", "add", "@counter", i.index.to_mlog(), str(i.label)]
        else:
            self.toks = tokens(i.to_mlog())
        k = self.toks[0]
        self.kind = k
        self.dest = None
        self.maybe = []
        self.jumps_anywhere = False
        cls = type(i)
        self.is_jump = issubclass(cls, flow.Jump)
        self.is_always = cls is flow.Always
        self.is_end = cls is flow.End
        self.is_stop = cls is flow.Stop
        self.is_set_label = cls is SetLabel
        self.label = None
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
        elif (outputs := _outputs(self.toks)) is not None:
            self.maybe = [self.toks[n] for n in outputs if _is_var(self.toks[n])]
            self.uses = [t for n, t in enumerate(self.toks[1:], 1) if n not in outputs]
            self.jumps_anywhere = any(self.toks[n] == "@counter" for n in outputs)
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
        return self.written


class _Parsed:
    """The ``_Line`` of each instruction, parsed once. A cache lives no
    longer than the call that made it: ``_beam`` makes one, shared by its
    threads, and so does ``_cleanup`` (or a ``_View``) when not given one.
    Keyed by ``id``: it keeps the instruction too, so the ``id`` stays that
    instruction's. Rewrites always make new objects, so a cached line stays
    right."""

    __slots__ = ("_lines",)

    def __init__(self) -> None:
        self._lines: dict[int, tuple[Instruction, _Line]] = {}

    def __call__(self, i: Instruction) -> _Line:
        hit = self._lines.get(id(i))
        if hit is not None and hit[0] is i:
            return hit[1]
        line = _Line(i)
        # Two threads may parse one instruction at once: either line will do.
        self._lines[id(i)] = (i, line)
        return line

    def each(self, instructions: list[Instruction]) -> list[_Line]:
        """The line of each instruction: ``[self(i) for i in instructions]``,
        faster."""
        lines = self._lines
        out: list[_Line] = []
        for i in instructions:
            hit = lines.get(id(i))
            out.append(hit[1] if hit is not None and hit[0] is i else self(i))
        return out


class _View:
    """The instructions of ``items`` with their control flow. A view stays
    right while ``items`` changes only through ``replace``: the rewrites
    that share one (``_cleanup``) build a new one after any other change."""

    def __init__(self, items: list[Item], parsed: _Parsed | None = None):
        self.items = items
        self.seen = list(items)
        """The items this view describes (``current``)."""
        self.parsed = parsed or _Parsed()
        """Where the lines come from (``_Parsed``)."""
        self.pos: list[int] = []
        """The item index of each instruction."""
        self.at: dict[Label, int] = {}
        """The instruction a label stands before."""
        label_def = flow.LabelDef
        for k, i in enumerate(items):
            if type(i) is label_def:
                self.at[i.label] = len(self.pos)
            else:
                self.pos.append(k)
        self.lines = self.parsed.each([items[k] for k in self.pos])
        self.everywhere = list(range(len(self.pos)))
        self.leader = self._leaders()
        self._returns: list[int] | None = None
        self._returns_only: bool | None = None
        self._successors: list[list[int]] | None = None
        self._live_out: list[_Bits] | None = None

    def _leaders(self) -> list[bool]:
        """Whether each line starts a block: the first line, and the lines
        something jumps to."""
        used = {line.label for line in self.lines if line.label is not None}
        used |= {x for line in self.lines for x in line.targets}
        leader = [False] * len(self.pos)
        for lb in used:
            if lb in self.at and self.at[lb] < len(self.pos):
                leader[self.at[lb]] = True
        if self.pos:
            leader[0] = True
        return leader

    def replace(self, n: int, new: Instruction) -> _Line:
        """Put ``new`` in the place of line ``n``, in ``items`` and in this
        view, which stays as a new view of ``items`` would be. Returns the
        new line."""
        old = self.lines[n]
        line = self.parsed(new)
        k = self.pos[n]
        self.items[k] = self.seen[k] = new
        self.lines[n] = line
        if line.label != old.label or line.targets != old.targets:
            self.leader = self._leaders()
        self._returns = self._returns_only = None
        self._successors = self._live_out = None
        return line

    def current(self) -> bool:
        """Whether ``items`` is still what this view describes: changed, if
        at all, only through ``replace``."""
        items = self.items
        return len(items) == len(self.seen) and all(map(operator.is_, items, self.seen))

    @property
    def returns_only(self) -> bool:
        """Whether ``set @counter x`` returns: only if every variable it may
        read was set by ``SetLabel`` or copied from one: the code generator's
        return addresses (``_ret…``) and the table's return variable."""
        if self._returns_only is None:
            labels = {line.dest for line in self.lines if line.is_set_label}
            others = {
                w for line in self.lines if not line.is_set_label for w in line.written
            }
            self._returns_only = all(
                line.toks[2] in labels and line.toks[2] not in others
                for line in self.lines
                if line.kind == "set" and line.dest == "@counter"
            )
        return self._returns_only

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
            past = set() if line.ends else {(n + 1) % size}
            return sorted({self.target(x) for x in line.targets} | past)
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

    def all_successors(self) -> list[list[int]]:
        """``successors`` of every line, computed once. Not to be changed."""
        if self._successors is None:
            self._successors = [self.successors(n) for n in range(len(self.pos))]
        return self._successors

    def live_out(self) -> list[_Bits]:
        """The variables live after each line, as bit sets. Computed once:
        not to be changed."""
        if self._live_out is None:
            self._live_out = self._liveness()
        return self._live_out

    def _liveness(self) -> list[_Bits]:
        size = len(self.pos)
        index: dict[str, int] = {}
        uses: list[int] = []
        kills: list[int] = []
        anywhere = [False] * size
        succ: list[list[int]] = []
        for n, (line, s) in enumerate(
            zip(self.lines, self.all_successors(), strict=True)
        ):
            b = 0
            for x in line.var_uses:
                b |= 1 << index.setdefault(x, len(index))
            uses.append(b)
            d = line.var_dest
            kills.append(
                ~(1 << index.setdefault(d, len(index))) if d is not None else -1
            )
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
        if not isinstance(name, str):
            return False
        k = self.index.get(name)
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
        new = i.copy()
        new.x, new.y = x, y
        # A jump can't hold every value, such as ``null``. By text, not by
        # identity: ``_operand`` makes ``@unit`` anew. Reporting a change
        # when there is none would repeat this rewrite forever.
        return None if _Line(new).toks == line.toks else new
    from mist.codegen.emit import SetLabel, TableJump

    if (
        isinstance(i, (SetLabel, TableJump))
        or (line.maybe and _outputs(line.toks) is None)
        or line.targets
        or line.pushes_label
        or line.pops_return
    ):
        return None
    toks = list(line.toks)
    first = 3 if line.kind == "op" else 1
    outputs = _outputs(toks) or ()
    for n in range(first, len(toks)):
        if n in outputs or line.dest is not None and n == _WRITES.get(line.kind):
            continue
        if toks[n] in sub:
            toks[n] = sub[toks[n]]
    return None if toks == line.toks else Raw(toks)


def _operand(token: str, old: Value) -> Value:
    if _NUMBER.fullmatch(token):
        v = float(token)
        return int(v) if v.is_integer() and "." not in token and "e" not in token else v
    if _is_var(token) or _is_shared(token):
        return ContentName(token) if "-" in token else Var(token)
    if token.startswith("@") and token != "@counter":
        from mist.codegen.emit import At

        return At(token[1:])
    return old


def _builtin_reads(view: _View) -> bool:
    """``set X @b`` then a line reading ``X`` once, after which ``X`` is
    dead: that line reads ``@b`` itself. A built-in may change between any
    two lines, so only the very next line takes it, as one read: it then
    observes ``@b`` one line later, which the program can't tell apart. An
    exported variable, which another processor may write between any two
    lines, is taken the same way (MINDUSTRY.md W6)."""
    items = view.items
    out = view.live_out()
    changed = False
    done: set[int] = set()
    for n, line in enumerate(view.lines[:-1]):
        m = n + 1
        if (
            n in done
            or line.kind != "set"
            or line.is_set_label
            or line.dest is None
            or not _is_var(line.dest)
            or not (line.toks[2].startswith("@") or _is_shared(line.toks[2]))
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


def _copy_propagation(view: _View) -> bool:
    changed = False
    sub: dict[str, str] = {}
    for n, line in enumerate(view.lines):
        if view.leader[n]:
            sub = {}
        new = _replace(line, sub)
        if new is not None:
            line = view.replace(n, new)
            changed = True
        for w in line.writes():
            sub.pop(w, None)
            for k in [k for k, v in sub.items() if v == w]:
                del sub[k]
        if (
            line.kind == "set"
            and line.dest is not None
            and _TEMP.fullmatch(line.dest)
            and (_constant(line.toks[2]) or _is_var(line.toks[2]))
            and line.toks[2] != line.dest
        ):
            sub[line.dest] = line.toks[2]
        if line.ends:
            sub = {}
    return changed


def _global_copies(view: _View) -> bool:
    """Copy propagation past jumps: where every line that writes ``t``, a
    temporary, is the same ``set t x``, a read of ``t`` reads ``x`` when every
    path to it runs one of them and none writes ``x`` after it and before the
    read. Tail duplication makes several of a ``set``. Paths follow the
    lines' control flow, which takes in every line where it can't tell
    (CODEGEN.md G10). One variable at a time: the reads it changes are
    another's to check again."""
    lines = view.lines
    succ = view.all_successors()
    writers: dict[str, list[int]] = {}
    reads: dict[str, list[int]] = {}
    for n, line in enumerate(lines):
        for w in line.written:
            writers.setdefault(w, []).append(n)
        for u in line.uses:
            reads.setdefault(u, []).append(n)

    def reach(starts: list[int], stop: set[int]) -> set[int]:
        seen: set[int] = set()
        todo = [s for s in starts if s not in stop]
        while todo:
            m = todo.pop()
            if m in seen:
                continue
            seen.add(m)
            todo += [s for s in succ[m] if s not in stop and s not in seen]
        return seen

    for t, defs in writers.items():
        if not _TEMP.fullmatch(t) or not reads.get(t):
            continue
        first = lines[defs[0]]
        x = first.toks[2] if first.kind == "set" else ""
        if (
            not (_constant(x) or _is_var(x))
            or x == t
            or any(
                lines[n].kind != "set"
                or lines[n].is_set_label
                or lines[n].dest != t
                or lines[n].toks[2] != x
                for n in defs
            )
        ):
            continue
        stop = set(defs)
        used = set(reads[t])
        if used & reach([0], stop):
            continue  # a read no ``set`` comes before
        if _is_var(x):
            after = reach([s for n in defs for s in succ[n]], stop)
            spoilt = [m for m in after if x in lines[m].written]
            if used & reach([s for m in spoilt for s in succ[m]], stop):
                continue
        changed = False
        for m in sorted(used):
            new = _replace(lines[m], {t: x})
            if new is not None:
                view.replace(m, new)
                changed = True
        if changed:
            return True
    return False


def _dead(view: _View) -> bool:
    items = view.items
    out = view.live_out()
    changed = False
    for n, line in enumerate(view.lines):
        if (
            line.kind in _PURE
            and not type(line.i) in _JUMP_TYPES
            and line.dest is not None
            and _is_var(line.dest)
            and line.dest not in out[n]
            and not line.jumps_anywhere
        ) or (
            line.kind == "set" and line.dest == line.toks[2]
            if line.dest is not None
            else False
        ):
            items[view.pos[n]] = flow.LabelDef(Label(f"_lgone{id(line)}"))
            changed = True
    return changed


FUSE_WINDOW = 8
"""How far ahead fusion looks for the ``set`` that copies a result."""


def _fuse(view: _View) -> bool:
    """``A = …`` then, later in the same straight run, ``set X A``, with
    nothing in between touching ``A`` or ``X``, and ``A`` dead after the
    copy: the line writes ``X`` itself, and the copy goes."""
    items = view.items
    out = view.live_out()
    changed = False
    done: set[int] = set()

    for n, a in enumerate(view.lines):
        if (
            n in done
            or a.dest is None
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
                and b.dest is not None
                and (_is_var(b.dest) or (m == n + 1 and _is_shared(b.dest)))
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
                or b.targets
                or type(b.i) in _JUMP_TYPES
                or a.dest in b.uses
                or a.dest in b.writes()
            ):
                break
    return changed


def _jumps(view: _View, invert: bool = True) -> bool:
    items = view.items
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
            new = i.copy()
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
            invert
            and type(i) in _NEGATE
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


SELECT_ARM = 4
"""The most ``set`` lines an arm of a jump may have to become ``select``."""


def _arm(view: _View, start: int) -> tuple[list[tuple[str, str]], int, int] | None:
    """The ``set`` lines from line ``start``: what each writes, the line the
    run goes on to after them, and the lines it takes. ``None`` unless they
    only set generated variables to constants or other ones."""
    sets: list[tuple[str, str]] = []
    n, steps = start, 0
    while n < len(view.lines):
        line = view.lines[n]
        if line.is_always and line.label is not None:
            return sets, view.target(line.label), steps + 1
        if (
            line.kind != "set"
            or line.is_set_label
            or line.dest is None
            or not _is_var(line.dest)
            or not (_constant(line.toks[2]) or _is_var(line.toks[2]))
            or len(sets) == SELECT_ARM
        ):
            return sets, n, steps
        sets.append((line.dest, line.toks[2]))
        n, steps = n + 1, steps + 1
    return None


def _selects(view: _View) -> bool:
    """A jump whose two ways only set variables and then meet becomes a
    ``select`` for each variable, where no way gets longer: ``jump L c`` over
    one ``set x a`` is ``select x c x a``. A build 160 instruction
    (CODEGEN.md G9, G17)."""
    items = view.items
    changed = False
    touched = -1
    references: dict[Label, int] = {}
    for line in view.lines:
        for lb in [*line.targets, *([line.label] if line.label is not None else [])]:
            references[lb] = references.get(lb, 0) + 1
    for n, line in enumerate(view.lines):
        i = line.i
        if n <= touched or type(i) not in _NEGATE and type(i) is not flow.StrictEqual:
            continue
        if line.label is None or line.label not in view.at:
            continue
        there = view.target(line.label)
        fall, jump = _arm(view, n + 1), _arm(view, there)
        if fall is None or jump is None or there <= n:
            continue
        # Where the two ways meet: one may have run into the other's start.
        (near, meet, short), (far, other, long) = fall, jump
        if meet == there:
            far, other, long = [], there, 0
        if meet != other or meet <= n:
            continue
        # Every line up to where they meet belongs to one of them, and only
        # this jump leads to the far one.
        used = set(range(n + 1, n + 1 + short))
        if far or long:
            used |= set(range(there, there + long))
            if references.get(line.label, 0) != 1:
                continue
        if used != set(range(n + 1, meet)) or any(
            view.leader[m] and m != there for m in used
        ):
            continue
        a, b = dict(far), dict(near)
        dests = list(dict.fromkeys([*a, *b]))
        if not dests or len(dests) > 1 + min(short, long):
            continue
        if len(a) != len(far) or len(b) != len(near):
            continue
        # One after another, none may read what an earlier one wrote. In an
        # arm, a ``set`` may not read an earlier one's variable either.
        reads = {line.toks[3], line.toks[4], *a.values(), *b.values()}
        if len(dests) > 1 and reads & set(dests):
            continue
        # Where both ways give a variable the same value, it is a ``set``,
        # which the cleanup can then copy through.
        new: list[Item] = [
            Raw(
                ["set", x, a.get(x, x)]
                if a.get(x, x) == b.get(x, x)
                else ["select", x, line.toks[2], line.toks[3], line.toks[4]]
                + [a.get(x, x), b.get(x, x)]
            )
            for x in dests
        ]
        first, last = view.pos[n], view.pos[meet - 1]
        labels = [x for x in items[first : last + 1] if type(x) is flow.LabelDef]
        block: list[Item] = [*new, *labels]
        block += [
            flow.LabelDef(Label(f"_lselect{n}_{k}"))
            for k in range(last + 1 - first - len(block))
        ]
        items[first : last + 1] = block
        touched = meet - 1
        changed = True
    return changed


def selectable(items: list[Item]) -> bool:
    """Whether some jump of the program could be a ``select``."""
    return _selects(_View(list(items)))


def _thread_returns(view: _View) -> bool:
    """A return address (``SetLabel``, ``PushLabel``) whose line is a
    ``jump … always`` becomes that jump's target, as a jump's would: the
    call then returns past the jump, which it ran on every return
    (CODEGEN.md G10). Not through a jump past the end, to line 0 (G8)."""
    from mist.codegen.emit import PushLabel, SetLabel

    size = len(view.pos)
    changed = False
    for n, line in enumerate(view.lines):
        if not (line.is_set_label or line.pushes_label) or line.label is None:
            continue
        address = line.label
        seen = {address}
        while True:
            at = view.at.get(address)
            if at is None or at >= size:
                break
            jump = view.lines[at]
            if not jump.is_always or jump.label is None or jump.label in seen:
                break
            if view.at.get(jump.label, size) >= size:
                break
            seen.add(jump.label)
            address = jump.label
        if address == line.label:
            continue
        i = line.i
        if isinstance(i, SetLabel):
            view.replace(n, SetLabel(i.dest, address))
        else:
            assert isinstance(i, PushLabel)
            view.replace(n, PushLabel(address, i.target, i.address))
        changed = True
    return changed


def _redundant_sets(view: _View, across_calls: bool = False) -> bool:
    """``set X v`` where ``X``, a generated variable, already holds ``v``, a
    constant or a generated variable: it goes. What each variable holds is
    known along a straight run of lines and, with ``across_calls``, across
    a call that returns to the line after its jump, where nothing but that
    return enters: what the called function writes, and every function it
    calls, is forgotten there, the rest kept. So a parameter set to the
    same constant for two calls in a row is set once, when the function
    doesn't write it (CODEGEN.md G10).

    Across calls only once tail duplication is done (``optimize_mlog``):
    the second ``set`` is what copy propagation, which stops at the return
    address, takes the value from into a copy of the function made after
    the call."""
    lines = view.lines
    items = view.items
    after_call = _call_returns(view) if across_calls else {}
    known: dict[str, str] = {}
    carried: dict[int, dict[str, str]] = {}
    written_by: dict[int, set[str]] = {}
    changed = False
    for n, line in enumerate(lines):
        if view.leader[n]:
            known = carried.pop(n, {})
        dest = line.dest
        value = line.toks[2] if line.kind == "set" else ""
        tracked = (
            dest is not None
            and line.kind == "set"
            and not line.is_set_label
            and _is_var(dest)
            and (_constant(value) or _is_var(value))
        )
        if tracked and dest is not None and known.get(dest) == value:
            items[view.pos[n]] = flow.LabelDef(Label(f"_lsame{id(line)}"))
            changed = True
            continue
        for w in line.written:
            known.pop(w, None)
            for k in [k for k, v in known.items() if v == w]:
                del known[k]
        if tracked and dest is not None and value != dest:
            known[dest] = value
        if n in after_call and known:
            entry = after_call[n]
            if entry not in written_by:
                written_by[entry] = _called_writes(view, entry)
            writes = written_by[entry]
            carried[n + 1] = {
                k: v for k, v in known.items() if k not in writes and v not in writes
            }
        if line.ends:
            known = {}
    return changed


def _call_returns(view: _View) -> dict[int, int]:
    """The calls whose return address is the line right after their jump,
    which nothing else enters (no jump, no table, no other return address,
    and the jump doesn't fall through): what the function each one calls
    is entered at, by the line of the call's jump. Empty when some line may
    jump anywhere through ``@counter`` other than to a return address."""
    lines = view.lines
    size = len(lines)
    for line in lines:
        if line.jumps_anywhere and not (
            line.pops_return
            or (line.kind == "set" and line.dest == "@counter" and view.returns_only)
        ):
            return {}
    entered: dict[int, int] = {}
    """How many lines name each line as a place to go."""
    addressed: dict[int, list[int]] = {}
    """The lines that set each line as a return address."""
    for n, line in enumerate(lines):
        named = list(line.targets)
        if line.label is not None:
            named.append(line.label)
        for label in named:
            t = view.target(label)
            entered[t] = entered.get(t, 0) + 1
            if line.is_set_label or line.pushes_label:
                addressed.setdefault(t, []).append(n)
    found: dict[int, int] = {}
    for back, setters in addressed.items():
        jump = back - 1
        if len(setters) != 1 or entered.get(back) != 1 or jump < 0 or back >= size:
            continue
        label = lines[jump].label
        setter = setters[0]
        if (
            not lines[jump].is_always
            or label is None
            or not setter < jump
            or any(view.leader[m] for m in range(setter + 1, jump + 1))
        ):
            continue
        entry = view.target(label)
        if entry != 0:
            found[jump] = entry
    return found


def _called_writes(view: _View, entry: int) -> set[str]:
    """The variables a function entered at ``entry`` may write, and every
    function it calls: the lines it reaches, a call going on to its return
    address and a return going nowhere further."""
    lines = view.lines
    seen = {entry}
    work = [entry]
    while work:
        n = work.pop()
        line = lines[n]
        if line.pops_return or (
            line.kind == "set" and line.dest == "@counter" and view.returns_only
        ):
            continue
        out = list(view.successors(n))
        if (line.is_set_label or line.pushes_label) and line.label is not None:
            out.append(view.target(line.label))
        for m in out:
            if m not in seen:
                seen.add(m)
                work.append(m)
    return {w for n in seen for w in lines[n].written}


def _constant_jumps(view: _View) -> bool:
    """Fold a conditional jump on two number constants."""
    from mist.ir.interp import evaluate
    from mist.ir.nodes import OpKind

    changed = False
    for n, line in enumerate(view.lines):
        i = line.i
        if not _is_jump(i) or type(i) is flow.Always:
            continue
        a, b = line.toks[3], line.toks[4]
        if not (_NUMBER.fullmatch(a) and _NUMBER.fullmatch(b)):
            continue
        if evaluate(OpKind(line.toks[2]), [float(a), float(b)]):
            view.replace(n, flow.Always(i.address))
        else:
            view.items[view.pos[n]] = flow.LabelDef(Label(f"_lnever{id(i)}"))
        changed = True
    return changed


_FOLDABLE = {
    "add",
    "sub",
    "mul",
    "div",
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
"""Operators folded on constant operands. ``_constant_ops`` keeps only an
integer result of at most 2^53, so ``div 8 2`` folds while ``div 7 2``,
whose fraction's literal the game might read back differently, and a
division by zero, which gives ``null``, stay (OPTIMIZE.md §2)."""


def _constant_ops(view: _View) -> bool:
    """``op add x 2 3`` becomes ``set x 5`` when the result is an integer
    of at most 2^53, which reads back exactly; ``select x c a b y y``
    becomes ``set x y``."""
    from mist.ir.interp import evaluate
    from mist.ir.nodes import OpKind

    changed = False
    for n, line in enumerate(view.lines):
        if type(line.i) in _JUMP_TYPES:
            continue
        if line.kind == "select" and line.dest is not None and len(line.toks) == 7:
            # The same value both ways (G17), once copies are read through.
            if line.toks[5] == line.toks[6]:
                view.replace(n, Raw(["set", line.dest, line.toks[5]]))
                changed = True
            continue
        if line.kind != "op" or line.toks[1] not in _FOLDABLE or line.dest is None:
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
        view.replace(n, Raw(["set", line.dest, str(int(result))]))
        changed = True
    return changed


class Content:
    """What the constants rule folds content with (``_constant_content``):
    the content table storage selection used for the target version
    (STORAGE.md M5, §8.1), and the keyed names the program declares."""

    __slots__ = ("categories", "content_tokens", "keyed_names")

    def __init__(
        self, categories: dict[str, tuple[str, ...]], declared: frozenset[str]
    ):
        self.categories = categories
        """The content names of each ``lookup`` category, in ``lookup``
        order."""
        self.content_tokens = {
            f"@{name}": name for names in categories.values() for name in names
        }
        """Each content constant's token (``@graphite-press``) and name."""
        self.keyed_names = frozenset(
            name
            for name in declared
            if not name.startswith("_") and f"@{name}" in self.content_tokens
        )
        """The keyed elements' variable names. A table's elements, whose
        names start with ``_``, keep their ``read`` and ``write`` (STORAGE.md
        §5.7)."""


_INDEX = re.compile(r"\d+")


def _constant_content(view: _View, content: Content | None) -> bool:
    """Fold content at constant indices, as tail duplication leaves it when
    it copies a loop's first passes (CODEGEN.md G10):

    - ``lookup block x 0`` becomes ``set x @graphite-press``: the content at
      that index of the table storage selection used;
    - ``sensor y @graphite-press @name`` becomes ``set y "graphite-press"``,
      also when the content is read from a generated variable set to it
      earlier in the straight run;
    - ``read x @this "graphite-press"`` becomes ``set x graphite-press``,
      and ``write v @this "graphite-press"`` becomes
      ``set graphite-press v``, for a keyed element's name: the variable
      its key names (STORAGE.md §5.3, "Constant keys")."""
    if content is None:
        return False
    changed = False
    held: dict[str, str] = {}
    """The content name each generated variable holds, in this run."""
    for n, line in enumerate(view.lines):
        if view.leader[n]:
            held = {}
        toks = line.toks
        new: list[str] | None = None
        if type(line.i) in _JUMP_TYPES or line.is_set_label or len(toks) != 4:
            pass
        elif line.kind == "lookup" and _INDEX.fullmatch(toks[3]):
            names = content.categories.get(toks[1], ())
            index = int(toks[3])
            if index < len(names):
                new = ["set", toks[2], f"@{names[index]}"]
        elif line.kind == "sensor" and toks[3] == "@name":
            name = held.get(toks[2]) or content.content_tokens.get(toks[2])
            if name is not None:
                new = ["set", toks[1], f'"{name}"']
        elif line.kind in ("read", "write") and toks[2] == "@this":
            name = toks[3][1:-1] if toks[3].startswith('"') else ""
            if name in content.keyed_names:
                new = (
                    ["set", toks[1], name]
                    if line.kind == "read"
                    else ["set", name, toks[1]]
                )
        if new is not None:
            line = view.replace(n, Raw(new))
            changed = True
        for written in line.writes():
            held.pop(written, None)
        if (
            line.kind == "set"
            and not line.is_set_label
            and line.var_dest is not None
            and line.toks[2] in content.content_tokens
        ):
            held[line.var_dest] = content.content_tokens[line.toks[2]]
        if line.ends:
            held = {}
    return changed


_BITWISE: dict[str, Callable[[int, int], int]] = {
    "or": operator.or_,
    "and": operator.and_,
    "xor": operator.xor,
}
"""The bitwise operators whose constant steps chain (``_bit_chains``)."""

_BITS = 2**53
"""Bitwise operators work on longs (``LogicOp``): from operands in
``[-2^53, 2^53)``, a 54-bit two's complement range, they give a result in
that range too, which converts back to a double exactly."""


def _bit_constant(token: str) -> int | None:
    """``token`` as an integer literal in ``[-2^53, 2^53)``, if it is one."""
    if not _NUMBER.fullmatch(token) or "." in token or "e" in token:
        return None
    value = int(token)
    return value if -_BITS <= value < _BITS else None


def _bit_step(line: _Line) -> tuple[str, str, int] | None:
    """``line`` as ``op <or|and|xor> dest x c``, either way round: its
    operator, ``x`` and the constant ``c``."""
    if line.kind != "op" or line.toks[1] not in _BITWISE or len(line.toks) != 5:
        return None
    x, y = line.toks[3], line.toks[4]
    if (c := _bit_constant(y)) is not None:
        return line.toks[1], x, c
    if (c := _bit_constant(x)) is not None:
        return line.toks[1], y, c
    return None


def _bit_chains(view: _View, words: frozenset[str]) -> bool:
    """``op or A W c1`` then, on the very next line, ``op or B A c2``, where
    ``W`` holds a packed word, becomes ``op or B W (c1 | c2)`` (and the same
    for ``and`` and ``xor``) when ``A`` is ``B`` or dead after. A word is an
    integer in ``[0, 2^53)`` (or ``null``, which reads as 0), so every step
    stays in the range where one rounding equals two (OPTIMIZE.md O14)."""
    if not words:
        return False
    items = view.items
    out: list[_Bits] | None = None
    changed = False
    done: set[int] = set()
    for n, first in enumerate(view.lines[:-1]):
        m = n + 1
        if n in done or view.leader[m] or first.dest is None:
            continue
        step = _bit_step(first)
        if step is None or step[1] not in words:
            continue
        kind, word, c1 = step
        second = view.lines[m]
        follow = _bit_step(second)
        if (
            follow is None
            or follow[0] != kind
            or follow[1] != first.dest
            or second.dest is None
        ):
            continue
        middle = first.dest
        if middle != second.dest:
            if out is None:
                out = view.live_out()
            if not _is_var(middle) or middle in out[m]:
                continue
        merged = _BITWISE[kind](c1, follow[2])
        items[view.pos[m]] = Raw(["op", kind, second.dest, word, str(merged)])
        items[view.pos[n]] = flow.LabelDef(Label(f"_lchain{id(first)}"))
        done.update((n, m))
        changed = True
    return changed


def _unreachable(view: _View, keep: set[int]) -> bool:
    """Leave out the lines no path from line 0 reaches, except those in
    ``keep`` (by ``id``): keyed names declared after the program are there
    only to be named (CODEGEN.md G7)."""
    items = view.items
    if not view.pos:
        return False
    succ = view.all_successors()
    seen = {0}
    work = [0]
    while work:
        n = work.pop()
        for m in succ[n]:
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


type _Candidate = tuple[float, int, list[int], bool]
"""A ``jump … always`` that tail duplication may replace: its estimated
weight, its line, the lines copied, and whether the copy ends the path."""


def _cost(c: _Candidate) -> int:
    """The lines a candidate adds: an open copy jumps on after it."""
    seg, closed = c[2], c[3]
    return len(seg) - 1 if closed else len(seg)


def _line_weights(view: _View, weights: dict[Label, float]) -> list[float]:
    """The weight of each line: that of the last label before it."""
    weight_of: list[float] = []
    w = 1.0
    k = 0
    for idx, it in enumerate(view.items):
        if type(it) is flow.LabelDef:
            w = weights.get(it.label, w)
        elif k < len(view.pos) and view.pos[k] == idx:
            weight_of.append(w)
            k += 1
    return weight_of


def _candidates(view: _View, weights: dict[Label, float]) -> list[_Candidate]:
    """The ``jump … always`` lines tail duplication may replace, the most
    executed first."""
    weight_of = _line_weights(view, weights)
    found: list[_Candidate] = []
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
        # the segment leaves it, or if it takes the line that reads a copy
        # made right before the jump (``_consumer_segment``).
        if not closed and (
            seg[-1] + 1 >= len(view.pos)
            or not any(
                type(view.lines[m].i) in _JUMP_TYPES or view.lines[m].targets
                for m in seg
            )
        ):
            consumer = _consumer_segment(view, n, start)
            if consumer is not None:
                found.append((weight_of[n], n, consumer, False))
            continue
        found.append((weight_of[n], n, seg, closed))
    found.sort(key=lambda x: (-x[0], x[1]))
    return found


def _consumer_segment(view: _View, n: int, start: int) -> list[int] | None:
    """The lines from ``start`` to the first that reads ``t``, when the
    ``jump … always`` at line ``n`` comes right after ``set t x`` (an edge
    copy into a join's block parameter) and that line is the last to read
    this ``t``. Copied in place of the jump, the line reads ``x`` by copy
    propagation and the ``set`` goes; once no jump is left to the join, the
    predecessor that falls into it loses its copy the same way (CODEGEN.md
    G10). The copy runs the same lines as the jump did, so it never runs
    more. ``None`` when that doesn't hold."""
    if n == 0 or view.leader[n]:
        return None
    copy = view.lines[n - 1]
    if (
        copy.kind != "set"
        or copy.dest is None
        or not _TEMP.fullmatch(copy.dest)
        or not (_constant(copy.toks[2]) or _is_var(copy.toks[2]))
        or copy.toks[2] == copy.dest
    ):
        return None
    copied, source = copy.dest, copy.toks[2]
    seg: list[int] = []
    for m in range(start, min(start + DUPLICATE_MAX, len(view.pos) - 1)):
        line = view.lines[m]
        seg.append(m)
        if copied in line.uses:
            if line.ends or line.targets or _replace(line, {copied: source}) is None:
                return None
            # The last read of this copy: dead past the line, or written by it.
            if copied in view.live_out()[m] and copied not in line.writes():
                return None
            return None if m == n else seg
        if (
            line.ends
            or line.targets
            or type(line.i) in _JUMP_TYPES
            or copied in line.writes()
            or source in line.writes()
        ):
            return None
    return None


def _fill(order: list[_Candidate], room: int) -> tuple[_Candidate, ...]:
    """The candidates of ``order`` taken in turn while they fit ``room``."""
    chosen: list[_Candidate] = []
    for c in order:
        if _cost(c) <= room:
            room -= _cost(c)
            chosen.append(c)
    return tuple(chosen)


def _selections(found: list[_Candidate], room: int) -> list[tuple[_Candidate, ...]]:
    """Distinct sets of candidates to duplicate together, the greedy rule
    (most executed first) first: a state of the beam search has one
    successor for each. Only when the copies don't all fit is there a
    choice to make."""
    greedy = _fill(found, room)
    if not greedy:
        return []
    if len(greedy) == len(found):
        # Every copy fits: any other choice is a part of this one.
        return [greedy]
    # Lines saved for each line spent; a closed copy of one line is free.
    dense = sorted(found, key=lambda c: (-c[0] / max(_cost(c), 0.5), c[1]))
    options = [
        greedy,
        _fill(dense, room),
        # By line, not identity: compiled by mypyc, a candidate is a plain
        # struct that each use boxes anew.
        _fill([c for c in found if c[1] != greedy[0][1]], room),
        greedy[:1],
    ]
    out: list[tuple[_Candidate, ...]] = []
    seen: set[frozenset[int]] = set()
    for o in options:
        key = frozenset(c[1] for c in o)
        if o and key not in seen:
            seen.add(key)
            out.append(o)
    return out


_resume = count()
"""Numbers the labels after open copies. Not ``id``: the beam search drops
many objects, and a reused ``id`` would define one label twice."""


def _close(a: float, b: float) -> bool:
    return abs(a - b) <= 1e-9 * max(1.0, abs(a), abs(b))


def _shares(view: _View, seg: list[int], weight_of: list[float]) -> list[float]:
    """For each line of a copied segment, the share of the copy's flow that
    gets that far (``_falls``)."""
    out = []
    share = 1.0
    for m in seg:
        out.append(share)
        share *= _falls(view, m, weight_of)
    return out


def _falls(view: _View, m: int, weight_of: list[float]) -> float:
    """The share of line ``m``'s runs that go on to the next line, for a
    copy: all of them but at a jump, where it is the next line's weight
    over the jump's, at most all. That is exact when nothing else jumps to
    the next line; when something does, it is too much, and the copy takes
    flow the next line has from elsewhere (CODEGEN.md G11). Taking only
    what is sure to fall through was tried, and ran two benchmark programs
    slower."""
    line = view.lines[m]
    if (type(line.i) not in _JUMP_TYPES and not line.targets) or m + 1 >= len(
        weight_of
    ):
        return 1.0
    here = weight_of[m]
    return min(1.0, weight_of[m + 1] / here) if here > 0 else 0.0


def _flows(
    view: _View,
    chosen: tuple[_Candidate, ...],
    weight_of: list[float],
) -> dict[int, float]:
    """How often each chosen copy runs: as often as its jump would have,
    less what the copies through that jump take on the way (a copy may end
    at another's jump, and two at each other's), solved together."""
    jumps = [c[1] for c in chosen]
    at = {n: k for k, n in enumerate(jumps)}
    # inner[k][j]: what copy k takes of jump j's flow, per run of copy k.
    inner = [[0.0] * len(jumps) for _ in jumps]
    for k, c in enumerate(chosen):
        seg = c[2]
        for m, share in zip(seg, _shares(view, seg, weight_of), strict=True):
            if m in at:
                inner[k][at[m]] -= share
    solved = solve_linear(inner, [weight_of[n] for n in jumps])
    return dict(zip(jumps, solved, strict=True))


def _apply(
    view: _View,
    chosen: tuple[_Candidate, ...],
    weights: dict[Label, float],
    ledger: dict[int, int] | None = None,
) -> list[Item]:
    """The items of ``view`` with each chosen ``jump … always`` replaced by
    a copy of its target's lines, the weights kept true (CODEGEN.md G11).

    A copy runs as often as the jump did, and each of its lines as often as
    the copy gets that far: past each conditional jump, as often as the
    original falls through it (``_shares``). The lines it copies run that much less often,
    since the jump no longer reaches them. Where a line's weight is no
    longer its label's, it gets a label of its own, added to ``weights``.
    So ``_score`` stays the estimate of the instructions the program runs:
    a closed copy saves its jump, an open one the jump whenever it leaves
    early. A copy line never runs more often than its original had left,
    so a copy never raises the estimate.

    A chosen jump may end another's copied lines, whose copy then takes
    part of its flow: that copy is made first, and the jump's own copy
    runs only as often as what is left; copies that end at each other's
    jumps take their flows together (``_flows``). ``ledger``, when given, maps each
    copied line (by ``id``) to the line it copies, for checking."""
    weight_of = _line_weights(view, weights)
    target = list(weight_of)
    """The weight each original line should have."""
    pending = {c[1]: c for c in chosen}
    flows = _flows(view, chosen, weight_of)
    replace: dict[int, list[tuple[Item, float]]] = {}
    """For each line replaced, the copy: each line with its weight."""
    resume: dict[int, list[flow.LabelDef]] = {}
    while pending:
        # A jump that no pending copy ends, if there is one.
        free = [
            n for n in pending if all(pending[k][2][-1] != n for k in pending if k != n)
        ]
        n = min(free) if free else min(pending)
        c = pending.pop(n)
        seg, closed = c[2], c[3]
        copies: list[tuple[Item, float]] = []
        running = min(flows[n], target[n])
        for m in seg:
            # Never more than the original has left: where the weights
            # aren't consistent (a recursive function's calls), the copy
            # takes what there is, and the jump it replaces is saved.
            running = min(running, target[m])
            line = view.lines[m].i.copy()
            if ledger is not None:
                ledger[id(line)] = m
            copies.append((line, running))
            target[m] -= running
            running *= _falls(view, m, weight_of)
        if not closed:
            after = Label(f"_lresume{next(_resume)}")
            copies.append((flow.Always(after), running))
            resume.setdefault(view.pos[seg[-1] + 1], []).append(flow.LabelDef(after))
        replace[n] = copies
    line_at = {k: n for n, k in enumerate(view.pos)}
    new: list[Item] = []
    current = 1.0

    def place(i: Item, weight: float) -> None:
        nonlocal current
        if not _close(current, weight):
            label = Label(f"_lcopy{next(_resume)}")
            weights[label] = current = weight
            new.append(flow.LabelDef(label))
        new.append(i)

    for k, it in enumerate(view.items):
        new.extend(resume.get(k, ()))
        if type(it) is flow.LabelDef:
            current = weights.get(it.label, current)
            new.append(it)
            continue
        n = line_at[k]
        if n in replace:
            for i, weight in replace[n]:
                place(i, weight)
        else:
            place(it, target[n])
    return new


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
    succ = view.all_successors()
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


def _merge_prints(view: _View, use_format: bool) -> bool:
    """Merge the prints of a straight run of lines. Adjacent constants
    always become one string: ``print`` truncates the same either way. With
    ``use_format``, the run's constants become one string with ``{0}`` for
    each value, filled in by ``format`` where the value was printed, when
    the buffer is known to stay within ``TEXT_BUFFER`` (where ``format``,
    unlike ``print``, would not truncate). The caller guarantees no printed
    text contains a placeholder."""
    items = view.items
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
            elif not (k.kind in _BETWEEN_PRINTS and k.dest is not None and not k.maybe):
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


def _merge_waits(view: _View) -> bool:
    """``wait a`` then ``wait b`` with constant times, on adjacent lines that
    no jump enters between, become one ``wait`` of their total. A time of 0
    or less still yields one tick, so it counts as 0. The game rounds each
    wait up to whole ticks, so the merged wait can be shorter by less than a
    tick for each wait merged (CODEGEN.md G10)."""
    items = view.items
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


# Hoisting call-frame setup out of loops (CODEGEN.md G14).

_hoisted = count()
"""Numbers the labels of the preheaders that hoisting makes."""
HOIST_ROUNDS = 1_000
"""A safeguard on the loops hoisted out of, one per round."""
CALL_LINES = 4
"""How far after setting a return address its call's jump may come."""


class _Frames:
    """The control flow ``_hoist_frames`` follows (CODEGEN.md G14): the
    view's, but a call's jump also goes on to the address it returns to, as
    a line of its caller would fall through. A return (``set @counter
    _ret…``, or a pop of the stack) goes nowhere, so the flow of a function
    never leaves through its returns into some other caller; a return
    address (``SetLabel``, ``PushLabel``) leads to its line as well as on.
    Edges to line 0 (``end``, the last line, a jump past the end) are left
    out: what runs after them starts over, through the preheader again."""

    def __init__(self, view: _View):
        self.view = view
        lines = view.lines
        size = len(lines)
        self.addresses: dict[int, int] = {}
        """The line each return address leads to, by the line that sets it."""
        self.returning: dict[int, int] = {}
        """The line each call's ``jump`` returns to, by the line of the jump."""
        self.calls: dict[int, int] = {}
        """The ``jump`` of the call each return address is for, by the line
        that sets the address."""
        self.back_to: dict[int, set[int]] = {}
        """The lines each return may go back to, by the line of the return."""
        self.precise = self._precise()
        """Whether every jump through ``@counter`` is a return whose
        addresses are known: otherwise any line may be entered from
        anywhere, and nothing is hoisted."""
        self.restarts = [False] * size
        """Whether a line may go to line 0, which starts the run over."""
        self.succ: list[list[int]] = []
        for n, line in enumerate(lines):
            if line.pops_return or line.jumps_anywhere:
                self.succ.append([])
                continue
            out = view.successors(n)
            self.restarts[n] = 0 in out
            out = [m for m in out if m != 0]
            if (line.is_set_label or line.pushes_label) and line.label is not None:
                back = view.target(line.label)
                if back != 0:
                    out.append(back)
                self.addresses[n] = back
            self.succ.append(sorted(set(out)))
        for n, back in self.addresses.items():
            jump = self._call_jump(n)
            if jump is not None:
                self.calls[n] = jump
                self.returning[jump] = back
                if back not in self.succ[jump]:
                    self.succ[jump] = sorted([*self.succ[jump], back])
        self.pred: list[list[int]] = [[] for _ in range(size)]
        for n, out in enumerate(self.succ):
            for m in out:
                self.pred[m].append(n)

    def _call_jump(self, n: int) -> int | None:
        """The ``jump … always`` that makes the call whose return address
        line ``n`` sets: the first in the straight run after it, within the
        few lines a call takes (CODEGEN.md §4.1: a ``PushLabel`` then moves
        the stack pointer). ``None`` if there is none."""
        view = self.view
        for m in range(n + 1, min(n + CALL_LINES, len(view.lines))):
            if view.leader[m]:
                return None
            line = view.lines[m]
            if line.is_always:
                return m
            if line.ends or line.is_jump or line.targets:
                return None
        return None

    def _precise(self) -> bool:
        """Whether every ``set @counter x`` returns to an address set by a
        ``SetLabel`` into ``x`` (or copied into it from another such
        variable, a tail call), and no other line jumps through
        ``@counter``. A pop of the stack returns to some ``PushLabel``."""
        view = self.view
        lines = view.lines
        writers: dict[str, list[_Line]] = {}
        for line in lines:
            for w in line.written:
                writers.setdefault(w, []).append(line)
        pushed = {
            view.target(line.label)
            for line in lines
            if line.pushes_label and line.label is not None
        }
        for n, line in enumerate(lines):
            if line.pops_return:
                self.back_to[n] = pushed
                continue
            if not line.jumps_anywhere:
                continue
            if line.kind != "set" or line.dest != "@counter" or line.is_set_label:
                return False
            back: set[int] = set()
            seen: set[str] = set()
            work = [line.toks[2]]
            while work:
                x = work.pop()
                if x in seen:
                    continue
                seen.add(x)
                if not _is_var(x):
                    return False
                for w in writers.get(x, []):
                    if w.is_set_label and w.label is not None:
                        back.add(view.target(w.label))
                    elif w.kind == "set" and w.dest == x and not w.maybe:
                        work.append(w.toks[2])
                    else:
                        return False
            self.back_to[n] = back
        return True

    def components(self, nodes: list[int]) -> list[list[int]]:
        """The strongly connected components of the flow among ``nodes``
        that hold a cycle, each sorted, in order of their first line
        (Tarjan's algorithm, iteratively)."""
        inside = set(nodes)
        index: dict[int, int] = {}
        low: dict[int, int] = {}
        stack: list[int] = []
        on: set[int] = set()
        found: list[list[int]] = []
        counter = count()
        for root in nodes:
            if root in index:
                continue
            work = [(root, 0)]
            index[root] = low[root] = next(counter)
            stack.append(root)
            on.add(root)
            while work:
                n, k = work[-1]
                out = self.succ[n]
                if k < len(out):
                    work[-1] = (n, k + 1)
                    m = out[k]
                    if m not in inside:
                        continue
                    if m not in index:
                        index[m] = low[m] = next(counter)
                        stack.append(m)
                        on.add(m)
                        work.append((m, 0))
                    elif m in on:
                        low[n] = min(low[n], index[m])
                    continue
                work.pop()
                if work:
                    parent = work[-1][0]
                    low[parent] = min(low[parent], low[n])
                if low[n] == index[n]:
                    component: list[int] = []
                    while True:
                        m = stack.pop()
                        on.discard(m)
                        component.append(m)
                        if m == n:
                            break
                    if len(component) > 1 or n in self.succ[n]:
                        found.append(sorted(component))
        return sorted(found)

    def loops(self) -> list[tuple[list[int], int]]:
        """Each loop with a single entry, as its lines and the line that
        enters it, outer loops before the loops within them: a component of
        the flow entered at one line, then the components left without that
        line, and so on."""
        out: list[tuple[list[int], int]] = []
        work = [list(range(len(self.succ)))]
        while work:
            nodes = work.pop(0)
            for component in self.components(nodes):
                inside = set(component)
                entries = [
                    n for n in component if any(p not in inside for p in self.pred[n])
                ]
                if len(entries) == 1:
                    out.append((component, entries[0]))
                work.append([n for n in component if n not in entries])
        return out

    def reached(self, starts: list[int]) -> set[int]:
        seen = set(starts)
        work = list(starts)
        while work:
            n = work.pop()
            for m in self.succ[n]:
                if m not in seen:
                    seen.add(m)
                    work.append(m)
        return seen


def _hoist_frames(items: list[Item], weights: dict[Label, float]) -> bool:
    """Move invariant ``set`` lines out of loops, into a preheader that runs
    once each time the loop is entered (CODEGEN.md G14): above all the
    arguments and return address of a call (``set <param> <arg>``,
    ``set _ret<n> <line>``), which the code generator emits on every pass
    of the loop. Loops are hoisted out of one at a time, outer loops first,
    until none has a line to move. Returns whether anything moved."""
    changed = False
    for _ in repeat(None, HOIST_ROUNDS):
        if not _hoist_one(items, weights):
            break
        changed = True
    return changed


def _hoist_one(items: list[Item], weights: dict[Label, float]) -> bool:
    view = _View(items)
    frames = _Frames(view)
    if not frames.precise or not view.lines:
        return False
    for loop, header in frames.loops():
        moved = _invariant_sets(view, frames, loop, header)
        if moved and _move(view, frames, loop, header, moved, weights):
            return True
    return False


def _invariant_sets(
    view: _View, frames: _Frames, loop: list[int], header: int
) -> list[int]:
    """The lines of ``loop`` that can run once before it instead: ``set D V``
    with ``D`` a generated variable that nothing else the loop runs writes
    (its own lines and every function it calls, all the way down), not live
    when the loop is entered, ``V`` a constant, a return address or a
    generated variable that nothing the loop runs writes, on every path
    through the loop (so that no path runs more lines)."""
    lines = view.lines
    inside = set(loop)
    # The functions the loop calls: what each call's jump goes to.
    entries = [
        m
        for n in loop
        if n in frames.returning and frames.returning[n] in inside
        for m in view.successors(n)
        if m not in inside and m != 0
    ]
    for n in loop:
        if n in frames.addresses and (
            frames.addresses[n] not in inside or n not in frames.calls
        ):
            return []  # a return address out of the loop, or no call
    called = frames.reached(entries) if entries else set()
    runs = inside | called
    # A return into the loop from a line the loop doesn't run.
    for n, back in frames.back_to.items():
        if n not in runs and back & inside:
            return []
    writes: dict[str, int] = {}
    for n in runs:
        for w in lines[n].written:
            writes[w] = writes.get(w, 0) + 1
    out = view.live_out()
    first = lines[header]
    returns = set(frames.returning)

    def live_on_entry(x: str) -> bool:
        if x in first.var_uses:
            return True
        if x == first.var_dest:
            return False
        return x in out[header]

    may_not_return = {e: _may_not_return(frames, e) for e in entries}
    found: list[int] = []
    for n in loop:
        line = lines[n]
        if line.kind != "set" or line.maybe or line.dest is None:
            continue
        dest = line.dest
        if not _is_var(dest) or writes.get(dest) != 1 or live_on_entry(dest):
            continue
        if not line.is_set_label:
            value = line.toks[2]
            if not (_constant(value) or (_is_var(value) and value not in writes)):
                continue
        if not _always_passes(frames, inside, header, n, returns, may_not_return):
            continue
        found.append(n)
    return found


def _may_not_return(frames: _Frames, entry: int) -> bool:
    """Whether a function entered at ``entry`` may end the run without
    returning: some line it reaches goes nowhere and isn't a return."""
    for m in frames.reached([entry]):
        if frames.restarts[m] or (not frames.succ[m] and m not in frames.back_to):
            return True
    return False


def _always_passes(
    frames: _Frames,
    inside: set[int],
    header: int,
    line: int,
    returns: set[int],
    may_not_return: dict[int, bool],
) -> bool:
    """Whether every pass through the loop from ``header`` runs ``line``
    before it comes back to ``header``, leaves the loop or ends the run. A
    call returns to its loop, unless the function may end the run."""
    if line == header:
        return True
    seen = {header}
    work = [header]
    while work:
        n = work.pop()
        out = frames.succ[n]
        if not out or frames.restarts[n]:
            return False  # ends the run, or returns from the function
        for m in out:
            if m == line:
                continue
            if m == header:
                return False
            if m not in inside:
                if n in returns and may_not_return.get(m) is False:
                    continue  # into a function that comes back
                return False
            if m not in seen:
                seen.add(m)
                work.append(m)
    return True


def _move(
    view: _View,
    frames: _Frames,
    loop: list[int],
    header: int,
    moved: list[int],
    weights: dict[Label, float],
) -> bool:
    """Put the lines ``moved`` in a new preheader of ``loop``, right after
    the line before ``header``, and send every jump into the loop there.
    The preheader weighs what enters the loop; the header keeps its weight
    (CODEGEN.md G11). Returns ``False`` when the loop can't have one: it is
    entered other than by jumps and by falling through from the line before."""
    if header == 0:
        return False
    items = view.items
    lines = view.lines
    inside = set(loop)
    before = header - 1
    jumps: list[int] = []
    for p in frames.pred[header]:
        if p in inside:
            continue
        line = lines[p]
        if (
            _is_jump(line.i)
            and line.label is not None
            and view.target(line.label) == header
        ):
            jumps.append(p)
        elif p != before:
            return False
    if not lines[before].ends and before in inside:
        return False  # the loop falls into its own header
    # A table entry at the header, or a return address set outside the
    # loop: entered by @counter. A call in the loop may return to it.
    for line in lines:
        if line.targets and header in {view.target(x) for x in line.targets}:
            return False
    if any(frames.addresses[n] == header and n not in inside for n in frames.addresses):
        return False
    weight_of = _line_weights(view, weights)
    entering = sum(weight_of[p] for p in frames.pred[header] if p not in inside)
    k = next(_hoisted)
    pre, past = Label(f"_lhoist{k}"), Label(f"_lhoistend{k}")
    weights[pre] = min(entering, weight_of[header])
    weights[past] = weight_of[header]
    block: list[Item] = [flow.LabelDef(pre)]
    block += [lines[n].i for n in moved]
    block.append(flow.LabelDef(past))
    for n in moved:
        items[view.pos[n]] = flow.LabelDef(Label(f"_lhoisted{k}_{n}"))
    for p in jumps:
        old = lines[p].i
        assert _is_jump(old)
        new = old.copy()
        new.address = pre
        items[view.pos[p]] = new
    at = view.pos[before] + 1
    items[at:at] = block
    return True


BEAM_MIN = 3
"""The narrowest beam tail duplication's search may have (CODEGEN.md G10)."""
BEAM_WIDTH = 4
"""The states tail duplication's beam search keeps at each step. Widths 3,
4 and 6 run every benchmark program in the same number of instructions
(CODEGEN.md G10)."""
BEAM_STEPS = 1_000
"""A safeguard on the steps of the beam search."""


def _cleanup(
    items: list[Item],
    keep: set[int],
    use_format: bool,
    words: frozenset[str] = frozenset(),
    parsed: _Parsed | None = None,
    content: Content | None = None,
    invert: bool = True,
) -> _View:
    """Apply every rewrite but tail duplication until none applies. None
    adds a line or runs one more, so their order matters little and they
    are not searched. Returns the view of the result.

    Without ``invert``, ``jump A if c`` over ``jump B always`` right
    before ``A`` stays two jumps (``_jumps``), as it must while tail
    duplication may still replace ``jump B always`` with a copy of ``B``,
    which may fold with what the lines before it set (CODEGEN.md G10).

    Each rewrite returns whether it changed ``items``. The next ones share
    its view, and with it its liveness, until one changes ``items`` other
    than through ``_View.replace``."""
    parsed = parsed or _Parsed()
    view: _View | None = None

    def run(rewrite: Callable[..., bool], *args: object) -> bool:
        nonlocal view
        if view is None:
            view = _View(items, parsed)
        if rewrite(view, *args):
            if not view.current():
                view = None
            return True
        return False

    for _ in repeat(None, 10_000):
        if run(_constant_ops) | run(_constant_jumps) | run(_unreachable, keep):
            continue
        if run(_constant_content, content):
            continue
        if run(_copy_propagation) | run(_dead) | run(_bit_chains, words):
            continue
        if (
            run(_fuse)
            or run(_jumps, invert)
            or run(_thread_returns)
            or run(_redundant_sets)
            or run(_builtin_reads)
            or run(_merge_prints, use_format)
            or run(_merge_waits)
            or run(_global_copies)
        ):
            continue
        break
    return view or _View(items, parsed)


def _score(items: list[Item], weights: dict[Label, float]) -> tuple[float, int]:
    """The estimated instructions the program runs: each line weighed by
    how often it runs, the weight of the last label before it (CODEGEN.md
    G11); then the lines. A rewrite that removes lines saves their weight,
    and a copy takes its weight off the lines it copies (``_apply``), so
    the estimate stays true through tail duplication."""
    total = 0.0
    lines = 0
    w: float = 1.0
    for it in items:
        if type(it) is flow.LabelDef:
            w = weights.get(it.label, w)
        else:
            total += w
            lines += 1
    return total, lines


def _signature(view: _View) -> tuple[str, ...]:
    """The program's lines, and the labels that something names, numbered
    in order: two states with one signature are the same program, whatever
    their labels are called."""
    items = view.items
    lines = view.lines
    named = {x.label for x in lines if x.label is not None}
    named |= {t for x in lines for t in x.targets}
    names: dict[str, str] = {}
    for it in items:
        if type(it) is flow.LabelDef and it.label in named:
            names.setdefault(str(it.label), f"L{len(names)}")

    def text(line: _Line) -> str:
        labels = line.targets or ([line.label] if line.label is not None else [])
        return " ".join(
            [names.get(t, t) for t in line.toks]
            + [names.get(str(x), "?") for x in labels]
        )

    return tuple(
        (f"{names[str(it.label)]}:" if it.label in named else "")
        if type(it) is flow.LabelDef
        else text(view.parsed(it))
        for it in items
    )


def _rank(estimate: float, lines: int) -> tuple[float, int]:
    """How a state ranks: by the estimate, rounded so that sums taken in
    different orders tie, then by *more* lines. On equal estimates the
    program with more copies wins: a copy the estimate gives nothing may
    still save its jump, and a trade is never refused only for its size
    (OPTIMIZE.md O1)."""
    return round(estimate, 6), -lines


class _State:
    __slots__ = ("done", "greedy", "items", "key", "signature", "view")

    def __init__(
        self,
        view: _View,
        key: tuple[float, int, int],
        greedy: bool,
        signature: tuple[str, ...],
    ) -> None:
        self.view = view
        """The view of the program (``_cleanup`` leaves one)."""
        self.items = view.items
        self.key = key
        """The rank: ``_rank`` of the estimate and the lines, then the order
        of generation."""
        self.greedy = greedy
        """Whether only the greedy rule chose its copies."""
        self.signature = signature
        self.done = False
        """Whether no copy fits any more."""


def _finish(
    new: list[Item],
    weights: dict[Label, float],
    keep: set[int],
    use_format: bool,
    words: frozenset[str],
    parsed: _Parsed,
    content: Content | None,
) -> tuple[_View, float, int, tuple[str, ...]]:
    """Clean up a program just duplicated, in place: its view, its
    ``_score`` and its signature. Successors are finished on threads
    (``mist.parallel``): this touches nothing but ``new`` and ``parsed``."""
    view = _cleanup(new, keep, use_format, words, parsed, content, invert=False)
    return (view, *_score(new, weights), _signature(view))


def _beam(
    items: list[Item],
    limit: int,
    weights: dict[Label, float],
    keep: set[int],
    use_format: bool,
    width: int,
    variants: bool = True,
    words: frozenset[str] = frozenset(),
    content: Content | None = None,
) -> float:
    """Tail duplication as a beam search. Each state is a cleaned-up
    program; its successors are the program with each of ``_selections``
    duplicated (``_apply``), then cleaned up, all of them at once on
    threads. The ``width`` best distinct ones by ``_score``, the estimated
    instructions executed (which ``_apply`` keeps true), more lines first
    on a tie (``_rank``), go on. The greedy
    line of states always keeps its place, so the result never runs more
    than greedy duplication's by the estimate; the best state seen is kept.
    Copies are made in order and states are compared in order, so threads
    never change the result. Returns the estimate of the program kept.
    ``variants=False`` is greedy duplication alone."""
    from mist.parallel import parallel_map

    order = count()
    parsed = _Parsed()
    start = _View(items, parsed)
    best = _State(
        start, (*_rank(*_score(items, weights)), next(order)), True, _signature(start)
    )
    beam = [best]
    for _ in repeat(None, BEAM_STEPS):
        pool: list[_State] = []
        made: list[tuple[list[Item], int, bool]] = []
        for s in beam:
            if s.done:
                pool.append(s)
                continue
            view = s.view
            room = limit - len(view.pos)
            options = _selections(_candidates(view, weights), room)
            if not variants:
                options = options[:1]
            if not options:
                s.done = True
                pool.append(s)
                continue
            for n, chosen in enumerate(options):
                new = _apply(view, chosen, weights)
                made.append((new, next(order), s.greedy and n == 0))
        finished = parallel_map(
            lambda m: _finish(m[0], weights, keep, use_format, words, parsed, content),
            made,
        )
        for (_, n, greedy), (view, estimate, lines, sig) in zip(
            made, finished, strict=True
        ):
            pool.append(_State(view, (*_rank(estimate, lines), n), greedy, sig))
        pool.sort(key=lambda st: st.key)
        kept: dict[tuple[str, ...], _State] = {}
        for st in pool:
            if st.signature in kept:
                kept[st.signature].greedy |= st.greedy
            else:
                kept[st.signature] = st
        unique = list(kept.values())
        beam = unique[:width]
        greedy = [st for st in unique if st.greedy][:1]
        if greedy and greedy[0] not in beam:
            beam[-1:] = greedy
        best = min([best, *beam], key=lambda st: st.key)
        if all(st.done for st in beam):
            break
    items[:] = best.items
    return best.key[0]


def optimize_mlog(
    items: list[Item],
    limit: int,
    weights: dict[Label, float],
    duplicate: bool = True,
    keep: set[int] | None = None,
    use_format: bool = False,
    width: int = BEAM_WIDTH,
    words: frozenset[str] = frozenset(),
    content: Content | None = None,
    select: bool = False,
) -> float:
    """Apply the rewrites above to ``items`` in place until none applies.
    Tail duplication keeps the program within ``limit`` lines, and which
    jumps it replaces is chosen by a beam search ``width`` states wide
    (``_beam``). ``words`` are the variables that hold packed words
    (``StorageInfo.words``), whose constant bitwise steps chain
    (``_bit_chains``). With ``content``, constant content folds too
    (``_constant_content``). Returns the estimate of the instructions the
    program runs (``_score``)."""
    if width < BEAM_MIN:
        raise ValueError(f"the beam is at least {BEAM_MIN} states wide")
    keep = keep or set()
    # Branches over a jump turn around once tail duplication is done
    # (``_cleanup``).
    invert = not duplicate
    _cleanup(items, keep, use_format, words, content=content, invert=invert)
    while select and _selects(_View(items)):
        _cleanup(items, keep, use_format, words, content=content, invert=invert)
    if _hoist_frames(items, weights):
        _cleanup(items, keep, use_format, words, content=content, invert=invert)
    if duplicate:
        _beam(
            items, limit, weights, keep, use_format, width, words=words, content=content
        )
        _cleanup(items, keep, use_format, words, content=content)
        estimate = _score(items, weights)[0]
    else:
        estimate = _score(items, weights)[0]
    while select and _selects(_View(items)):
        _cleanup(items, keep, use_format, words, content=content)
        estimate = _score(items, weights)[0]
    if _redundant_sets(_View(items), across_calls=True):
        _cleanup(items, keep, use_format, words, content=content)
        estimate = _score(items, weights)[0]
    return estimate
