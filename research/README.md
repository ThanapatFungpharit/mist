# Research

Investigations behind the optimizer and storage designs. Nothing here is imported by the compiler. The scripts of `mindcode-bench/` run as they are, from the repository root: `python3 research/mindcode-bench/run.py`. The others are kept as a record of how their numbers were made: they import Mist's first compiler, in Python, which commit 2875478 was the last to have.

## Notes

- [OPTIMIZER-RESEARCH.md](OPTIMIZER-RESEARCH.md): what Mindcode's documentation teaches, ranked by what Mist could gain.
- [MINDCODE-TECHNIQUES.md](MINDCODE-TECHNIQUES.md): techniques found in Mindcode's source.
- [ARRAY-GAP.md](ARRAY-GAP.md): why Mindcode's arrays are bigger than Mist's, and the decisions D1–D3 that followed.

## Experiments

- `array-gap/`: supporting files for ARRAY-GAP.md. `probes/` has Mist programs, `asm/` hand-written MLOG, and `tools/` instruction counters and an assembler.
- `storage-choice/`: storage-strategy benchmarks (`bench.py`, `mindcode_bench.py`), their `results*.md`, and `FINDINGS.md`. `mindcode/` holds the Mindcode sources and output.
- `mindcode-bench/`: 142 paired programs, Mist and Mist `--unsafe` against Mindcode 3.21.5 (`run.py`, `programs.py`, `pairs/`, `RESULTS.md`).

## Reference

- [`LExecutor.java`](https://github.com/Anuken/Mindustry/blob/v160.7/core/src/mindustry/logic/LExecutor.java): the game's logic executor (build 160.7), cited by MINDUSTRY.md and the emulator's decisions. It is linked rather than copied here: Mindustry is GPL-3.0.

All of these expect a Mindcode 3.21.5 checkout in `mindcode/` at the repository root, which git ignores.
