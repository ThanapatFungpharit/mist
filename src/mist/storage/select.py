"""Storage selection (STORAGE.md §3–§6, M2–M6).

``select_storage`` chooses where every array lives and rewrites the IR so
that no ``elem`` is left:

1. ``copy_array``s are removed where arrays can be merged (M1, ``moves``).
2. Calls are rewritten so that arrays move only through shared layouts and
   ``copy_array`` (M2).
3. Arrays that must share a layout are grouped, each group's strategy is
   chosen by cost (M6), and the groups are laid out: separate variables,
   memory blocks (M4) or keyed variables (M5).
4. Each ``elem`` becomes ``check``s and a ``slot``, ``address`` or ``key``
   (M3), and the program records what it declares.
"""

from __future__ import annotations

import math
from dataclasses import dataclass, field, replace

from mist.ir.interp import table_element
from mist.ir.nodes import (
    ELEM_REF,
    Address,
    Array,
    Bank,
    Block,
    Branch,
    Call,
    Check,
    Cmp,
    Const,
    Copy,
    CopyArray,
    Elem,
    Function,
    Instr,
    Jump,
    Key,
    Keyed,
    Layout,
    Load,
    Memory,
    Mindustry,
    Op,
    Operand,
    OpKind,
    Packed,
    Program,
    Range,
    Return,
    Scalar,
    Slot,
    Spanned,
    StorageInfo,
    Store,
    Symbol,
    Table,
    TableName,
    Text,
    TextRead,
    Unreachable,
    Value,
)
from mist.ir.nodes import Effect as _Effect
from mist.opt.dom import Dominators, Loop, loops
from mist.opt.summary import summarize
from mist.opt.util import indices_in_bounds
from mist.semantics.types import (
    BLOCK,
    BOOL,
    BUILDING,
    ITEM,
    LIQUID,
    NUMBER,
    STR,
    UNIT_TYPE,
    EnumType,
    Type,
)
from mist.storage.content import DEFAULT_VERSION, ContentTable, load
from mist.storage.moves import eliminate_moves
from mist.storage.names import element_name

STRATEGIES = ("scalar", "text", "memory", "keyed", "spanned", "table", "hybrid")
TABLE_STRATEGIES = {
    "full": ("table",),
    "hybrid": ("hybrid",),
    "both": ("table", "hybrid"),
}
FALLBACK_MIN = 263
"""The smallest array a hybrid table takes by default: one past a content
category, which keyed storage would otherwise hold (§5.7)."""
TABLES = ("table", "hybrid")
"""Experimental: on a tie, any other strategy is chosen first."""
TABLE_MAX = 800
"""The most elements a table array takes: its table has a line for each
(less a hybrid's keyed ones) and its declarations one for each six, so
past this the program can't fit a processor's 1000 lines."""
PER_WORD = 53
"""Bits packed in a number: below 2^53 a double holds every integer, and
``shl``, ``shr``, ``and``, ``or`` and ``not`` work on longs (LogicOp), so
they are exact there."""
CHARACTERS = 1 << 16
"""A character's code is below this: ``read`` gives a Java ``char``."""
TEXT_MAX = 4096
"""The most elements a constant string holds (§5.8). The game takes 100 KB
of code (``LogicBlock.maxByteLen``), and a character is written in up to six
bytes: one such string leaves three quarters of it."""
TEXT_TOTAL = 8192
"""The most elements of all the program's constant strings, half the code
the game takes: past it, an array has to live elsewhere."""
DIVISORS = (1, 2, 4, 5, 8, 10, 16, 20, 25, 32, 50, 64, 100, 1000)
"""What the fractions of a constant string may be divided by (§5.8)."""
CAPACITY = {"cell": 64, "bank": 512}
CONTENT_TYPE = {"item": ITEM, "liquid": LIQUID, "block": BLOCK, "unit": UNIT_TYPE}


def _text(values: list[float]) -> Text | None:
    """``values`` as characters: as they are, or with one operation after
    the read, a subtraction or a division that gives each value back
    exactly. ``None`` if neither does."""
    low = min(values)
    if all(v.is_integer() for v in values):
        offset = 0 if low >= 0 and max(values) < CHARACTERS else -int(low)
        if max(values) + offset >= CHARACTERS or abs(low) > 2.0**52:
            return None
        return Text(tuple(int(v) + offset for v in values), offset)
    for d in DIVISORS:
        codes = [round(v * d) for v in values]
        if all(
            0 <= c < CHARACTERS and c / d == v
            for c, v in zip(codes, values, strict=True)
        ):
            return Text(tuple(codes), divisor=d)
    return None


class StorageError(Exception):
    """No storage fits an array, or a program needs storage not built yet."""


class _Repack(StorageError):
    """A group chosen for some storage didn't fit what the others left: it
    may still be packed (STORAGE.md §5.5)."""

    def __init__(self, group: _Group, message: str):
        super().__init__(message)
        self.group = group


@dataclass(frozen=True)
class Options:
    memory: tuple[str, ...] = ()
    """Linked memory blocks the program may use, e.g. ``("cell1",)`` (M4)."""
    version: str = DEFAULT_VERSION
    """The game version whose content table keyed arrays use (M5)."""
    prefer: str | None = None
    """For tests: use this strategy wherever it is possible."""
    pack: bool = False
    """Pack ``bool`` arrays into bits wherever they can be, not only where
    the cost model picks it (research/ARRAY-GAP.md D1)."""
    prefer_size: bool = False
    """Compare candidates by program size first, then by steps (M6)."""
    tables: str | None = None
    """``@counter`` tables of variable names (§5.7): ``"full"`` or
    ``"hybrid"`` makes that form an ordinary candidate, ``"both"`` makes
    both. ``None``, the default: a hybrid only as a fallback, for an array
    nothing else holds (``FALLBACK_MIN`` to ``TABLE_MAX`` elements, not
    ``bool``)."""
    strip_mine: bool = True
    """Split counted loops over spanned and packed arrays at their parts'
    boundaries (§5.6)."""
    split: int = 0
    """The most instructions the program may have with jump tables at array
    accesses (§5.9), 0 for none. The compiler tries several."""
    branches: bool = True
    """Whether an arm of such a table may end with the block's branch. The
    compiler tries both."""
    memory_keeps_object: bool = True
    """Take memory to keep ``null`` and every other value: strings, content,
    units and buildings (STORAGE.md §8.4). Build 160, the target
    (research/ARRAY-GAP.md D2), does (``MemoryBlock.read``/``write`` keep
    ``objval``); ``False`` targets a build whose memory holds numbers only.
    A program that relies on it starts with a build guard (CODEGEN.md G9)."""


def block_capacity(name: str) -> int:
    for prefix, capacity in CAPACITY.items():
        if name.startswith(prefix):
            return capacity
    raise StorageError(
        f"memory block '{name}': the name must start with 'cell' (64 numbers) "
        "or 'bank' (512 numbers)"
    )


# Groups of arrays that share a layout.


class _Groups:
    def __init__(self) -> None:
        self.parent: dict[Array, Array] = {}

    def find(self, a: Array) -> Array:
        self.parent.setdefault(a, a)
        while self.parent[a] is not a:
            self.parent[a] = self.parent[self.parent[a]]
            a = self.parent[a]
        return a

    def union(self, a: Array, b: Array) -> None:
        ra, rb = self.find(a), self.find(b)
        if ra is not rb:
            self.parent[ra] = rb


@dataclass(eq=False)
class _Group:
    arrays: list[Array]
    elems: list[tuple[Elem, float]] = field(default_factory=list)
    """Each ``elem`` of the group, with its weight: how many times it is
    expected to run (``_weights``)."""
    accesses: list[float] = field(default_factory=list)
    """The weight of each ``load`` and ``store``."""
    copies: list[tuple[CopyArray, float]] = field(default_factory=list)
    """Copies into the group, with their weight."""
    ops: list[tuple[Load | Store, Elem, float]] = field(default_factory=list)
    """Each ``load`` and ``store``, its ``elem`` and its weight."""
    sources: list[CopyArray] = field(default_factory=list)
    """Copies out of the group."""
    stored: list[Operand] = field(default_factory=list)
    copied_from: list[Array] = field(default_factory=list)
    text: Text | None = None
    """The constant string that could hold the group (§5.8)."""

    @property
    def element(self) -> Type:
        return self.arrays[0].element

    @property
    def dims(self) -> tuple[int, ...]:
        return self.arrays[0].dims

    @property
    def size(self) -> int:
        return self.arrays[0].size

    @property
    def hint(self) -> str:
        return next((a.hint for a in self.arrays if a.hint), "array")


def _items(f: Function) -> list[Instr | object]:
    return [x for b in f.blocks for x in [*b.instrs, b.terminator]]


def _functions(program: Program) -> list[Function]:
    return [*program.functions.values(), program.main]


def _recursive(program: Program) -> set[str]:
    calls = {
        name: {i.function for i in _items(f) if isinstance(i, Call)}
        for name, f in program.functions.items()
    }
    found = set()
    for start, callees in calls.items():
        seen: set[str] = set()
        work = list(callees)
        while work:
            g = work.pop()
            if g == start:
                found.add(start)
                break
            if g not in seen and g in calls:
                seen.add(g)
                work.extend(calls[g])
    return found


def _local_arrays(f: Function) -> list[Array]:
    """The arrays ``f`` uses that aren't its parameters, in the order they
    first appear. An ``Array`` hashes by identity, so a set of them, or a
    sort by ``id``, would order them by address and change the program
    from one run to the next."""
    params = {p for p in f.params if isinstance(p, Array)}
    found: dict[Array, None] = {}
    for i in _items(f):
        match i:
            case Elem(array=a):
                found[a] = None
            case CopyArray(dest=d, src=s):
                found.update(dict.fromkeys((d, s)))
            case Call(dests=dests, args=args):
                found.update(
                    dict.fromkeys(a for a in [*dests, *args] if isinstance(a, Array))
                )
            case Return(values=values):
                found.update(dict.fromkeys(v for v in values if isinstance(v, Array)))
    return [a for a in found if a not in params]


# M2: calls.


def _rewrite_calls(program: Program, groups: _Groups) -> None:
    summaries = summarize(program)
    # Each callee parameter shares its argument's layout if it only ever
    # receives one array.
    received: dict[tuple[str, int], set[Array]] = {}
    for f in _functions(program):
        for i in _items(f):
            if isinstance(i, Call):
                for n, a in enumerate(i.args):
                    if isinstance(a, Array):
                        received.setdefault((i.function, n), set()).add(a)
    # Arguments are compared by group, not by `Array`: a function that passes
    # its own array parameter on passes the caller's array, once that
    # parameter shares the caller's layout. Sharing one parameter can let
    # another share, so this runs until nothing changes.
    shared: set[tuple[str, int]] = set()
    recursive = _recursive(program)
    changed = True
    while changed:
        changed = False
        for (name, n), arrays in received.items():
            if (name, n) in shared:
                continue
            param = program.functions[name].params[n]
            assert isinstance(param, Array)
            roots = {groups.find(a) for a in arrays} - {groups.find(param)}
            if len(roots) <= 1:
                for a in arrays:
                    groups.union(param, a)
                shared.add((name, n))
                changed = True
    for name, n in received:
        if (name, n) not in shared and name in recursive:
            # A copy into the parameter would overwrite it for the calls
            # still active (§3).
            raise StorageError(
                f"function '{name}' is recursive and is passed different arrays "
                "as one parameter, which isn't supported: each call would need "
                "the array copied in and saved for the calls still active"
            )
    # One result array per array result (§3).
    results: dict[tuple[str, int], Array] = {}
    for name, f in program.functions.items():
        returns = [i for i in _items(f) if isinstance(i, Return)]
        for n, shape in enumerate(f.results):
            if isinstance(shape, Type):
                continue
            values = {r.values[n] for r in returns}
            if len(values) == 1:
                (only,) = values
                assert isinstance(only, Array)
                results[name, n] = only
                continue
            result = Array(shape.element, shape.dims, f"{name}.result")
            results[name, n] = result
            for b in f.blocks:
                t = b.terminator
                if isinstance(t, Return):
                    v = t.values[n]
                    assert isinstance(v, Array)
                    b.instrs.append(CopyArray(result, [], v, []))
                    t.values[n] = result
    # Copy in, copy out, and copy results to their destinations.
    for f in _functions(program):
        for b in f.blocks:
            out: list[Instr] = []
            for i in b.instrs:
                if not isinstance(i, Call):
                    out.append(i)
                    continue
                callee = program.functions[i.function]
                after: list[Instr] = []
                for n, a in enumerate(i.args):
                    if isinstance(a, Array) and (i.function, n) not in shared:
                        p = callee.params[n]
                        assert isinstance(p, Array)
                        out.append(CopyArray(p, [], a, []))
                        if n in summaries[i.function].writes:
                            after.append(CopyArray(a, [], p, []))
                out.append(i)
                arrays = [d for d in i.dests if isinstance(d, Array)]
                array_results = [
                    n for n, s in enumerate(callee.results) if not isinstance(s, Type)
                ]
                for d, n in zip(arrays, array_results, strict=True):
                    after.append(CopyArray(d, [], results[i.function, n], []))
                out.extend(after)
            b.instrs = out


# M6: costs.


@dataclass(frozen=True)
class Cost:
    size: float
    """Instructions in the program."""
    executed: float
    """Instructions executed, each counted by its weight (``_weights``)."""

    def __add__(self, other: Cost) -> Cost:
        return Cost(self.size + other.size, self.executed + other.executed)

    def key(self, prefer_size: bool) -> tuple[float, float]:
        """Steps first, size breaking ties; or size first (M6)."""
        if prefer_size:
            return (self.size, self.executed)
        return (self.executed, self.size)


DEFAULT_TRIPS = 10
"""The trips assumed of a loop whose counter's range isn't known."""
MAX_WEIGHT = 1e9


def _trips(loop: Loop, preds: list[Block]) -> float:
    """How many times ``loop`` is expected to run: the span of a counter's
    range, divided by its step, or ``DEFAULT_TRIPS``. Only the counter the
    header tests is used: another parameter's range says little about when
    the loop stops (``while p * p <= n`` with ``p`` up to ``n``)."""
    params = loop.header.params
    t = loop.header.terminator
    tested = (
        [x for x in (t.left, t.right) if x in params] if isinstance(t, Branch) else []
    )
    for x in tested:
        assert isinstance(x, Value) and isinstance(t, Branch)
        k = params.index(x)
        span = _span(x, k, t, loop, preds)
        if span is None:
            continue
        steps = [
            _step(back.edge.args[k], x, loop)
            for latch in loop.latches
            if isinstance(back := latch.terminator, Jump)
            and back.edge.target is loop.header
        ]
        if steps and all(s is not None for s in steps):
            step = min(s for s in steps if s is not None)
            return max(1.0, span / step)
    return DEFAULT_TRIPS


def _span(x: Value, k: int, t: Branch, loop: Loop, preds: list[Block]) -> float | None:
    """How far counter ``x`` (header parameter ``k``) can move: its range,
    or, with none (as for a counter strength reduction made), from its
    constant start to the constant it is compared with."""
    r = x.range
    if r is not None and math.isfinite(r.hi - r.lo):
        return r.hi - r.lo
    bound = t.right if t.left is x else t.left
    starts = [
        e.args[k]
        for b in preds
        if b not in loop.blocks and b.terminator is not None
        for e in b.terminator.edges()
        if e.target is loop.header
    ]
    numbers = [
        c.value
        for c in [bound, *starts]
        if isinstance(c, Const)
        and isinstance(c.value, (int, float))
        and not isinstance(c.value, bool)
    ]
    if len(starts) != 1 or len(numbers) != 2 or not all(map(math.isfinite, numbers)):
        return None
    return abs(numbers[0] - numbers[1])


def _step(v: Operand, x: Value, loop: Loop) -> float | None:
    """The least ``c`` of ``v = x + c``, when it is positive: a constant,
    or a value whose range is known."""
    for b in loop.blocks:
        for i in b.instrs:
            if not (isinstance(i, Op) and i.dest is v and i.kind is OpKind.ADD):
                continue
            if len(i.args) != 2 or x not in i.args:
                return None
            c = i.args[1] if i.args[0] is x else i.args[0]
            if (
                isinstance(c, Const)
                and isinstance(c.value, (int, float))
                and not isinstance(c.value, bool)
                and c.value > 0
            ):
                return float(c.value)
            if isinstance(c, Value) and c.range is not None and c.range.lo > 0:
                return c.range.lo
            return None
    return None


def _weights(f: Function) -> dict[Block, float]:
    """Each block's weight: the product of its loops' trips."""
    weight = {b: 1.0 for b in f.blocks}
    dom = Dominators(f)
    for loop in loops(dom):
        trips = _trips(loop, dom.preds[loop.header])
        for b in loop.blocks:
            weight[b] = min(MAX_WEIGHT, weight[b] * trips)
    return weight


def _run_time(group: _Group) -> float:
    """How many times an element at a run-time index is expected to be
    selected: what it costs, in steps, not to have base 0 (§5.3)."""
    return sum(
        weight
        for elem, weight in group.elems
        if any(isinstance(x, Value) for x in elem.indices)
    )


def _dynamic_parts(elem: Elem) -> tuple[int, int]:
    """Instructions to turn ``elem``'s indices into one truncated linear
    index: truncations, then a multiply and an add per further dimension.
    A one-dimensional index is usually truncated by the access itself
    (``_Emitter.linear``), so it counts none."""
    if len(elem.indices) == 1:
        return 0, 0
    trunc = sum(
        1
        for x in elem.indices
        if isinstance(x, Value) and not (x.range is not None and x.range.integer)
    )
    return trunc, 2 * (len(elem.indices) - 1)


def cost(group: _Group, strategy: str, keyed_room: int = 0) -> Cost:
    """``keyed_room``: for a hybrid table, how many elements a free content
    category would key."""
    size = executed = 0.0

    def add(n: float, weight: float) -> None:
        nonlocal size, executed
        size += n
        executed += n * weight

    prefix = min(keyed_room, group.size) // 2 * 2 if strategy == "hybrid" else 0
    keyed_share = prefix / group.size if group.size else 0.0
    if strategy == "text":
        return _text_cost(group)
    for elem, weight in group.elems:
        dynamic = any(isinstance(x, Value) for x in elem.indices)
        if strategy == "scalar" or not dynamic:
            continue
        trunc, linear = _dynamic_parts(elem)
        if strategy in ("table", "hybrid"):
            # A table call: set the index, and -2, the return address, the
            # jump in, select, the jump back, the copy of the name: seven
            # steps, five lines. A hybrid's keyed elements: a jump to the
            # table side, lookup, sensor, a jump past it.
            steps = (
                7.0 if strategy == "table" else 4 * keyed_share + 8 * (1 - keyed_share)
            )
            lines = 5 if strategy == "table" else 9
            if prefix >= group.size:
                steps, lines = 2.0, 2  # keyed throughout: lookup and sensor
            size += trunc + linear + lines
            executed += (trunc + linear + steps) * weight
            continue
        # memory: an add; keyed: lookup and sensor; spanned: shr, the
        # table's read (and an add), and.
        per = {"memory": 1, "keyed": 2, "spanned": 4}[strategy]
        add(trunc + linear + per, weight)
    per_access = 0 if strategy == "scalar" else 1
    for weight in group.accesses:
        add(per_access, weight)
    inits = _initial_stores(group)
    if strategy != "scalar" and inits > FILL_LOOP:
        # Past the limit, code generation writes an initialization as a
        # loop (``codegen.generate``): a few lines, three steps an element,
        # ten through a table.
        size -= inits - 4
        executed += (9 if strategy in ("table", "hybrid") else 2) * inits
    for c, weight in group.copies:
        n = math.prod(c.src.dims[len(c.src_indices) :])
        add((1 if strategy == "scalar" else 2) * n, weight)
    if strategy == "keyed":
        add(math.ceil(group.size / 6), 1)
    if strategy == "spanned":
        add(4, 1)  # the table, written on the first run
    if strategy in ("table", "hybrid"):
        # The declarations, run once, and the table: two lines a pair.
        add(math.ceil(group.size / 6), 1)
        size += group.size - prefix
    return Cost(size, executed)


FIRST_RUN = 4
"""Steps a program with a constant string pays to guard the build and hold
the string in a variable, on the first run (CODEGEN.md G9)."""


def _text_cost(group: _Group) -> Cost:
    """A constant string (§5.8): one read per element selected, and one
    operation more for content, an offset or a divisor. Each is counted an
    add dearer than that, as ``cost`` counts memory's, whose base is usually
    0: what matters is how the two compare. The initialization is gone."""
    size = executed = 0.0
    extra = 2 if group.text is not None and _adjusted(group.text) else 1
    for elem, weight in group.elems:
        if not any(isinstance(x, Value) for x in elem.indices):
            continue
        trunc, linear = _dynamic_parts(elem)
        n = trunc + linear + extra + 1
        size += n
        executed += n * weight
    return Cost(size, executed + FIRST_RUN)


def _adjusted(t: Text) -> bool:
    """Whether a character needs an operation to become its element."""
    return t.offset != 0 or t.divisor != 1 or t.category is not None


FILL_LOOP = 1000
"""Above this many initial stores, the program can't hold them unrolled."""


def _initial_stores(group: _Group) -> int:
    """The constant stores at constant indices outside loops: what
    code generation may write as fill loops."""
    return sum(
        1
        for op, elem, weight in group.ops
        if isinstance(op, Store)
        and weight <= 1
        and isinstance(op.value, Const)
        and all(isinstance(x, Const) for x in elem.indices)
    )


def _shares_a_head_table(arrays: list[Array], info: StorageInfo) -> bool:
    heads = {sp.table for sp in info.spans if sp.table_base == 0}
    return any(isinstance(a.layout, Memory) and a.layout.block in heads for a in arrays)


def _is_const(x: Operand) -> bool:
    return isinstance(x, Const)


def packed_overhead(group: _Group) -> tuple[_Group, Cost]:
    """What packing ``group`` costs beyond its word accesses, and the
    group of word accesses: a word ``load`` per read, a ``load`` and a
    ``store`` per write; one ``store`` per word for a run of constant
    stores at constant indices outside loops, as an initialization is
    merged (§5.5)."""
    size = executed = 0.0

    def add(n: float, weight: float) -> None:
        nonlocal size, executed
        size += n
        executed += n * weight

    words = _Group([], stored=[Const(0, NUMBER)])
    init: set[int] = set()
    for op, elem, weight in group.ops:
        constant = all(_is_const(x) for x in elem.indices)
        if (
            isinstance(op, Store)
            and constant
            and _is_const(op.value)
            and weight <= 1
            and len(elem.indices) == 1
        ):
            x = elem.indices[0]
            assert isinstance(x, Const) and isinstance(x.value, (int, float))
            init.add(int(x.value) // PER_WORD)
            continue
        words.elems.append((elem, weight))
        if not constant:
            # idiv and mod, and or i 0 unless i isn't negative.
            x = elem.indices[0] if len(elem.indices) == 1 else None
            plain = isinstance(x, Value) and x.range is not None and x.range.lo >= 0
            add(2 if plain else 3, weight)
        if isinstance(op, Load):
            words.accesses.append(weight)
            add(1 if constant else 2, weight)  # shr and and
        else:
            words.accesses += [weight, weight]
            if isinstance(op.value, Const):
                add(2 if op.value.value else 3, weight)  # shl, or / not, and
            else:
                add(5, weight)
            if constant:
                add(-1, weight)  # the mask folds
    words.accesses += [1.0] * len(init)
    return words, Cost(size, executed)


# Choosing and laying out.


def _never_null(x: Operand) -> bool:
    if isinstance(x, Const):
        return True
    if isinstance(x, Value):
        return x.type != NUMBER or x.range is not None
    return isinstance(x, Symbol) and x.type != NUMBER


def _flat(e: Elem) -> int | None:
    """The row-major index of constant indices, or ``None``."""
    flat = 0
    for x, size in zip(e.indices, e.array.dims, strict=True):
        if not (isinstance(x, Const) and isinstance(x.value, (int, float))):
            return None
        flat = flat * size + math.trunc(x.value)
    return flat


class _Selector:
    def __init__(self, program: Program, options: Options):
        self.program = program
        self.options = options
        self.table: ContentTable = load(options.version)
        self.groups = _Groups()
        self.words: dict[int, tuple[Array, _Group]] = {}
        """Each packed group's words and their group."""
        recursive = _recursive(program)
        self.saved: set[Array] = set()
        for name in recursive:
            f = program.functions[name]
            self.saved.update(_local_arrays(f))
            self.saved |= {p for p in f.params if isinstance(p, Array)}

    def collect(self) -> list[_Group]:
        members: dict[Array, list[Array]] = {}
        every: list[Array] = []
        for f in _functions(self.program):
            arrays = [p for p in f.params if isinstance(p, Array)]
            arrays += _local_arrays(f)
            for a in arrays:
                if a not in members:
                    members[a] = []
                    every.append(a)
        by_root: dict[Array, _Group] = {}
        for a in every:
            root = self.groups.find(a)
            by_root.setdefault(root, _Group([])).arrays.append(a)
        group_of = {a: by_root[self.groups.find(a)] for a in every}
        for f in _functions(self.program):
            depth = _weights(f)
            elem_array: dict[Value, Array] = {}
            elems: dict[Value, Elem] = {}
            for b in f.blocks:
                for i in b.instrs:
                    match i:
                        case Elem(array=a):
                            elem_array[i.dest] = a
                            elems[i.dest] = i
                            group_of[a].elems.append((i, depth[b]))
                        case Load(elem=e):
                            g = group_of[elem_array[e]]
                            g.accesses.append(depth[b])
                            g.ops.append((i, elems[e], depth[b]))
                        case Store(elem=e, value=v):
                            g = group_of[elem_array[e]]
                            g.accesses.append(depth[b])
                            g.ops.append((i, elems[e], depth[b]))
                            g.stored.append(v)
                        case CopyArray(dest=d, src=s):
                            group_of[d].copies.append((i, depth[b]))
                            group_of[d].copied_from.append(s)
                            group_of[s].sources.append(i)
        self.group_of = group_of
        return list({id(g): g for g in by_root.values()}.values())

    def eligible(self, g: _Group) -> dict[str, str]:
        """Why each strategy is ruled out; a strategy not in the result is
        possible."""
        why: dict[str, str] = {}
        constant = all(
            isinstance(x, Const) for e, _ in g.elems for x in e.indices
        ) and all(
            isinstance(x, Const)
            for c in [*(c for c, _ in g.copies), *g.sources]
            for x in [*c.dest_indices, *c.src_indices]
        )
        if not constant:
            why["scalar"] = "it is indexed at run time"
        g.text, reason = self.text(g)
        if g.text is None:
            why["text"] = reason
        if not (
            g.element in (NUMBER, BOOL)
            or isinstance(g.element, EnumType)
            or self.options.memory_keeps_object
        ):
            why["memory"] = f"memory blocks hold numbers, not {g.element}"
        elif not self.options.memory:
            why["memory"] = "no memory block is given (--memory)"
        elif g.size > max(block_capacity(m) for m in self.options.memory):
            why["memory"] = f"{g.size} elements don't fit a memory block"
        elif (
            g.element == NUMBER
            and not self.options.memory_keeps_object
            and not self.non_null(g)
        ):
            why["memory"] = (
                "it may hold null, which memory might not keep (STORAGE.md §8.4)"
            )
        span = self.span_capacity()
        if not self.options.memory_keeps_object:
            why["spanned"] = (
                "spanning memory blocks needs memory that keeps objects (build 160)"
            )
        elif not self.options.memory:
            why["spanned"] = "no memory block is given (--memory)"
        elif g.size <= max(block_capacity(m) for m in self.options.memory):
            why["spanned"] = "it fits one memory block"
        elif g.size > span:
            why["spanned"] = (
                f"{g.size} elements don't fit the memory blocks given "
                f"({span} numbers, with room for the table)"
            )
        capacity = max((len(n) for n in self.table.categories.values()), default=0)
        if g.size > capacity:
            why["keyed"] = (
                f"{g.size} elements need more keys than a content category has "
                f"({capacity} in game version {self.table.version})"
            )
        allowed = TABLE_STRATEGIES.get(self.options.tables or "", ())
        for s in ("table", "hybrid"):
            if not self.options.memory_keeps_object:
                why[s] = "a table's select needs build 160"
            elif g.size > TABLE_MAX:
                why[s] = f"{g.size} elements would make a table past {TABLE_MAX} lines"
            elif s not in allowed:
                why[s] = (
                    "a hybrid table is only a fallback, for arrays of "
                    f"{FALLBACK_MIN} to {TABLE_MAX} elements that aren't bool"
                    if s == "hybrid"
                    else "full tables are experimental (--tables)"
                )
        return why

    def text(self, g: _Group) -> tuple[Text | None, str]:
        """The constant string that holds ``g``, or ``None`` and why not
        (§5.8). Every store gives an element the one constant it ever holds,
        so a read sees it whenever it runs: the checker's definite
        assignment (SEMANTICS.md S10) puts each read after the stores."""
        if not self.options.memory_keeps_object:
            return None, "read on a string needs build 160"
        if g.copies or g.sources:
            return None, "it is copied whole"
        if g.size > TEXT_MAX:
            return None, f"{g.size} elements make a string past {TEXT_MAX}"
        stores = [(i, e) for i, e, _ in g.ops if isinstance(i, Store)]
        written: dict[int, Operand] = {}
        for i, e in stores:
            k = _flat(e)
            if k is None or not 0 <= k < g.size:
                return None, "it is written at run time"
            if not isinstance(i.value, (Const, Symbol)):
                return None, "it holds values that aren't constant"
            if written.setdefault(k, i.value) != i.value:
                return None, "an element changes"
        if not written:
            return None, "nothing is stored in it"
        codes = {k: self.character(v, g.element) for k, v in written.items()}
        values = {k: v for k, v in codes.items() if v is not None}
        if len(values) != len(codes):
            return None, f"a character can't stand for each {g.element}"
        # An element without a store is never read: optimization removed it.
        some = next(iter(values.values()))
        category = next((c for c, t in CONTENT_TYPE.items() if t == g.element), None)
        found = _text([values.get(k, some) for k in range(g.size)])
        if found is None:
            return None, "its numbers don't fit characters"
        return replace(found, category=category), ""

    def character(self, x: Operand, t: Type) -> float | None:
        """The number that stands for constant ``x`` in a string."""
        if isinstance(x, Symbol):
            for c, content in CONTENT_TYPE.items():
                names = self.table.categories.get(c, ())
                if t == content and x.type == content and x.name in names:
                    return float(names.index(x.name))
            return None
        assert isinstance(x, Const)
        if isinstance(t, EnumType):
            return float(self.program.enums[t.name].index(str(x.value)))
        if t == BOOL or t == NUMBER:
            return float(x.value)
        return None

    def fallback(self, g: _Group) -> bool:
        """Whether ``g``, which nothing else holds, takes a hybrid table by
        default (§5.7): only without ``--tables`` (which decides by itself),
        for build 160, and only a non-``bool`` array of ``FALLBACK_MIN`` to
        ``TABLE_MAX`` elements."""
        return (
            self.options.tables is None
            and self.options.memory_keeps_object
            and g.element != BOOL
            and FALLBACK_MIN <= g.size <= TABLE_MAX
        )

    def packable(self, g: _Group) -> str | None:
        """Why ``g`` can't be packed, or ``None`` if it can."""
        if g.element != BOOL:
            return f"only bool arrays are packed, not {g.element}"
        if g.copies or g.sources:
            return "it is copied whole"
        if any(a in self.saved for a in g.arrays):
            return "a recursive function saves it"
        return None

    def pack(self, g: _Group, chosen: dict[int, str]) -> Array | None:
        """Give ``g`` an array of words, choose the words' storage, and
        return the words; ``None`` if no storage fits them."""
        words = Array(NUMBER, (-(-g.size // PER_WORD),), f"{g.hint}.words")
        wg = _Group(
            [words], list(g.elems), list(g.accesses) * 2, stored=[Const(0, NUMBER)]
        )
        why = self.eligible(wg)
        possible = [s for s in STRATEGIES if s not in why]
        if not possible:
            return None
        chosen[id(wg)] = min(
            possible, key=lambda s: (self.key(self.cost(wg, s)), s in TABLES, s)
        )
        self.words[id(g)] = (words, wg)
        return words

    def plain(self, g: _Group) -> bool:
        """Whether memory holding numbers only would take ``g`` too."""
        if g.element == BOOL or isinstance(g.element, EnumType):
            return True
        return g.element == NUMBER and self.non_null(g)

    def span_capacity(self) -> int:
        """The most elements one array can span: the blocks of the largest
        size given, less its table's entries."""
        if not self.options.memory:
            return 0
        c = max(block_capacity(m) for m in self.options.memory)
        k = sum(1 for m in self.options.memory if block_capacity(m) == c)
        return k * c - k

    def non_null(self, g: _Group, seen: frozenset[int] = frozenset()) -> bool:
        if id(g) in seen:
            return True
        if not all(_never_null(v) for v in g.stored):
            return False
        return all(
            self.non_null(self.group_of[s], seen | {id(g)}) for s in g.copied_from
        )

    def choose(self, groups: list[_Group]) -> dict[int, str]:
        chosen: dict[int, str] = {}
        characters = 0
        for g in groups:
            if not g.accesses and not g.copies and not g.sources:
                # Only bounds-checked: the elements are never read or
                # written, so the array needs no storage.
                chosen[id(g)] = "none"
                continue
            why = self.eligible(g)
            if "text" not in why and characters + g.size > TEXT_TOTAL:
                why["text"] = f"the program's strings would pass {TEXT_TOTAL} elements"
            possible = [s for s in STRATEGIES if s not in why]
            packable = self.packable(g)
            forced = self.options.prefer in possible
            if packable is None and (
                self.options.pack
                or not possible
                or (not forced and self.packing_is_cheaper(g, possible))
            ):
                words = self.pack(g, chosen)
                if words is not None:
                    chosen[id(g)] = "packed"
                    continue
            if not possible and self.fallback(g):
                # Every other strategy failed, packing included (§5.7).
                chosen[id(g)] = "hybrid"
                continue
            if not possible:
                reasons = "; ".join(f"{s}: {why[s]}" for s in STRATEGIES)
                if packable is not None:
                    reasons += f"; packed: {packable}"
                else:
                    reasons += "; packed: its words fit no storage either"
                raise StorageError(f"no storage fits array '{g.hint}' ({reasons})")
            if forced:
                assert self.options.prefer is not None  # it is in ``possible``
                chosen[id(g)] = self.options.prefer
            else:
                chosen[id(g)] = min(
                    possible, key=lambda s: (self.key(self.cost(g, s)), s in TABLES, s)
                )
            if chosen[id(g)] == "text":
                characters += g.size
        return chosen

    def key(self, c: Cost) -> tuple[float, float]:
        return c.key(self.options.prefer_size)

    def cost(self, g: _Group, strategy: str) -> Cost:
        room = max((len(n) for n in self.table.categories.values()), default=0)
        return cost(g, strategy, room)

    def packing_is_cheaper(self, g: _Group, possible: list[str]) -> bool:
        """Whether packing ``g``, its words in their cheapest storage, costs
        less than every unpacked candidate (M6)."""
        packed = self.packed_cost(g)
        if packed is None:
            return False
        best = min(self.key(self.cost(g, s)) for s in possible)
        return self.key(packed) < best

    def packed_cost(self, g: _Group) -> Cost | None:
        words, overhead = packed_overhead(g)
        words.arrays = [Array(NUMBER, (-(-g.size // PER_WORD),), f"{g.hint}.words")]
        why = self.eligible(words)
        possible = [s for s in STRATEGIES if s not in why]
        if not possible:
            return None
        return min((self.cost(words, s) for s in possible), key=self.key) + overhead

    def layout(
        self, groups: list[_Group], chosen: dict[int, str], head_tables: bool = True
    ) -> StorageInfo:
        packed = [g for g in groups if chosen[id(g)] == "packed"]
        groups = [g for g in groups if g not in packed]
        groups += [self.words[id(g)][1] for g in packed]
        layouts: dict[int, Layout] = {}
        room = {m: block_capacity(m) for m in self.options.memory}
        used: dict[str, int] = {}
        # Spanned: whole blocks of the largest size, largest array first;
        # the table goes in the room the data leaves, or any block's.
        spans: list[Spanned] = []
        data: list[tuple[_Group, tuple[str, ...]]] = []
        for g in sorted(groups, key=lambda g: -g.size):
            if chosen[id(g)] != "spanned":
                continue
            c = max(block_capacity(m) for m in self.options.memory)
            free = [m for m in room if block_capacity(m) == c and room[m] == c]
            k = -(-g.size // c)
            if len(free) < k:
                raise _Repack(
                    g, f"array '{g.hint}' needs {k} free memory blocks of {c} numbers"
                )
            blocks = tuple(free[:k])
            for m in blocks:
                room[m] = 0
                used[m] = c
            room[blocks[-1]] = k * c - g.size
            data.append((g, blocks))
        for g, blocks in data:
            k = len(blocks)
            c = block_capacity(blocks[0])
            # At the head of an unused block, the smallest, the table is
            # read at the part itself, with no add (STORAGE.md §5.4); else in
            # the room the data leaves, or any block's.
            unused = sorted(
                (m for m in room if room[m] == block_capacity(m) >= k),
                key=block_capacity,
            )
            heads = unused[:1] if head_tables else []
            table = next((m for m in [*heads, blocks[-1], *room] if room[m] >= k), None)
            if table is None:
                raise _Repack(
                    g, f"array '{g.hint}' has no room left for its table of {k} blocks"
                )
            base = block_capacity(table) - room[table]
            room[table] -= k
            used[table] = block_capacity(table)
            layout = Spanned(blocks, c, table, base)
            layouts[id(g)] = layout
            spans.append(layout)
        # Memory: largest first, first fit; what doesn't fit goes keyed.
        for g in sorted(groups, key=lambda g: -g.size):
            if chosen[id(g)] != "memory":
                continue
            block = next((m for m in room if room[m] >= g.size), None)
            if block is None:
                if "keyed" in self.eligible(g):
                    raise _Repack(
                        g,
                        f"array '{g.hint}' doesn't fit the memory left, "
                        "and can't be keyed",
                    )
                chosen[id(g)] = "keyed"
                continue
            base = block_capacity(block) - room[block]
            room[block] -= g.size
            used[block] = block_capacity(block)
            layouts[id(g)] = Memory(block, base)
        # Keyed: largest first, into the category with the most room.
        keyed = sorted(
            (g for g in groups if chosen[id(g)] == "keyed"), key=lambda g: -g.size
        )
        members: dict[str, list[_Group]] = {c: [] for c in self.table.categories}
        for g in keyed:
            fits = [
                c
                for c, names in self.table.categories.items()
                if g.size + sum(m.size for m in members[c]) <= len(names)
            ]
            if not fits:
                raise _Repack(
                    g,
                    f"array '{g.hint}' doesn't fit the content categories left "
                    "for keyed arrays",
                )
            # Only one array of a category is at base 0, and the others pay
            # to add theirs: share where that adds the fewest steps.
            best = min(
                fits,
                key=lambda c: (
                    min(max(map(_run_time, members[c]), default=0.0), _run_time(g)),
                    len(members[c]),
                    -len(self.table.categories[c]),
                ),
            )
            members[best].append(g)
        declared: set[str] = set()
        for c, gs in members.items():
            names = self.table.categories[c]
            base = 0
            for g in sorted(gs, key=_run_time, reverse=True):
                layouts[id(g)] = Keyed(c, base)
                declared.update(names[base : base + g.size])
                base += g.size
        n = 0
        for g in groups:
            if chosen[id(g)] == "scalar":
                layouts[id(g)] = Scalar(n)
                n += 1
        # Tables (§5.7): a hybrid keys what a category left free holds.
        free = [c for c, gs in members.items() if not gs]
        for g in sorted(groups, key=lambda g: -g.size):
            if chosen[id(g)] not in ("table", "hybrid"):
                continue
            keyed, prefix = None, 0
            if chosen[id(g)] == "hybrid" and free:
                keyed = max(free, key=lambda c: len(self.table.categories[c]))
                free.remove(keyed)
                prefix = min(len(self.table.categories[keyed]), g.size) // 2 * 2
                members[keyed] = [g]  # the category is in use
            layout = Table(n, g.size, keyed if prefix else None, prefix)
            n += 1
            layouts[id(g)] = layout
            for k in range(g.size):
                name = table_element(layout, k, self.table.categories)
                assert name is not None
                declared.add(name)
        for g in groups:
            if chosen[id(g)] == "text":
                assert g.text is not None
                layouts[id(g)] = g.text
            for a in g.arrays:
                a.layout = layouts.get(id(g))
        for g in packed:
            words, _ = self.words[id(g)]
            for a in g.arrays:
                a.layout = Packed(words, PER_WORD, 1)
        return StorageInfo(
            dict(self.table.categories),
            frozenset(declared),
            used,
            self.options.memory_keeps_object,
            frozenset(c for c, gs in members.items() if gs),
            tuple(spans),
            tuple((g.hint, g.size, self.words[id(g)][0].size) for g in packed),
            tuple((g.hint, g.size) for g in groups if chosen[id(g)] == "text"),
            bool(spans)
            or any(chosen[id(g)] == "memory" and not self.plain(g) for g in groups),
            frozenset(
                name
                for g in packed
                for name in _variable_names(self.words[id(g)][0], self.table)
            ),
        )


def _variable_names(array: Array, table: ContentTable) -> list[str]:
    """The processor variables that hold the elements of ``array``: none
    when it lives in memory."""
    match array.layout:
        case Scalar():
            return [element_name(array.layout, k) for k in range(array.size)]
        case Keyed(category=c, base=base):
            return list(table.categories[c][base : base + array.size])
        case Table():
            found = [
                table_element(array.layout, k, table.categories)
                for k in range(array.size)
            ]
            return [name for name in found if name is not None]
    return []


# M3: the rewrite.


class _Emitter:
    def __init__(self, out: list[Instr]):
        self.out = out

    def op(self, kind: OpKind, a: Operand, b: Operand) -> Operand:
        if isinstance(a, Const) and isinstance(b, Const):
            x, y = float(a.value), float(b.value)
            r = {OpKind.ADD: x + y, OpKind.MUL: x * y}[kind]
            return Const(int(r), NUMBER)
        if kind is OpKind.ADD and isinstance(b, Const) and b.value == 0:
            return a
        if kind is OpKind.MUL and isinstance(b, Const) and b.value == 1:
            return a
        d = Value(NUMBER)
        self.out.append(Op(d, kind, [a, b]))
        return d

    def truncated(self, x: Operand) -> Operand:
        if isinstance(x, Const):
            assert isinstance(x.value, (int, float))
            return Const(math.trunc(x.value), NUMBER)
        if isinstance(x, Value) and x.range is not None and x.range.integer:
            return x
        d = Value(NUMBER)
        self.out.append(Op(d, OpKind.BIT_OR, [x, Const(0, NUMBER)]))
        return d

    def linear(
        self, indices: list[Operand], dims: tuple[int, ...], direct: bool = False
    ) -> Operand:
        """The row-major index of ``indices`` in an array of ``dims``,
        padded with zeros for a sub-array.

        ``direct``: the index goes into ``read``, ``write`` or ``lookup``
        with nothing added or multiplied, and those truncate it themselves
        (``numi()``), exactly as ``or i 0`` would (M3). A one-dimensional
        index then needs no truncation of its own."""
        if direct and len(dims) == 1 and len(indices) == 1:
            x = indices[0]
            if isinstance(x, Value):
                return x
        result: Operand = Const(0, NUMBER)
        for n, size in enumerate(dims):
            part = self.truncated(indices[n]) if n < len(indices) else Const(0, NUMBER)
            result = self.op(
                OpKind.ADD, self.op(OpKind.MUL, result, Const(size, NUMBER)), part
            )
        return result

    def checks(self, indices: list[Operand], dims: tuple[int, ...]) -> None:
        for x, size in zip(indices, dims, strict=False):
            if not indices_in_bounds([x], (size,)):
                self.out.append(Check(x, size))


def _reads_base(e: Elem) -> bool:
    """Whether to find the content of ``e``, an element of a keyed array off
    base 0, with one ``read`` of a string of its indices (§5.3). The read
    truncates the index, and past either end it gives ``null``, which checks
    both bounds in one jump (§5.8): so it saves a step over an ``add`` of
    the base unless the index is an integer proven in bounds. The ``add``
    may then fold with the index's own arithmetic."""
    if len(e.array.dims) != 1 or len(e.indices) != 1:
        return False
    x = e.indices[0]
    if not isinstance(x, Value):
        return False
    return e.checked or x.range is None or not x.range.integer


def _keyed_elem(e: Elem, content: Operand, em: _Emitter) -> None:
    """Element ``e`` of a keyed array, named after the content that has the
    run-time index ``content`` in its category."""
    assert isinstance(e.array.layout, Keyed)
    category = e.array.layout.category
    c = Value(CONTENT_TYPE[category], "content")
    em.out.append(
        Mindustry([c], "lookup", [Const(category, STR), content], _Effect.PURE)
    )
    name = Value(STR, "key")
    em.out.append(Mindustry([name], "sensor", [c, Symbol("name", STR)], _Effect.PURE))
    em.out.append(Key(e.dest, name, e.array))


def _rewrite_elem(
    e: Elem, em: _Emitter, table: dict[str, tuple[str, ...]], texts: bool
) -> None:
    """``texts``: whether ``read`` takes a string (build 160)."""
    if e.checked:
        em.checks(e.indices, e.array.dims)
    layout = e.array.layout
    if layout is None:
        return  # an array without storage: nothing reads or writes it
    direct = isinstance(layout, (Spanned, Table)) or (
        isinstance(layout, (Memory, Keyed)) and layout.base == 0
    )
    if isinstance(layout, Keyed) and layout.base and texts and _reads_base(e):
        base = layout.base
        codes = tuple(range(base, base + e.array.size))
        content = Value(NUMBER, "content")
        # In range once the checks have passed.
        content.range = Range(codes[0], codes[-1], True)
        em.out.append(TextRead(content, codes, e.indices[0]))
        _keyed_elem(e, content, em)
        return
    index = em.linear(e.indices, e.array.dims, direct)
    match layout:
        case Scalar():
            assert isinstance(index, Const) and isinstance(index.value, int)
            em.out.append(Slot(e.dest, e.array, index.value))
        case Memory(block=block, base=base):
            em.out.append(
                Address(
                    e.dest,
                    block,
                    em.op(OpKind.ADD, index, Const(base, NUMBER)),
                    e.array,
                )
            )
        case Spanned(blocks=blocks, capacity=c):
            if isinstance(index, Const):
                assert isinstance(index.value, int)
                em.out.append(
                    Address(
                        e.dest,
                        blocks[index.value // c],
                        Const(index.value % c, NUMBER),
                        e.array,
                    )
                )
                return
            # shr and and cast to a long, truncating as read and write would.
            part = Value(NUMBER, "part")
            em.out.append(
                Op(part, OpKind.SHR, [index, Const(c.bit_length() - 1, NUMBER)])
            )
            held = Value(BUILDING, "bank")
            em.out.append(Bank(held, part, layout))
            offset = Value(NUMBER, "offset")
            em.out.append(Op(offset, OpKind.BIT_AND, [index, Const(c - 1, NUMBER)]))
            em.out.append(Address(e.dest, held, offset, e.array))
        case Table():
            if isinstance(index, Const):
                assert isinstance(index.value, int)
                name = table_element(layout, index.value, table)
                assert name is not None
                em.out.append(Key(e.dest, Const(name, STR), e.array))
                return
            # and -2 truncates; select and the hybrid's jump compare the
            # index itself, which agrees with truncating it from -1 up.
            held = Value(STR, "key")
            em.out.append(TableName(held, index, layout))
            em.out.append(Key(e.dest, held, e.array))
        case Keyed(category=category, base=base):
            content = em.op(OpKind.ADD, index, Const(base, NUMBER))
            if isinstance(content, Const):
                assert isinstance(content.value, int)
                em.out.append(
                    Key(e.dest, Const(table[category][content.value], STR), e.array)
                )
                return
            _keyed_elem(e, content, em)
        case _:
            raise AssertionError(f"array without a layout: {e.array.hint}")


def _text_elem(e: Elem, em: _Emitter) -> Operand:
    """The value of element ``e`` of an array in a constant string (§5.8),
    read where the element is selected: it never changes."""
    layout = e.array.layout
    assert isinstance(layout, Text)
    if e.checked:
        em.checks(e.indices, e.array.dims)
    index = em.linear(e.indices, e.array.dims, direct=True)
    t = e.array.element
    adjusted = _adjusted(layout)
    raw = Value(NUMBER if adjusted else t, "char")
    if raw.type == NUMBER:
        # In range once the checks have passed.
        raw.range = Range(min(layout.codes), max(layout.codes), True)
    em.out.append(TextRead(raw, layout.codes, index))
    if layout.category is not None:
        c = Value(t, "content")
        category = Const(layout.category, STR)
        em.out.append(Mindustry([c], "lookup", [category, raw], _Effect.PURE))
        return c
    if not adjusted:
        return raw
    if layout.offset:
        return _new(em, OpKind.SUB, raw, Const(layout.offset, NUMBER))
    return _new(em, OpKind.DIV, raw, Const(layout.divisor, NUMBER))


# Packed arrays (STORAGE.md §5.5): each access becomes word accesses.

_Refs = dict[Value, tuple[Value, Operand]]
"""For each element reference of a packed array: its word's reference and
the element's bit."""


def _packed_elem(
    e: Elem, em: _Emitter, table: dict[str, tuple[str, ...]], refs: _Refs
) -> None:
    layout = e.array.layout
    assert isinstance(layout, Packed)
    if e.checked:
        em.checks(e.indices, e.array.dims)
    (x,) = e.indices if len(e.indices) == 1 else (None,)
    if isinstance(x, Value) and x.range is not None and x.range.lo >= 0:
        # Not negative: ``idiv`` and ``mod``, then the shifts, which take
        # the bit as an integer, agree with truncating it first. Between
        # -1 and 0, ``idiv`` would give word -1: there it is truncated.
        index: Operand = x
    else:
        index = em.linear(e.indices, e.array.dims)
    p = layout.per_word
    if isinstance(index, Const):
        assert isinstance(index.value, int)
        word, bit = (Const(x, NUMBER) for x in divmod(index.value, p))
    else:
        word, bit = Value(NUMBER, "word"), Value(NUMBER, "bit")
        em.out.append(Op(word, OpKind.IDIV, [index, Const(p, NUMBER)]))
        em.out.append(Op(bit, OpKind.MOD, [index, Const(p, NUMBER)]))
    ref = Value(ELEM_REF)
    _rewrite_elem(
        Elem(ref, layout.words, [word], checked=False), em, table, texts=False
    )
    refs[e.dest] = (ref, bit)


def _mask(em: _Emitter, bit: Operand) -> Operand:
    """``1 << bit``."""
    if isinstance(bit, Const):
        assert isinstance(bit.value, int)
        return Const(1 << bit.value, NUMBER)
    m = Value(NUMBER, "mask")
    em.out.append(Op(m, OpKind.SHL, [Const(1, NUMBER), bit]))
    return m


def _new(em: _Emitter, kind: OpKind, *args: Operand) -> Value:
    d = Value(NUMBER)
    em.out.append(Op(d, kind, list(args)))
    return d


def _packed_load(dest: Value, ref: Value, bit: Operand, em: _Emitter) -> None:
    word = Value(NUMBER, "word")
    em.out.append(Load(word, ref))
    shifted = (
        word
        if isinstance(bit, Const) and bit.value == 0
        else _new(em, OpKind.SHR, word, bit)
    )
    # 1 or 0, which is the bool itself (CODEGEN.md G2).
    em.out.append(Op(dest, OpKind.BIT_AND, [shifted, Const(1, NUMBER)]))


def _packed_store(ref: Value, bit: Operand, value: Operand, em: _Emitter) -> None:
    word = Value(NUMBER, "word")
    em.out.append(Load(word, ref))
    mask = _mask(em, bit)
    if isinstance(value, Const) and value.value:
        new = _new(em, OpKind.BIT_OR, word, mask)
    else:
        cleared = _new(em, OpKind.BIT_AND, word, _new(em, OpKind.BIT_NOT, mask))
        if isinstance(value, Const):
            new = cleared
        else:
            number = Value(NUMBER, "bit")
            # true is 1, false 0: shift it into place.
            em.out.append(Op(number, OpKind.SHL, [value, bit]))
            new = _new(em, OpKind.BIT_OR, cleared, number)
    em.out.append(Store(ref, new))


type _ConstantElems = dict[Value, tuple[Array, int]]
"""Each reference to a packed element at a constant index in range: its
array and the flat index."""


def _constant_elems(f: Function) -> _ConstantElems:
    found: _ConstantElems = {}
    for b in f.blocks:
        for i in b.instrs:
            if (
                isinstance(i, Elem)
                and isinstance(i.array.layout, Packed)
                and all(isinstance(x, Const) for x in i.indices)
                and not _always_out_of_range(i.indices, i.array.dims)
            ):
                flat = 0
                for x, size in zip(i.indices, i.array.dims, strict=True):
                    assert isinstance(x, Const) and isinstance(x.value, (int, float))
                    flat = flat * size + math.trunc(x.value)
                found[i.dest] = (i.array, flat)
    return found


def _whole_words(
    instrs: list[Instr], start: int, constant: _ConstantElems
) -> tuple[int, dict[int, int]]:
    """A run of constant stores to constant elements of packed arrays from
    ``instrs[start]``, and the references they store through, as array
    initializations are lowered. A store may go through a reference made
    earlier, or in a block that dominates this one, as when GVN shares it
    with a later store; nothing in the run reads a word. Returns where the
    run ends and, for each store (by position) that is the last of the run
    to a word every element of which the run's stores set, together, that
    word's value, the later store to an element winning; the run's other
    stores of those words are left out (STORAGE.md §5.5)."""
    n = start
    sets: list[tuple[int, Array, int, bool]] = []
    while n < len(instrs):
        i = instrs[n]
        if isinstance(i, Elem) and i.dest in constant:
            pass
        elif (
            isinstance(i, Store)
            and isinstance(i.value, Const)
            and isinstance(i.elem, Value)
            and i.elem in constant
        ):
            a, flat = constant[i.elem]
            sets.append((n, a, flat, bool(i.value.value)))
        else:
            break
        n += 1
    bits: dict[tuple[int, int], dict[int, bool]] = {}
    last: dict[tuple[int, int], int] = {}
    for position, a, flat, value in sets:
        assert isinstance(a.layout, Packed)
        key = (id(a.layout.words), flat // a.layout.per_word)
        bits.setdefault(key, {})[flat % a.layout.per_word] = value
        last[key] = position
    words: dict[int, int] = {}
    for position, a, flat, _ in sets:
        layout = a.layout
        assert isinstance(layout, Packed)
        q = flat // layout.per_word
        key = (id(layout.words), q)
        count = min(layout.per_word, a.size - q * layout.per_word)
        if len(bits[key]) == count:
            if last[key] == position:
                words[position] = sum(1 << k for k, v in bits[key].items() if v)
            else:
                words[position] = -1  # left out: the word is stored whole
    return n, words


def _always_out_of_range(indices: list[Operand], dims: tuple[int, ...]) -> bool:
    """Whether a constant index is out of range, so the ``check`` before the
    access always stops the program. Inlining can make such an index
    constant (CALLS.md C2); the checker rejects one in the source."""
    return any(
        isinstance(x, Const)
        and isinstance(x.value, (int, float))
        and not 0 <= math.trunc(x.value) < size
        for x, size in zip(indices, dims, strict=False)
    )


def _rewrite(
    program: Program, table: dict[str, tuple[str, ...]], strings: bool
) -> None:
    """``strings``: whether ``read`` takes a string (build 160)."""
    for f in _functions(program):
        # Dominators first: a packed element reference is defined before
        # any block that uses it (GVN and LICM can move it to another).
        refs: _Refs = {}
        texts: dict[Value, Operand] = {}
        """The value of each element selected from a constant string."""
        dom = Dominators(f)
        rest = [b for b in f.blocks if b not in set(dom.rpo)]
        constant = _constant_elems(f)
        for b in [*dom.rpo, *rest]:
            out: list[Instr] = []
            em = _Emitter(out)
            whole: dict[int, int] = {}
            run_end = 0
            for n, i in enumerate(b.instrs):
                if n >= run_end:
                    run_end, whole = _whole_words(b.instrs, n, constant)
                    run_end = max(run_end, n + 1)
                if n in whole:
                    assert isinstance(i, Store)
                    if whole[n] >= 0:
                        ref, _ = refs[i.elem]
                        out.append(Store(ref, Const(whole[n], NUMBER)))
                    continue
                match i:
                    case Elem() if isinstance(i.array.layout, Packed):
                        if _always_out_of_range(i.indices, i.array.dims):
                            em.checks(i.indices, i.array.dims)
                            b.terminator = Unreachable()
                            break
                        _packed_elem(i, em, table, refs)
                        continue
                    case Elem() if isinstance(i.array.layout, Text):
                        if _always_out_of_range(i.indices, i.array.dims):
                            em.checks(i.indices, i.array.dims)
                            b.terminator = Unreachable()
                            break
                        texts[i.dest] = _text_elem(i, em)
                        continue
                    case Load(dest=d, elem=e) if e in texts:
                        out.append(Copy(d, texts[e]))
                        continue
                    case Store(elem=e) if e in texts:
                        continue  # the string holds it
                    case Load(dest=d, elem=e) if e in refs:
                        _packed_load(d, *refs[e], em)
                        continue
                    case Store(elem=e, value=v) if e in refs:
                        _packed_store(*refs[e], v, em)
                        continue
                match i:
                    case Elem() if _always_out_of_range(i.indices, i.array.dims):
                        em.checks(i.indices, i.array.dims)
                        b.terminator = Unreachable()
                        break
                    case CopyArray() if _always_out_of_range(
                        i.dest_indices, i.dest.dims
                    ) or _always_out_of_range(i.src_indices, i.src.dims):
                        em.checks(i.dest_indices, i.dest.dims)
                        em.checks(i.src_indices, i.src.dims)
                        b.terminator = Unreachable()
                        break
                    case Elem():
                        _rewrite_elem(i, em, table, strings)
                    case CopyArray():
                        if not i.unsafe:
                            em.checks(i.dest_indices, i.dest.dims)
                            em.checks(i.src_indices, i.src.dims)
                        out.append(i)
                    case _:
                        out.append(i)
            b.instrs = out


type _Indices = dict[Value, tuple[tuple[str, ...], Value]]
"""For each value a ``lookup`` gives, the category's names and the index."""


def _compared_index(
    index: _Indices, v: Operand, c: Operand
) -> tuple[Operand, Operand] | None:
    """The index of content ``v`` and that of the constant ``c``."""
    if not isinstance(v, Value) or v not in index or not isinstance(c, Symbol):
        return None
    names, x = index[v]
    if c.type != v.type or c.name not in names:
        return None
    return x, Const(names.index(c.name), NUMBER)


def _compare_indices(program: Program, table: dict[str, tuple[str, ...]]) -> bool:
    """Compare the ``lookup`` index of content, not the content, with a
    constant: the ``lookup`` then goes if nothing else needs it, and a
    ``match`` is one on a small integer (CODEGEN.md G4). Only where the
    index is proven in range: past it, ``lookup`` gives ``null``. Returns
    whether anything changed."""
    changed = False
    for f in _functions(program):
        index: _Indices = {}
        for i in _items(f):
            match i:
                case Mindustry(
                    dests=[d], name="lookup", args=[Const(value=c), Value() as x]
                ):
                    names = table.get(str(c), ())
                    r = x.range
                    if r is not None and r.integer and 0 <= r.lo and r.hi < len(names):
                        index[d] = (names, x)
        for i in _items(f) if index else []:
            match i:
                case Op(kind=OpKind.EQUAL | OpKind.NOT_EQUAL, args=[a, b]):
                    found = _compared_index(index, a, b) or _compared_index(index, b, a)
                    if found is not None:
                        i.args = list(found)
                        changed = True
                case Branch(cmp=Cmp.EQUAL | Cmp.NOT_EQUAL, left=a, right=b):
                    found = _compared_index(index, a, b) or _compared_index(index, b, a)
                    if found is not None:
                        i.left, i.right = found
                        changed = True
    return changed


def _instructions(program: Program) -> int:
    """The program's instructions: about its lines, before tail duplication."""
    return sum(len(b.instrs) + 1 for f in _functions(program) for b in f.blocks)


def select_storage(program: Program, options: Options = Options()) -> Program:
    """Choose storage for every array of ``program`` and rewrite its element
    accesses (STORAGE.md). Raises ``StorageError`` when an array fits no
    strategy."""
    if program.storage is not None:
        raise ValueError("storage is already selected")
    for m in options.memory:
        block_capacity(m)
        if m in program.links:
            raise StorageError(
                f"'{m}' is linked in the program, so it can't also hold arrays "
                "(MINDUSTRY.md W1)"
            )
    from mist.opt import optimize

    for f in _functions(program):
        eliminate_moves(f)
    if options.split and options.memory_keeps_object and not options.prefer_size:
        from mist.storage.split import split_accesses, split_arrays

        program.split = split_arrays(program, bool(options.memory), options.branches)
        if program.split:
            optimize(program)
        if not options.memory and (
            tables := split_accesses(
                program, options.split - _instructions(program), options.branches
            )
        ):
            program.split += tables
            optimize(program)
    s = _Selector(program, options)
    _rewrite_calls(program, s.groups)
    groups = s.collect()
    chosen = s.choose(groups)
    while True:
        try:
            # Tables at the heads of unused blocks, unless one takes room
            # or a place an array needed: the layout fails, an array goes
            # from memory to keyed, or a memory array shares the table's
            # block, off base 0 and paying an add. Then they go where they
            # always did.
            first = dict(chosen)
            info: StorageInfo | None = None
            try:
                info = s.layout(groups, first)
                arrays = [a for g in groups for a in g.arrays]
                arrays += [words for words, _ in s.words.values()]
                if _shares_a_head_table(arrays, info):
                    first = {}
            except _Repack:
                first = {}
            if info is None or first != chosen:
                info = s.layout(groups, chosen, head_tables=False)
            break
        except _Repack as failed:
            # The fallback of research/ARRAY-GAP.md D1: nothing unpacked fits.
            g = failed.group
            if chosen.get(id(g)) == "packed" or s.packable(g) is not None:
                raise StorageError(str(failed)) from None
            if s.pack(g, chosen) is None:
                raise StorageError(str(failed)) from None
            chosen[id(g)] = "packed"
    program.storage = info
    _rewrite(program, info.content, options.memory_keeps_object)
    if options.strip_mine and not options.prefer_size:
        # A few lines a loop for fewer steps (§5.6): not when lines count first.
        from mist.storage.strip import strip_mine

        strip_mine(program, PER_WORD)
    # The index arithmetic is folded, shared and cleaned up (§1).
    optimize(program)
    if options.memory_keeps_object:
        from mist.opt.tabulate import tabulate

        if _compare_indices(program, info.content):
            optimize(program)
        if tabulate(program, {f: _weights(f) for f in _functions(program)}):
            optimize(program)
    return program


__all__ = ("Cost", "Options", "StorageError", "cost", "select_storage")
