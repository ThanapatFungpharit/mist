"""Compile each paired program with Mist and Mindcode, run both emulators.

Run: python research/mindcode-bench/run.py [filter]
"""

from __future__ import annotations

import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

from programs import P

from mist.codegen.emulate import Emulator
from mist.compiler import CompileOptions, compile_program

JAVA = os.environ.get("JAVA") or shutil.which("java") or "java"  # set JAVA to pick a JDK
JAR = Path(__file__).parents[2] / "mindcode/toolapp/target/mindcode.jar"
OUT = Path(__file__).parent / "out"
OUT.mkdir(exist_ok=True)

MIST_PRE = "link display = message1;\n"
MIST_POST = "\ndisplay.printflush();\n"
MC_PRE = "#set syntax = strict;\nbegin\n"
MC_POST = "\nend;\n"
LINKS = 36.0  # Mindcode's emulator: @links is 36


def mist(name: str, src: str, prefer_size: bool, stack: str | None = None):
    text = MIST_PRE + src + MIST_POST
    (OUT / f"{name}.mist").write_text(text)
    program, output = compile_program(
        text, CompileOptions(prefer_size=prefer_size, stack=stack)
    )
    (OUT / f"{name}.mist{'-stack' if stack else ''}.mlog").write_text(output.text)
    assert program.storage is not None
    e = Emulator(output.text, content=program.storage.content,
                 keeps_null=program.storage.keeps_null, builtins={"links": LINKS})
    count = 0
    run = e.execute

    def counted(t):
        nonlocal count
        count += 1
        return run(t)

    e.execute = counted  # type: ignore[method-assign]
    out = e.run(50_000_000)
    return output.lines, count, "".join(out.printed), out.ending


def mindcode(name: str, src: str, goal: str):
    defs, main_, cur = [], [], None
    for ln in src.strip("\n").splitlines():
        if cur is not None:
            cur.append(ln)
            if ln.rstrip() == "end;" :
                cur = None
        elif ln.startswith("def "):
            cur = defs if False else defs
            defs.append(ln)
            if ln.rstrip().endswith("end;"):
                cur = None
            else:
                cur = defs
        else:
            main_.append(ln)
    stack = "allocate stack in bank1;\n" if "fib-rec" in name else ""
    text = f"#set goal = {goal};\n#set syntax = strict;\n" + stack + "\n".join(defs) + "\nbegin\n" + "\n".join(main_) + MC_POST
    path = OUT / f"{name}.{goal}.mnd"
    path.write_text(text)
    mlog = path.with_suffix(".mlog")
    r = subprocess.run([JAVA, "-jar", str(JAR), "cm", str(path), "-o", str(mlog), "--run",
                        "--run-steps", "50000000"], capture_output=True, text=True, timeout=900)
    log = r.stdout
    steps = re.search(r"Emulator output \(([\d,]+) steps", log)
    if not steps:
        return None, None, "ERR " + " | ".join(l for l in log.splitlines() if "rror" in l or "ERROR" in l)[:200], ""
    lines = len([x for x in mlog.read_text().splitlines() if x.strip()])
    printed = log.split("steps", 1)[1].split("\n", 2)[2] if "steps" in log else ""
    printed = printed.split("\n")[0] if printed else ""
    # the output is the line after the header
    m = re.search(r"Emulator output \([^)]*\):\n(.*?)\Z", log, re.S)
    # Mindcode's emulator starts its step counter at 1 (BasicEmulator.step), so
    # it reports one more than the instructions executed; Mist counts from 0.
    executed = int(steps[1].replace(",", "")) - 1
    return lines, executed, (m[1].strip() if m else ""), "end"


def main() -> None:
    only = sys.argv[1] if len(sys.argv) > 1 else ""
    print("| program | mist lines | mist steps | mist+stack steps | mc speed lines | mc speed steps | mc size lines | mc size steps | output |")
    print("|---|---:|---:|---:|---:|---:|---:|---:|---|")
    for name, (_desc, ms, mc) in P.items():
        if only and only not in name:
            continue
        try:
            ml, mt, mo, me = mist(name, ms, False)
        except Exception as err:  # noqa: BLE001
            ml = mt = None
            mo = "MIST ERR " + str(err).splitlines()[0][:80]
            me = ""
        stk = ""
        if name == "fib-rec":
            _l, stk, _o, _e = mist(name, ms, False, "bank1")
        sl, st, so, _ = mindcode(name, mc, "speed")
        zl, zt, zo, _ = mindcode(name, mc, "size")
        ok = "same" if mo.strip() == so.strip() == zo.strip() else f"DIFF mist={mo!r} mc={so!r}/{zo!r}"
        print(f"| {name} | {ml} | {mt} | {stk} | {sl} | {st} | {zl} | {zt} | {ok} |")
        sys.stdout.flush()


if __name__ == "__main__":
    main()
