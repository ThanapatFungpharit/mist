# Historical: it imports the Python compiler, last in commit 2875478. Check that
# commit out to run it.
"""Storage-layout benchmarks: every feasible layout of each program, measured.

Run: python research/storage-choice/bench.py [filter]

Each benchmark is a Mist program with one array of interest, ``a``. It is
compiled once per configuration (a forced strategy, packing, or the default
choice), then run in Mist's emulator, counting every instruction executed in
one run. Lines are the program's size. Programs print a checksum, which must
agree across configurations.
"""

from typing import TypedDict
from __future__ import annotations

import sys
from dataclasses import dataclass, replace

from mist.calls import plan_calls, prepare_calls
from mist.codegen import generate
from mist.codegen.emit import _generate
from mist.codegen.emulate import Emulator
from mist.ir import lower_source
from mist.ir.nodes import Keyed, Memory, Packed, Program, Scalar, Spanned, Table
from mist.opt import optimize
from mist.storage import Options, select_storage

# Each body uses N; `a` is the array measured.
BENCHMARKS: dict[str, tuple[str, str]] = {
    # name: (element kind, source)
    "sequential": (
        "number",
        (
            "let mut a = [0; N]; for r in 0..3 do { for i in 0..N do { a[i] = a[i] + i; } } "
            "let mut s = 0; for i in 0..N do { s += a[i]; } print(s);"
        ),
    ),
    "random": (
        "number",
        (
            "let mut a = [0; N]; let mut x = 7; "
            "for k in 0..2000 do { x = (x * 1103 + 12345) % N; a[x] += 1; } "
            "let mut s = 0; for k in 0..300 do { s += a[(k * 13) % N] * k; } print(s);"
        ),
    ),
    "sparse-init": (
        "number",
        (
            "let mut a = [0; N]; for k in 0..10 do { a[(k * 37) % N] = k + 1; } "
            "let mut s = 0; for k in 0..300 do { s += a[(k * 13) % N]; } print(s);"
        ),
    ),
    "read-heavy": (
        "number",
        (
            "let mut a = [0; N]; for i in 0..N do { a[i] = i * i % 97; } "
            "let mut s = 0; for k in 0..5000 do { s += a[(k * 17) % N]; } print(s);"
        ),
    ),
    "const-index": (
        "number",
        (
            "let mut a = [0; N]; for k in 0..1000 do { a[3] += k; a[N - 1] += 2; a[N / 2] += 1; } "
            "print(a[3] + a[N - 1] + a[N / 2]);"
        ),
    ),
    "bool-flags": (
        "bool",
        (
            "let mut a = [false; N]; for k in 0..1777 do { let j = (k * k + 3 * k) % N; a[j] = not a[j]; } "
            "let mut c = 0; for i in 0..N do { if a[i] then { c += i + 1; } } print(c);"
        ),
    ),
    "sieve": (
        "bool",
        (
            "let limit = 2 * N - 1; let mut a = [false; N]; let mut p = 3; "
            "while p * p <= limit do { if not a[(p - 1) / 2] then { let mut m = p * p; "
            "while m <= limit do { a[(m - 1) / 2] = true; m += 2 * p; } } p += 2; } "
            "let mut c = 1; for i in 1..N do { if not a[i] then { c += 1; } } print(c);"
        ),
    ),
    "strings": (
        "str",
        (
            'let mut a = ["-"; N]; for k in 0..600 do { let j = (k * 29) % N; '
            'if k % 3 == 0 then { a[j] = "x"; } else { a[j] = "y"; } } '
            'let mut c = 0; for i in 0..N do { if a[i] == "x" then { c += 1; } } print(c);'
        ),
    ),
    "enum": (
        "enum",
        (
            "enum C { R, G, B } let mut a = [C::R; N]; "
            "for k in 0..600 do { let j = (k * 29) % N; if k % 2 == 0 then { a[j] = C::G; } "
            "else { a[j] = C::B; } } let mut c = 0; "
            "for i in 0..N do { if a[i] == C::G then { c += 1; } } print(c);"
        ),
    ),
}

SIZES = (200, 500, 2000)


def configs(n: int, kind: str) -> dict[str, Options]:
    out: dict[str, Options] = {}
    banks = tuple(f"bank{k}" for k in range(1, 6))
    out["default (bank1..5)"] = Options(memory=banks)
    out["default (no memory)"] = Options()
    if n <= 512:
        out["memory"] = Options(memory=("bank1",), prefer="memory")
        out["memory, fills as loops"] = Options(memory=("bank1",), prefer="memory")
    if n <= 262:
        out["keyed"] = Options(prefer="keyed")
    # Spanned: cells for small arrays, banks for large ones.
    if n <= 512:
        cells = tuple(f"cell{k}" for k in range(1, n // 64 + 3))
        out["spanned (cells)"] = Options(memory=cells, prefer="spanned")
    else:
        out["spanned (banks)"] = Options(memory=banks, prefer="spanned")
    if kind == "bool":
        out["packed, words keyed"] = Options(pack=True)
        out["packed, words in bank1"] = Options(memory=("bank1",), pack=True)
    return out


TABLE_SIZES = (200, 500, 750)


def table_configs(n: int, kind: str) -> dict[str, Options]:
    """Step 6: tables against what a program without memory has, and
    against memory as a reference (STORAGE.md §5.7)."""
    out: dict[str, Options] = {}
    out["default (bank1..5)"] = Options(memory=tuple(f"bank{k}" for k in range(1, 6)))
    out["default (no memory)"] = Options()
    if n <= 262:
        out["keyed"] = Options(prefer="keyed")
    if kind == "bool":
        out["packed, words keyed"] = Options(pack=True)
    out["table, full"] = Options(tables="full", prefer="table")
    out["table, hybrid"] = Options(tables="hybrid", prefer="hybrid")
    out["tables, chosen by cost"] = Options(tables="both")
    return out


@dataclass
class Result:
    lines: int
    executed: int
    printed: str
    layout: str
    fills: bool


def describe(program: Program) -> str:
    for f in [program.main, *program.functions.values()]:
        for b in f.blocks:
            for i in b.instrs:
                a = getattr(i, "array", None)
                if a is None or a.hint not in ("a", "a.words"):
                    continue
                layout = a.layout
                if a.hint == "a.words":
                    continue
                match layout:
                    case Packed(words=w):
                        return f"packed/{type(w.layout).__name__.lower()}"
                    case Spanned(blocks=blocks):
                        return f"spanned x{len(blocks)}"
                    case Table(prefix=prefix):
                        return f"table, {prefix} keyed" if prefix else "table"
                    case Memory() | Keyed() | Scalar():
                        return type(layout).__name__.lower()
    assert program.storage is not None
    if program.storage.packed:
        return "packed"
    return "?"


def measure(source: str, options: Options, loops: bool = False) -> Result:
    options = replace(options, **EXTRA)
    program = lower_source(source)
    optimize(program)
    prepare_calls(program)
    select_storage(program, options)
    layout = describe(program)
    plan_calls(program, None)
    output = _generate(program, False, loop_fills=True) if loops else generate(program)
    text = output.text
    assert program.storage is not None
    e = Emulator(
        text,
        content=program.storage.content,
        keeps_object=program.storage.keeps_object,
        builtins={"time": 12345.6},
    )
    outcome = e.run(20_000_000)
    assert outcome.ending == "end", outcome.ending
    fills = loops or any("as loops" in r for r in output.resources)
    return Result(output.lines, e.executed, "".join(outcome.printed), layout, fills)


class Extra(TypedDict, total=False):
    """Options every measurement takes, from the command line."""

    strip_mine: bool


EXTRA: Extra = {}
"""Options set on every configuration, from the command line."""


def main() -> None:
    args = sys.argv[1:]
    if "--no-strip" in args:
        args.remove("--no-strip")
        EXTRA["strip_mine"] = False
    sizes, choices = SIZES, configs
    if "--tables" in args:
        args.remove("--tables")
        sizes, choices = TABLE_SIZES, table_configs
    only = args[0] if args else ""
    print("| benchmark | N | configuration | layout | lines | executed | note |")
    print("|---|---:|---|---|---:|---:|---|")
    for name, (kind, body) in BENCHMARKS.items():
        if only and only not in name:
            continue
        for n in sizes:
            source = body.replace("N", str(n))
            printed = None
            for label, options in choices(n, kind).items():
                try:
                    r = measure(source, options, "fills as loops" in label)
                except Exception as err:  # noqa: BLE001 - reported, not hidden
                    msg = str(err).splitlines()[0][:70]
                    print(f"| {name} | {n} | {label} | — | — | — | {msg} |")
                    continue
                if printed is None:
                    printed = r.printed
                agree = "" if r.printed == printed else f"MISMATCH {r.printed!r}"
                note = ("init as loops; " if r.fills else "") + agree
                print(
                    f"| {name} | {n} | {label} | {r.layout} | {r.lines} | "
                    f"{r.executed} | {note} |"
                )
            sys.stdout.flush()


if __name__ == "__main__":
    main()
