"""MLOG that Python generates, with what the emulator needs to run it, as a
JSON list in ``target/port/emulate.json``: the behavior tests' programs, for
the default setup and with a stack in memory, and the short examples.

Usage: python research/rust-port/emulate.py
"""

import json
import os
import sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
sys.path[:0] = [str(ROOT / "bench"), str(ROOT / "tests")]


def case(job: tuple[str, int]) -> str | None:
    from test_codegen import SETUPS, builtins, generate, planned

    source, setup = job
    try:
        program = planned(source, *SETUPS[setup])
        output = generate(program)
    except ValueError:  # it doesn't fit
        return None
    return json.dumps(
        {
            "text": output.text,
            "content": dict(program.storage.content),
            "builtins": builtins(program),
            "keeps_object": program.storage.keeps_object,
            "restarts_at_zero": output.restarts_at_zero,
        }
    )


def main() -> None:
    from mlog import sources
    from test_behavior import PROGRAMS
    from test_ir import VALID

    short = [s for s in sources().values() if len(s) < 1500]
    jobs = [(s, k) for s in [*PROGRAMS, *VALID] for k in (0, 6, 9)]
    jobs += [(s, 0) for s in short]
    with ProcessPoolExecutor(int(os.environ.get("JOBS", "8"))) as pool:
        cases = [c for c in pool.map(case, jobs, chunksize=4) if c is not None]
    (ROOT / "target/port/emulate.json").write_text(json.dumps(cases))
    print(f"{len(cases)} of {len(jobs)} programs")


if __name__ == "__main__":
    main()
