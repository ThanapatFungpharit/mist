"""Write the MLOG of every example and benchmark program to a directory, from
the ``mist`` of the Python that runs this: run it with the development Python
and with a compiled install's, then ``diff -r`` the directories. The two must
match byte for byte (CLAUDE.md, mypyc).
Usage: python bench/mlog.py DIR [--shard K/N]"""

from __future__ import annotations

import argparse
import os
import sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.append(str(ROOT / "research" / "mindcode-bench"))

from programs import P  # on sys.path above

import mist.compiler


def sources() -> dict[str, str]:
    found = {
        "-".join(path.relative_to(ROOT).with_suffix("").parts): path.read_text()
        for folder in ("examples", "bench")
        for path in sorted((ROOT / folder).rglob("*.mist"))
    }
    for name, entry in P.items():
        found[f"pair-{name}"] = (
            f"link display = message1;\n{entry[1].strip()}\ndisplay.print_flush();\n"
        )
    return found


def mlog(source: str) -> str:
    output = mist.compiler.compile_source(source)
    parts = [output.text]
    for helper, program in output.helpers:
        parts.append(f"# {helper.name}: a {helper.kind} processor\n{program.text}")
    return "".join(parts)


def main() -> None:
    parser = argparse.ArgumentParser(description="Write every program's MLOG.")
    parser.add_argument("directory", type=Path)
    parser.add_argument("--shard", default="1/1", help="K/N: part K of N, from 1")
    args = parser.parse_args()
    k, n = map(int, args.shard.split("/"))
    assert 1 <= k <= n, args.shard
    chosen = dict(list(sources().items())[k - 1 :: n])
    args.directory.mkdir(parents=True, exist_ok=True)
    with ProcessPoolExecutor(os.process_cpu_count()) as pool:
        for name, text in zip(
            chosen, pool.map(mlog, chosen.values(), chunksize=1), strict=True
        ):
            (args.directory / f"{name}.mlog").write_text(text)
    print(f"{len(chosen)} programs compiled by {mist.compiler.__file__}")


if __name__ == "__main__":
    main()
