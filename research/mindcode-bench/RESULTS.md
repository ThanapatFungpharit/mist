# Mist vs Mindcode 3.21.5: paired benchmarks

Reproduce: `cd research/mindcode-bench && PYTHONPATH=. python run.py [filter]` (needs `mindcode/toolapp/target/mindcode.jar` and a JDK). Sources are in `programs.py`; generated MLOG is in `out/`.

**Method.** 17 programs, each written once per language with the same algorithm. Every size derives from `@links` (36 in both emulators), so neither compiler can fold a program to a constant. Each prints a checksum and flushes `message1`; **all 17 outputs agree across Mist and both Mindcode goals.** *Lines* = MLOG lines. *Steps* = instructions executed in one run, counted in Mist's emulator and in Mindcode's own (`--run`). Mist is the default pipeline (no memory blocks). Mindcode runs under `#set goal = speed` (its default: loop unrolling, inlining) and `#set goal = size`. `fib-rec` needs `allocate stack in bank1` in Mindcode; Mist needs no memory, and the extra column is Mist with `--stack bank1`.

| program | mist lines | mist steps | mist+stack steps | mc speed lines | mc speed steps | mc size lines | mc size steps | output |
|---|---:|---:|---:|---:|---:|---:|---:|---|
| sum-squares | 14 | 18009 |  | 11 | 18007 | 11 | 18007 | same |
| fib-iter | 15 | 225 |  | 12 | 188 | 12 | 188 | same |
| fib-rec | 103 | 11658 | 7903 | 48 | 6040 | 31 | 6045 | same |
| gcd-sum | 27 | 30702 |  | 20 | 23009 | 20 | 23009 | same |
| collatz | 26 | 42186 |  | 20 | 43783 | 20 | 43783 | same |
| primes-trial | 26 | 9492 |  | 20 | 8701 | 20 | 10125 | same |
| sieve | 276 | 2873 |  | 233 | 2839 | 75 | 3641 | same |
| bubble-sort | 56 | 3204 |  | 809 | 2986 | 56 | 4600 | same |
| matmul | 106 | 1403 |  | 490 | 303 | 60 | 1288 | same |
| match-dispatch | 33 | 11514 |  | 25 | 9168 | 25 | 9168 | same |
| fizzbuzz | 34 | 6491 |  | 30 | 6396 | 30 | 6396 | same |
| digit-sum | 20 | 40555 |  | 14 | 31559 | 14 | 31559 | same |
| float-math | 23 | 10089 |  | 20 | 10087 | 20 | 10087 | same |
| small-calls | 20 | 7929 |  | 17 | 7927 | 17 | 7927 | same |
| call-twice | 32 | 30249 |  | 45 | 14047 | 28 | 28448 | same |
| print-heavy | 15 | 15 |  | 10 | 11 | 10 | 11 | same |
| unit-ish-search | 23 | 16015 |  | 18 | 16011 | 18 | 16011 | same |

## Summary

| Measure (geometric mean over 17) | Mist ÷ Mindcode |
|---|---|
| Steps vs Mindcode speed | 1.29 (Mist runs 29% more instructions) |
| Steps vs Mindcode size | 1.08 |
| Lines vs Mindcode speed | 0.96 |
| Lines vs Mindcode size | 1.44 |

Against the better of Mindcode's two goals on steps, Mist wins 1 program (`collatz`), ties 0 and loses 16. Mindcode's speed goal buys its lead by growing code (`bubble-sort` 809 lines, `matmul` 490, against Mist's 56 and 106); at equal size the gap is smaller: Mist is within 8% of Mindcode's size goal on steps but 44% bigger.

## Where Mist loses, and why (read from the MLOG)

1. **Loop shape.** Mist leaves a `jump L always` back to a test at the top of outer loops and after inner-loop exits. Mindcode rotates every loop so the test is at the bottom and the exit falls through. In `digit-sum` that is about 5 extra steps per outer iteration (an always-jump, a jump around the inner loop, and register shuffles). Known as rank 1 in `research/OPTIMIZER-RESEARCH.md`.
2. **Phi copies.** `fib-iter` swaps `a, b = b, a + b`. Mist emits `set _t0 _v2; set _v2 _v3; set _v3 _t0` (5 body instructions); Mindcode reorders to 4. Copies at loop heads (`set _v3 _v2`, `set _v2 _v1`) also show up in `gcd-sum` and `digit-sum`. That is a gap in copy coalescing after SSA.
3. **Entry guards.** Mindcode folds a loop's entry test into one comparison against the input (`jump 12 lessThanEq @links 0.02`); Mist tests a copied variable. Same cost, one instruction either way.
4. **Call-heavy code.** `call-twice`: Mist 30249 steps against 14047 (speed, which inlines both call sites) and 28448 (size). Mist's single-call-site inlining does not cover two sites.
5. **Recursion.** Without memory Mist spends 11658 steps on `fib-rec`; with `--stack bank1`, 7903, against Mindcode's 6040. It is the only one of the two that runs recursion with no memory block at all (Mindcode's emulator printed nothing without a stack).
6. **Print merging.** `print-heavy` is 15 lines against 10: Mindcode folds consecutive prints into one `print`/`format`.
7. **Matrix and sort loops.** Mindcode's unrolling wins steps by large factors (`matmul` 303 vs 1403) but at 490 lines. Under the size goal it is 1288 steps in 60 lines against Mist's 1403 in 106, so Mist's keyed array code is also bulkier for tiny arrays.

## Where Mist is ahead or level

- `collatz`: 42186 steps against 43783.
- `sum-squares`, `float-math`, `small-calls`, `unit-ish-search`: within 2 steps of Mindcode (a fixed cost of the `end`/entry shape).
- `sieve`: 2873 steps against 2839 at 276 lines against 233; at the size goal Mindcode is 75 lines but slower (3641).
- Static checking, no stack needed for recursion, and arrays that work without a memory block are not measured here.

## Caveats

- 17 small programs, one input size each. Counts are exact for the given input, not weighted by real workloads, and Mindcode's speed goal is allowed to unroll.
- The `@links` seed makes `n` a run-time value. Programs with fixed small bounds (`bubble-sort`, `matmul`, `sieve`) are where Mindcode's unrolling is free to fire, which exaggerates its lead there.
- Nothing here was run in the real game.
