# Open work

What isn't done yet. What is done is described by the documents of the [index](README.md) and listed in the [changelog](../CHANGELOG.md). [DECISIONS.md](DECISIONS.md) has ideas for the language, under *Later*.

## Optimizer

- **The first laps of a loop peeled** while its values are constant, as in `for r in 0..@links` over work that only depends on `r`. Tail duplication does it only by luck (OPTIMIZE.md O21, CODEGEN.md G10).
- **A frequency estimate on the MLOG lines themselves**: branch probabilities carried through the line rewrites, so that they keep the flow, and a copy's fall-through known exactly. A first try chose slower programs and was too slow for the beam search (CODEGEN.md G11).

- **One bounds check for a whole loop.** `for s in c..top + 1 { ways[s] += ways[s - c]; }` checks both elements in every pass. Testing `top` once, before the loop, could choose between a copy without checks and the loop as it is. Without any checks, `coin-change` runs 15% fewer instructions, which is the most this can save there (`research/mindcode-bench/RESULTS.md`).
- **Programs about the world, measured at work.** `03_reactors_safety` runs 16 of its 996 lines in the benchmark, as no reactor is linked there, so what it wastes with reactors goes unseen.

## Helper processors

- **Placement that splits one function's calls** between helpers, with a copy on each, and that runs a loop's laps on several helpers (CALLS.md C8).

## To confirm in the game

- The build whose content is in `content/v8.txt` still has to be named (STORAGE.md §8.1).
