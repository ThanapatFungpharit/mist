# Historical: it imports the Python compiler, last in commit 2875478. Check that
# commit out to run it.
"""How well code generation's estimate of executed lines matches the
emulator, line by line (CODEGEN.md G11, §9.2).

For each program of ``bench/bench.py``, compiles it once and, on that MLOG,
compares two estimates of how often each line runs with the emulator's
count: ``depth``, each line weighing ``10^d`` at loop depth ``d`` (the
estimate before G11), and ``freq``, the block frequencies of
``mist.opt.freq``. For each:

- ``L1``: the sum of each line's error over the instructions run;
- ``rank``: Spearman's correlation of estimate and count over the lines,
  how well the estimate orders them, which is what choices rest on. An
  estimate that is the same for every line orders nothing: 0.

And for ``freq``, ``bad``: the ``jump … always`` lines that weigh more than
the line they jump to, which no consistent estimate allows (a line runs at
least as often as any one way into it).

Run ``uv run python research/estimate/accuracy.py``.
"""

from __future__ import annotations

import sys
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "bench"))
sys.path.insert(0, str(ROOT / "tests"))

import importlib

bench: Any = importlib.import_module("bench")  # bench/bench.py

from mist.codegen import emit
from mist.codegen.emulate import Emulator
from mist.codegen.post import Item
from mist.compiler import CompileOptions, compile_program
from mist.instructions import flow

_emitters: dict[int, Any] = {}
_estimates: dict[int, tuple[list[float], list[float]]] = {}
_init = emit._Emitter.__init__
_resolve = emit._resolve


def _capture_init(self: Any, *a: Any, **k: Any) -> None:
    _init(self, *a, **k)
    _emitters[id(self.out)] = self


def _capture_resolve(items: list[Item]) -> list[Item]:
    out = _resolve(items)
    em = _emitters.get(id(items))
    depth: list[float] = []
    freq: list[float] = []
    d, w = 1.0, 1.0
    for it in items:
        if isinstance(it, flow.LabelDef):
            if em is not None and it.label in em.depth_of:
                d = 10.0 ** em.depth_of[it.label]
            if em is not None:
                w = em.weights.get(it.label, w)
        else:
            depth.append(d)
            freq.append(w)
    _estimates[id(out)] = (depth, freq)
    return out


setattr(emit._Emitter, "__init__", _capture_init)  # noqa: B010
setattr(emit, "_resolve", _capture_resolve)  # noqa: B010


def _ranks(xs: list[float]) -> list[float]:
    order = sorted(range(len(xs)), key=lambda i: xs[i])
    r = [0.0] * len(xs)
    i = 0
    while i < len(order):
        j = i
        while j + 1 < len(order) and xs[order[j + 1]] == xs[order[i]]:
            j += 1
        for k in range(i, j + 1):
            r[order[k]] = (i + j) / 2
        i = j + 1
    return r


def spearman(a: list[float], b: list[float]) -> float:
    ra, rb = _ranks(a), _ranks(b)
    ma, mb = sum(ra) / len(ra), sum(rb) / len(rb)
    cov = sum((x - ma) * (y - mb) for x, y in zip(ra, rb, strict=True))
    va = sum((x - ma) ** 2 for x in ra) ** 0.5
    vb = sum((y - mb) ** 2 for y in rb) ** 0.5
    return 0.0 if va == 0 or vb == 0 else cov / (va * vb)


def score(estimate: list[float], counts: list[float]) -> tuple[float, float]:
    ran = sum(counts)
    l1 = sum(abs(e - c) for e, c in zip(estimate, counts, strict=True)) / ran
    return l1, spearman(estimate, counts)


def measure(name: str, source: str) -> list[tuple[float, float]] | None:
    """``score`` of each estimate, then the count of ``bad`` lines."""
    options = CompileOptions(
        memory=bench.MEMORY.get(name, ()), stack=bench.STACK.get(name)
    )
    program, output = compile_program(source, options)
    assert program.storage is not None
    size = len(output.instructions)
    estimates = [e[:size] for e in _estimates[id(output.instructions)]]
    em = Emulator(
        output.text,
        content=program.storage.content,
        builtins=bench.builtins(program),
        keeps_object=program.storage.keeps_object,
        restarts_at_zero=bench.restarts(program),
    )
    counts = [0.0] * len(em.lines)
    execute = em.execute

    def counted(t: list[str]) -> str | None:
        counts[int(em.counter) - 1] += 1
        return execute(t)

    setattr(em, "execute", counted)  # noqa: B010
    if em.run(bench.STEPS).ending == "timeout":
        return None
    freq = estimates[1]
    bad = 0
    for n, line in enumerate(em.lines):
        if line[0] == "jump" and line[2] == "always" and line[1].isdigit():
            t = int(line[1])
            if t < len(freq) and freq[n] > freq[t] * (1 + 1e-6) + 1e-9:
                bad += 1
    return [score(e, counts) for e in estimates] + [(float(bad), 0.0)]


def main() -> None:
    names = ("depth", "freq")
    totals = [[0.0, 0.0] for _ in names]
    n = 0
    bad = 0
    header = "  ".join(f"{x + ' L1':>9} {x + ' rank':>10}" for x in names)
    print(f"{'':22} {header}  {'bad':>4}")
    for name, source in bench.programs():
        got = measure(name, source)
        if got is None:
            print(f"{name:22} timeout")
            continue
        n += 1
        *scores, (wrong, _) = got
        bad += int(wrong)
        for t, (l1, rank) in zip(totals, scores, strict=True):
            t[0] += l1
            t[1] += rank
        row = "  ".join(f"{a:9.2f} {b:+10.2f}" for a, b in scores)
        print(f"{name:22} {row}  {int(wrong):4}")
    row = "  ".join(f"{a / n:9.2f} {b / n:+10.2f}" for a, b in totals)
    print(f"{'mean':22} {row}  {bad:4} (total)")


if __name__ == "__main__":
    main()
