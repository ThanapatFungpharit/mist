# Research

Investigations behind the optimizer and storage designs. Nothing here is imported by the compiler. The notes describe the compiler as it was when they were written. Run scripts from the repository root, as in `python3 research/mindcode-bench/run.py`.

## Notes

- [OPTIMIZER-RESEARCH.md](OPTIMIZER-RESEARCH.md): what Mindcode's documentation teaches, ranked by what Mist could gain.
- [MINDCODE-TECHNIQUES.md](MINDCODE-TECHNIQUES.md): techniques found in Mindcode's source.
- [ARRAY-GAP.md](ARRAY-GAP.md): why Mindcode's arrays are bigger than Mist's, and the decisions D1–D3 that followed.

## Experiments

- `array-gap/`: supporting files for ARRAY-GAP.md. `probes/` has Mist programs, `asm/` hand-written MLOG, and `tools/` an assembler for it.
- `storage-choice/`: storage-strategy benchmarks: Mist's results (`results*.md`), Mindcode's (`mindcode_bench.py`, `mindcode_results.md`), and `FINDINGS.md`. `mindcode/` holds the Mindcode sources and output.
- `mindcode-bench/`: 142 paired programs, Mist and Mist `--unsafe` against Mindcode 3.21.8 (`run.py`, `programs.py`, `pairs/`, `RESULTS.md`).

## Reference

- [`LExecutor.java`](https://github.com/Anuken/Mindustry/blob/v160.8/core/src/mindustry/logic/LExecutor.java): the game's logic executor (build 160.8), cited by MINDUSTRY.md and the emulator's decisions. It is linked rather than copied here: Mindustry is GPL-3.0.

All of these expect a Mindcode checkout in `mindcode/` at the repository root, which git ignores: 3.21.8 for `mindcode-bench/`, 3.21.5 for the older ones. Clone it with `--recurse-submodules`: without its `mimex` data the jar builds, but fails on every program.
