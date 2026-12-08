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
from dataclasses import dataclass, field

from mist.ir.nodes import (
    Address,
    Array,
    Call,
    Check,
    Const,
    CopyArray,
    Elem,
    Function,
    Instr,
    Key,
    Keyed,
    Layout,
    Load,
    Memory,
    Mindustry,
    Op,
    Operand,
    OpKind,
    Program,
    Return,
    Scalar,
    Slot,
    StorageInfo,
    Store,
    Symbol,
    Unreachable,
    Value,
)
from mist.ir.nodes import Effect as _Effect
from mist.opt.dom import Dominators, loops
from mist.opt.summary import summarize
from mist.opt.util import indices_in_bounds
from mist.semantics.types import (
    BLOCK,
    BOOL,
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

STRATEGIES = ("scalar", "memory", "keyed")
CAPACITY = {"cell": 64, "bank": 512}
CONTENT_TYPE = {"item": ITEM, "liquid": LIQUID, "block": BLOCK, "unit": UNIT_TYPE}


class StorageError(Exception):
    """No storage fits an array, or a program needs storage not built yet."""


@dataclass(frozen=True)
class Options:
    memory: tuple[str, ...] = ()
    """Linked memory blocks the program may use, e.g. ``("cell1",)`` (M4)."""
    version: str = DEFAULT_VERSION
    """The game version whose content table keyed arrays use (M5)."""
    prefer: str | None = None
    """For tests: use this strategy wherever it is possible."""
    memory_keeps_null: bool = False
    """Take memory to keep ``null`` (STORAGE.md §8.4). Until that is
    confirmed in game, the default is that it might not."""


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
    elems: list[tuple[Elem, int]] = field(default_factory=list)
    """Each ``elem`` of the group, with its loop depth."""
    accesses: list[int] = field(default_factory=list)
    """The loop depth of each ``load`` and ``store``."""
    copies: list[tuple[CopyArray, int]] = field(default_factory=list)
    """Copies into the group, with their loop depth."""
    sources: list[CopyArray] = field(default_factory=list)
    """Copies out of the group."""
    stored: list[Operand] = field(default_factory=list)
    copied_from: list[Array] = field(default_factory=list)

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


def _local_arrays(f: Function) -> set[Array]:
    params = {p for p in f.params if isinstance(p, Array)}
    found: set[Array] = set()
    for i in _items(f):
        match i:
            case Elem(array=a):
                found.add(a)
            case CopyArray(dest=d, src=s):
                found.update((d, s))
            case Call(dests=dests, args=args):
                found.update(a for a in [*dests, *args] if isinstance(a, Array))
            case Return(values=values):
                found.update(v for v in values if isinstance(v, Array))
    return found - params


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
    shared: set[tuple[str, int]] = set()
    recursive = _recursive(program)
    for (name, n), arrays in received.items():
        param = program.functions[name].params[n]
        assert isinstance(param, Array)
        if len(arrays - {param}) <= 1:
            for a in arrays:
                groups.union(param, a)
            shared.add((name, n))
        elif name in recursive:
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


@dataclass(frozen=True, order=True)
class Cost:
    size: int
    """Instructions in the program."""
    executed: int
    """Instructions executed, weighted by 10 per loop level."""


def _dynamic_parts(elem: Elem) -> tuple[int, int]:
    """Instructions to turn ``elem``'s indices into one truncated linear
    index: truncations, then a multiply and an add per further dimension."""
    trunc = sum(
        1
        for x in elem.indices
        if isinstance(x, Value) and not (x.range is not None and x.range.integer)
    )
    return trunc, 2 * (len(elem.indices) - 1)


def cost(group: _Group, strategy: str) -> Cost:
    size = executed = 0

    def add(n: int, depth: int) -> None:
        nonlocal size, executed
        size += n
        executed += n * 10**depth

    for elem, depth in group.elems:
        dynamic = any(isinstance(x, Value) for x in elem.indices)
        if strategy == "scalar" or not dynamic:
            continue
        trunc, linear = _dynamic_parts(elem)
        add(trunc + linear + (1 if strategy == "memory" else 2), depth)
    per_access = 0 if strategy == "scalar" else 1
    for depth in group.accesses:
        add(per_access, depth)
    for c, depth in group.copies:
        n = math.prod(c.src.dims[len(c.src_indices) :])
        add((1 if strategy == "scalar" else 2) * n, depth)
    if strategy == "keyed":
        add(math.ceil(group.size / 6), 0)
    return Cost(size, executed)


# Choosing and laying out.


def _never_null(x: Operand) -> bool:
    if isinstance(x, Const):
        return True
    if isinstance(x, Value):
        return x.type != NUMBER or x.range is not None
    return isinstance(x, Symbol) and x.type != NUMBER


class _Selector:
    def __init__(self, program: Program, options: Options):
        self.program = program
        self.options = options
        self.table: ContentTable = load(options.version)
        self.groups = _Groups()

    def collect(self) -> list[_Group]:
        members: dict[Array, list[Array]] = {}
        every: list[Array] = []
        for f in _functions(self.program):
            arrays = [p for p in f.params if isinstance(p, Array)]
            arrays += sorted(_local_arrays(f), key=id)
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
            dom = Dominators(f)
            depth = {b: 0 for b in f.blocks}
            for loop in loops(dom):
                for b in loop.blocks:
                    depth[b] += 1
            elem_array: dict[Value, Array] = {}
            for b in f.blocks:
                for i in b.instrs:
                    match i:
                        case Elem(array=a):
                            elem_array[i.dest] = a
                            group_of[a].elems.append((i, depth[b]))
                        case Load(elem=e):
                            group_of[elem_array[e]].accesses.append(depth[b])
                        case Store(elem=e, value=v):
                            g = group_of[elem_array[e]]
                            g.accesses.append(depth[b])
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
        if not (g.element in (NUMBER, BOOL) or isinstance(g.element, EnumType)):
            why["memory"] = f"memory blocks hold numbers, not {g.element}"
        elif not self.options.memory:
            why["memory"] = "no memory block is given (--memory)"
        elif g.size > max(block_capacity(m) for m in self.options.memory):
            why["memory"] = f"{g.size} elements don't fit a memory block"
        elif (
            g.element == NUMBER
            and not self.options.memory_keeps_null
            and not self.non_null(g)
        ):
            why["memory"] = (
                "it may hold null, which memory might not keep (STORAGE.md §8.4)"
            )
        capacity = max((len(n) for n in self.table.categories.values()), default=0)
        if g.size > capacity:
            why["keyed"] = (
                f"{g.size} elements need more keys than a content category has "
                f"({capacity} in game version {self.table.version})"
            )
        return why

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
        for g in groups:
            if not g.accesses and not g.copies and not g.sources:
                # Only bounds-checked: the elements are never read or
                # written, so the array needs no storage.
                chosen[id(g)] = "none"
                continue
            why = self.eligible(g)
            possible = [s for s in STRATEGIES if s not in why]
            if not possible:
                reasons = "; ".join(f"{s}: {why[s]}" for s in STRATEGIES)
                raise StorageError(f"no storage fits array '{g.hint}' ({reasons})")
            if self.options.prefer in possible:
                chosen[id(g)] = self.options.prefer
            else:
                chosen[id(g)] = min(possible, key=lambda s: (cost(g, s), s))
        return chosen

    def layout(self, groups: list[_Group], chosen: dict[int, str]) -> StorageInfo:
        layouts: dict[int, Layout] = {}
        # Memory: largest first, first fit; what doesn't fit goes keyed.
        room = {m: block_capacity(m) for m in self.options.memory}
        used: dict[str, int] = {}
        for g in sorted(groups, key=lambda g: -g.size):
            if chosen[id(g)] != "memory":
                continue
            block = next((m for m in room if room[m] >= g.size), None)
            if block is None:
                if "keyed" in self.eligible(g):
                    raise StorageError(
                        f"array '{g.hint}' doesn't fit the memory left, "
                        "and can't be keyed"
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
                if all(
                    m.size <= len(names) // (len(members[c]) + 1)
                    for m in [*members[c], g]
                )
            ]
            if not fits:
                raise StorageError(
                    f"array '{g.hint}' doesn't fit the content categories left "
                    "for keyed arrays"
                )
            best = max(
                fits,
                key=lambda c: (
                    -len(members[c]),
                    len(self.table.categories[c]),
                ),
            )
            members[best].append(g)
        declared: set[str] = set()
        for c, gs in members.items():
            names = self.table.categories[c]
            for j, g in enumerate(gs):
                layouts[id(g)] = Keyed(c, len(gs), j)
                declared.update(names[len(gs) * i + j] for i in range(g.size))
        n = 0
        for g in groups:
            if chosen[id(g)] == "scalar":
                layouts[id(g)] = Scalar(n)
                n += 1
        for g in groups:
            for a in g.arrays:
                a.layout = layouts.get(id(g))
        return StorageInfo(
            dict(self.table.categories),
            frozenset(declared),
            used,
            self.options.memory_keeps_null,
            frozenset(c for c, gs in members.items() if gs),
        )


# M3: the rewrite.


class _Emitter:
    def __init__(self, out: list[Instr]):
        self.out = out

    def op(self, kind: OpKind, a: Operand, b: Operand) -> Operand:
        if isinstance(a, Const) and isinstance(b, Const):
            x, y = float(a.value), float(b.value)  # type: ignore[arg-type]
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

    def linear(self, indices: list[Operand], dims: tuple[int, ...]) -> Operand:
        """The row-major index of ``indices`` in an array of ``dims``,
        padded with zeros for a sub-array."""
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


def _rewrite_elem(e: Elem, em: _Emitter, table: dict[str, tuple[str, ...]]) -> None:
    if e.checked:
        em.checks(e.indices, e.array.dims)
    layout = e.array.layout
    if layout is None:
        return  # an array without storage: nothing reads or writes it
    index = em.linear(e.indices, e.array.dims)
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
        case Keyed(category=category, stride=stride, phase=phase):
            content = em.op(
                OpKind.ADD,
                em.op(OpKind.MUL, index, Const(stride, NUMBER)),
                Const(phase, NUMBER),
            )
            if isinstance(content, Const):
                assert isinstance(content.value, int)
                em.out.append(
                    Key(e.dest, Const(table[category][content.value], STR), e.array)
                )
                return
            c = Value(CONTENT_TYPE[category], "content")
            em.out.append(
                Mindustry([c], "lookup", [Const(category, STR), content], _Effect.PURE)
            )
            name = Value(STR, "key")
            em.out.append(
                Mindustry([name], "sensor", [c, Symbol("name", STR)], _Effect.PURE)
            )
            em.out.append(Key(e.dest, name, e.array))
        case _:
            raise AssertionError(f"array without a layout: {e.array.hint}")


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


def _rewrite(program: Program, table: dict[str, tuple[str, ...]]) -> None:
    for f in _functions(program):
        for b in f.blocks:
            out: list[Instr] = []
            em = _Emitter(out)
            for i in b.instrs:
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
                        _rewrite_elem(i, em, table)
                    case CopyArray():
                        em.checks(i.dest_indices, i.dest.dims)
                        em.checks(i.src_indices, i.src.dims)
                        out.append(i)
                    case _:
                        out.append(i)
            b.instrs = out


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
    for f in _functions(program):
        eliminate_moves(f)
    s = _Selector(program, options)
    _rewrite_calls(program, s.groups)
    groups = s.collect()
    chosen = s.choose(groups)
    program.storage = s.layout(groups, chosen)
    _rewrite(program, program.storage.content)
    # The index arithmetic is folded, shared and cleaned up (§1).
    from mist.opt import optimize

    optimize(program)
    return program


__all__ = ("Cost", "Options", "StorageError", "cost", "select_storage")
