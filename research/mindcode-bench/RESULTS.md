# Mist vs Mindcode 3.21.5: paired benchmarks

Reproduce: `cd research/mindcode-bench && PYTHONPATH=.:../../src uv run python run.py [filter]` (needs `mindcode/toolapp/target/mindcode.jar` and a JDK). Sources are in `programs.py`; generated MLOG is in `out/`.

**Method.** 17 programs, each written once per language with the same algorithm. Every size derives from `@links` (36 in both emulators), so neither compiler can fold a program to a constant. Each prints a checksum and flushes `message1`; **all 17 outputs agree across Mist and both Mindcode goals.** *Lines* = MLOG lines. *Steps* = instructions executed in one run, counted in Mist's emulator and in Mindcode's own (`--run`). Mindcode's emulator starts its step counter at 1 (`BasicEmulator.step` in `emulator/mimex/BasicEmulator.java`), so it reports one more than it executes; `run.py` subtracts that 1. Mist is the default pipeline (no memory blocks). Mindcode runs under `#set goal = speed` (its default: loop unrolling, inlining) and `#set goal = size`. `fib-rec` needs `allocate stack in bank1` in Mindcode (without it, Mindcode compiles the program but the run prints no result); Mist needs no memory, and the extra column is Mist with `--stack bank1`, the like-for-like comparison.

| program | mist lines | mist steps | mist+stack steps | mc speed lines | mc speed steps | mc size lines | mc size steps | output |
|---|---:|---:|---:|---:|---:|---:|---:|---|
| sum-squares | 14 | 18006 |  | 11 | 18006 | 11 | 18006 | same |
| fib-iter | 15 | 187 |  | 12 | 187 | 12 | 187 | same |
| fib-rec | 999 | 10727 | 5814 | 48 | 6039 | 31 | 6044 | same |
| gcd-sum | 998 | 22558 |  | 20 | 23008 | 20 | 23008 | same |
| collatz | 382 | 39012 |  | 20 | 43782 | 20 | 43782 | same |
| primes-trial | 73 | 7403 |  | 20 | 8700 | 20 | 10124 | same |
| sieve | 992 | 1878 |  | 233 | 2838 | 75 | 3640 | same |
| bubble-sort | 996 | 2433 |  | 809 | 2985 | 56 | 4599 | same |
| matmul | 128 | 128 |  | 490 | 302 | 60 | 1287 | same |
| match-dispatch | 48 | 8333 |  | 25 | 9167 | 25 | 9167 | same |
| fizzbuzz | 60 | 5815 |  | 30 | 6395 | 30 | 6395 | same |
| digit-sum | 999 | 27388 |  | 14 | 31558 | 14 | 31558 | same |
| float-math | 23 | 10086 |  | 20 | 10086 | 20 | 10086 | same |
| small-calls | 20 | 7926 |  | 17 | 7926 | 17 | 7926 | same |
| call-twice | 47 | 13686 |  | 45 | 14046 | 28 | 28447 | same |
| print-heavy | 10 | 10 |  | 10 | 10 | 10 | 10 | same |
| unit-ish-search | 20 | 16004 |  | 18 | 16010 | 18 | 16010 | same |

## Summary

| Measure (geometric mean over 17) | Mist ÷ Mindcode |
|---|---|
| Steps vs Mindcode speed | 0.91 (0.88 with `fib-rec` on `--stack bank1`) |
| Steps vs Mindcode size | 0.77 (0.74) |

Against the better of Mindcode's two goals on steps, Mist wins 11 programs, ties 5 and loses 1 (`fib-rec` with its default keyed stack). With `fib-rec` on `--stack bank1`, as Mindcode's is, Mist wins 12, ties 5 and loses none.

Steps are the only measure. Lines matter only as the hard 1,000-line limit, which every program here fits, so Mist spends lines freely when they save steps (`sieve`, `bubble-sort`, `gcd-sum`, `digit-sum` and `fib-rec` use 992 to 999).

## Per program (steps, Mist against the better Mindcode goal)

| program | Mist ÷ Mindcode | Mist runs |
|---|---:|---|
| matmul | 0.42 | 58% fewer: fully unrolled, 128 straight-line instructions, no jumps |
| sieve | 0.66 | 34% fewer |
| bubble-sort | 0.82 | 18% fewer |
| primes-trial | 0.85 | 15% fewer |
| digit-sum | 0.87 | 13% fewer |
| collatz | 0.89 | 11% fewer |
| match-dispatch | 0.91 | 9% fewer |
| fizzbuzz | 0.91 | 9% fewer |
| call-twice | 0.97 | 3% fewer |
| gcd-sum | 0.98 | 2% fewer |
| sum-squares, fib-iter, float-math, small-calls, print-heavy, unit-ish-search | 1.00 | the same; `unit-ish-search` is 6 fewer |
| fib-rec | 1.78 | 78% more with the default keyed stack; 4% fewer (5814 against 6039) with `--stack bank1` |

**The ties.** `sum-squares`, `fib-iter`, `float-math` and `small-calls` compile to the same loop shape in both compilers: a guard before the loop, a body that ends in the backward jump, and the same instruction count in setup, body and exit. Mist's code also has an `end` for the zero-trip path, which these runs never reach. `print-heavy` is 10 straight-line instructions in both, with prints merged into one `print`/`format`.

**The loss.** Without `--stack`, Mist's recursion saves and restores through keyed processor variables (CALLS.md C6), which cost more per push and pop than a memory bank's `write`/`read`. With `--stack bank1`, the stack is a memory block and return addresses live on it, as in Mindcode.

## Caveats

- 17 small programs, one input size each. Counts are exact for the given input, not weighted by real workloads, and Mindcode's speed goal is allowed to unroll.
- The `@links` seed makes `n` a run-time value. Programs with fixed small bounds (`bubble-sort`, `matmul`, `sieve`) are where unrolling is free to fire, in both compilers.
- Mist's steps are counted by Mist's emulator and Mindcode's by Mindcode's. Earlier versions of this table did not subtract Mindcode's extra 1, so every Mindcode figure was one step too high.
- Nothing here was run in the real game.
