"""Benchmark: static lines and dynamic (executed) instruction counts
(DOCS §8.1). A program with ``#[parallel(…)]`` also reports the ticks it
takes with its helper processors, and alone on one processor of its kind
(CALLS.md C8). Usage: python bench/bench.py [--json FILE] [--compare FILE]"""

from __future__ import annotations

import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path[:0] = [str(ROOT / "src"), str(ROOT / "tests")]

from test_codegen import (  # on sys.path above
    builtins,
    reference,
    restarts,
    same,
)

from mist.codegen import CodegenError, Output
from mist.codegen.emulate import Emulator, run_linked
from mist.compiler import CompileOptions, compile_program
from mist.ir import lower_source
from mist.ir.interp import Outcome, run
from mist.processors import IPT, Kind
from mist.storage.content import load

STEPS = 300_000
MEMORY = {"08_primes": ("bank1",)}
STACK = {"fib": "bank2"}
SPEED = "--size" not in sys.argv


PARALLEL = re.compile(r"^#\[parallel\([^)]*\)\]\s*", re.MULTILINE)


def ticks(output: Output, kind: Kind) -> tuple[Emulator, Outcome]:
    """Run ``output`` once with its helpers, each at its kind's speed."""
    content = dict(load("v8").categories)
    main = Emulator(
        output.text,
        content=content,
        restarts_at_zero=output.restarts_at_zero,
        ipt=IPT[kind],
    )
    helpers = {
        h.name: Emulator(
            o.text, content=content, restarts_at_zero=o.restarts_at_zero, ipt=h.ipt
        )
        for h, o in output.helpers
    }
    return main, run_linked(main, helpers, STEPS)


def measure_parallel(name: str, source: str) -> dict[str, object]:
    """A program on several processors: its ticks, against the program
    alone on one processor of the same kind (None if it doesn't fit)."""
    options = CompileOptions(speed=SPEED)
    _, output = compile_program(source, options)
    assert output.processor is not None
    main, got = ticks(output, output.processor)
    alone: int | None = None
    try:
        _, single = compile_program(PARALLEL.sub("", source, count=1), options)
        em, _ = ticks(single, output.processor)
        alone = em.ticks
    except CodegenError:
        pass
    ok = same(got, run(lower_source(source), mlog_print=True))
    return {
        "lines": len(output.instructions),
        "executed": main.executed if got.ending != "timeout" else None,
        "ending": got.ending,
        "ok": ok,
        "ticks": main.ticks,
        "alone": alone,
        "helpers": [o.lines for _, o in output.helpers],
    }


def measure(name: str, source: str) -> dict[str, object]:
    if PARALLEL.search(source):
        return measure_parallel(name, source)
    options = CompileOptions(
        memory=MEMORY.get(name, ()), stack=STACK.get(name), speed=SPEED
    )
    program, output = compile_program(source, options)
    assert program.storage is not None
    em = Emulator(
        output.text,
        content=program.storage.content,
        builtins=builtins(program),
        keeps_object=program.storage.keeps_object,
        restarts_at_zero=restarts(program),
    )
    got = em.run(STEPS)
    ok = same(got, reference(program))
    return {
        "lines": len(output.instructions),
        "executed": em.executed if got.ending != "timeout" else None,
        "ending": got.ending,
        "ok": ok,
    }


def programs() -> list[tuple[str, str]]:
    found = sorted((ROOT / "examples").glob("*.mist")) + sorted(
        (ROOT / "bench").glob("*.mist")
    )
    return [(p.stem, p.read_text()) for p in found]


def main() -> None:
    args = sys.argv[1:]
    old = {}
    if "--compare" in args:
        old = json.loads(Path(args[args.index("--compare") + 1]).read_text())
    results = {}
    for name, source in programs():
        try:
            results[name] = measure(name, source)
        except Exception as e:  # noqa: BLE001
            results[name] = {"error": f"{type(e).__name__}: {e}"}
    for name, r in results.items():
        if "error" in r:
            print(f"{name:22} ERROR {r['error']}")
            continue
        o = old.get(name, {})
        delta = ""
        if o.get("executed") and r["executed"]:
            delta = f"  ({r['executed'] - o['executed']:+d} exec, {r['lines'] - o['lines']:+d} lines)"
        flag = "" if r["ok"] else "  MISMATCH"
        if "ticks" in r:
            flag += f"  ticks {r['ticks']} (alone {r['alone']}), helpers {r['helpers']}"
        print(
            f"{name:22} lines {r['lines']:5}  executed {r['executed']!s:>8}  {r['ending']}{delta}{flag}"
        )
    if "--json" in args:
        Path(args[args.index("--json") + 1]).write_text(json.dumps(results, indent=1))


if __name__ == "__main__":
    main()
