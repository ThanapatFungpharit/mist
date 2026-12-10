"""Mindcode versions of the storage benchmarks, compiled and run with
Mindcode's own emulator. Run: python research/storage-choice/mindcode_bench.py"""

import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

JAVA = os.environ.get("JAVA") or shutil.which("java") or "java"  # set JAVA to pick a JDK
JAR = Path(__file__).parents[2] / "mindcode/toolapp/target/mindcode.jar"
OUT = Path(__file__).parent / "mindcode"

INIT = "for var i in 0 ... N do a[i] = 0; end;"
BODIES = {
    "sequential": INIT + """
for var r in 0 ... 3 do for var i in 0 ... N do a[i] = a[i] + i; end; end;
var s = 0; for var i in 0 ... N do s += a[i]; end; print(s);""",
    "random": INIT + """
var x = 7; for var k in 0 ... 2000 do x = (x * 1103 + 12345) % N; a[x] += 1; end;
var s = 0; for var k in 0 ... 300 do s += a[(k * 13) % N] * k; end; print(s);""",
    "sparse-init": INIT + """
for var k in 0 ... 10 do a[(k * 37) % N] = k + 1; end;
var s = 0; for var k in 0 ... 300 do s += a[(k * 13) % N]; end; print(s);""",
    "read-heavy": """
for var i in 0 ... N do a[i] = i * i % 97; end;
var s = 0; for var k in 0 ... 5000 do s += a[(k * 17) % N]; end; print(s);""",
    "bool-flags": "for var i in 0 ... N do a[i] = false; end;" + """
for var k in 0 ... 2000 do var j = (k * 31) % N; a[j] = !a[j]; end;
var c = 0; for var i in 0 ... N do if a[i] then c += 1; end; end; print(c);""",
}


def run(name: str, n: int, storage: str) -> str:
    decl = {"internal": f"var a[{n}];", "bank": f"external(bank1) var a[{n}];"}[storage]
    src = "#set syntax = strict;\n" + decl + "\nbegin\n" + BODIES[name].replace("N", str(n)) + "\nend;\n"
    path = OUT / f"{name}-{n}-{storage}.mnd"
    path.write_text(src)
    mlog = path.with_suffix(".mlog")
    r = subprocess.run(
        [JAVA, "-jar", str(JAR), "cm", str(path), "-o", str(mlog), "--run"],
        capture_output=True, text=True, timeout=600,
    )
    text = r.stdout + r.stderr
    steps = re.search(r"Emulator output \(([\d,]+) steps", text)
    lines = len([x for x in mlog.read_text().splitlines() if x.strip()]) if mlog.exists() else None
    out = re.search(r"steps[^)]*\):\s*\n(.*)", text)
    if steps is None:
        return f"| {name} | {n} | mindcode {storage} | — | — | {text.strip().splitlines()[-1][:80]} |"
    # Mindcode's emulator starts its step counter at 1 (BasicEmulator.step), so
    # it reports one more than the instructions executed.
    executed = int(steps[1].replace(",", "")) - 1
    return f"| {name} | {n} | mindcode {storage} | {lines} | {executed} | {out[1].strip() if out else ''} |"


if __name__ == "__main__":
    print("| benchmark | N | configuration | lines | executed | printed |")
    print("|---|---:|---|---:|---:|---|")
    for name in BODIES:
        for n in (200, 500):
            for storage in ("internal", "bank"):
                print(run(name, n, storage))
                sys.stdout.flush()
