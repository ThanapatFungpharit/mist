"""Benchmark: static lines and dynamic (executed) instruction counts
(DOCS §8.1). Usage: python bench/bench.py [--json FILE] [--compare FILE]"""

from __future__ import annotations

import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path[:0] = [str(ROOT / "src"), str(ROOT / "tests")]

from test_codegen import (  # ty: ignore[import-not-found]  # on sys.path above
    builtins,
    reference,
    restarts,
    same,
)

from mist.codegen.emulate import Emulator
from mist.compiler import CompileOptions, compile_program

STEPS = 300_000
MEMORY = {"8_primes": ("bank1",)}
STACK = {"fib": "bank2"}
SPEED = "--size" not in sys.argv


def measure(name: str, source: str) -> dict:
    options = CompileOptions(
        memory=MEMORY.get(name, ()), stack=STACK.get(name), speed=SPEED
    )
    program, output = compile_program(source, options)
    assert program.storage is not None
    em = Emulator(
        output.text,
        content=program.storage.content,
        builtins=builtins(program),
        keeps_null=program.storage.keeps_null,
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
        print(
            f"{name:22} lines {r['lines']:5}  executed {r['executed']!s:>8}  {r['ending']}{delta}{flag}"
        )
    if "--json" in args:
        Path(args[args.index("--json") + 1]).write_text(json.dumps(results, indent=1))


if __name__ == "__main__":
    main()
