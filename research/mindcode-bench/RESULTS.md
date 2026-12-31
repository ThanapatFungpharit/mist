# Mist vs Mindcode 3.21.8: paired benchmarks

Reproduce: `python3 research/mindcode-bench/run.py [filter]` (needs `mindcode/toolapp/target/mindcode.jar` and a JDK). `filter` is part of a name or a category; `--write` replaces the tables below. The first 17 programs are in `programs.py`, with their MLOG in `out/`. The other 125 are in `pairs/`, one file for each category; their MLOG goes to `out/pairs/`, which isn't in git.

**Method.** 142 programs, each written once per language with the same algorithm. Sizes or seeds derive from `@links` (36 in both emulators), so that neither compiler can fold a program to a constant. `sieve` is an exception: nothing in it depends on `@links`, and Mist now computes its answer while compiling (2 steps, from 1,462). `pascal-row` uses `@links` only in its final sum, so Mist computes the row itself (92 steps, from 2,262). Without these two, Mist's figure against the better goal is 0.726, not 0.674, and `--unsafe` 0.716, not 0.664. Each prints a result and flushes `message1`. *Lines* = MLOG lines. *Steps* = instructions executed in one run. Mindcode's emulator starts its step counter at 1 (`BasicEmulator.step`), so `run.py` subtracts that 1. Mist is the default pipeline, and Mist `--unsafe` the same with no bounds checks (SEMANTICS.md S20), as Mindcode has none. Mindcode runs under `#set goal = speed` (its default) and `#set goal = size`, at its default optimization level and target (8.2). Each program is compared with the better of the two. Recursive programs use `allocate stack in bank1` in Mindcode, so the like-for-like figure for them is the extra column after each, with `--stack bank1`.

**Checks.** `run.py` fails unless Mist's output is the same as at least one Mindcode goal's, and Mist `--unsafe` prints the same too. It also runs Mindcode's MLOG in Mist's emulator: the output and the step count are the same as in Mindcode's own for every run below that ends. Nothing here was run in the real game.

## What the bounds checks cost

With `--unsafe`, Mist runs 1.4% fewer steps (geometric mean), and its figure against the better Mindcode goal goes from 0.674 to 0.664. Most programs have nothing to gain: 20 run fewer steps, 121 the same and one, `priority-queue`, 4 more (5,755, from 5,751). The gains are in programs whose indices come from data:

| program | Mist steps | `--unsafe` steps | fewer | Mist ÷ Mindcode | unsafe ÷ Mindcode |
|---|---:|---:|---:|---:|---:|
| union-find | 2464 | 2021 | 18.0% | 0.681 | 0.559 |
| quick-sort | 6331 | 5248 | 17.1% | 0.908 | 0.753 |
| coin-change | 6541 | 5532 | 15.4% | 0.964 | 0.815 |
| topological-sort | 2913 | 2479 | 14.9% | 0.574 | 0.488 |
| stack-machine | 38540 | 33139 | 14.0% | 0.759 | 0.652 |

Without the checks 7 programs run more steps than Mindcode, not 9: `run-length` (1.023 to 0.994) and `elevator` (1.009 to 0.873) change sides. Of the 7 left, `newton-sqrt` (1.017), `horner` (1.008) and `n-body` (1.003) lose to Mindcode's `floor(x * 1000)` as one `idiv x 0.001`, which Mist leaves alone as it isn't exact: `floor(0.3 * 10)` is 3 and `0.3 idiv 0.1` is 2. The others lose by 1.3% at most.

## Where Mindcode's program is wrong

Seven runs print a wrong result or never end, while the other goal and Mist agree on the right one. They are marked in the table and left out of the averages.

| program | goal | what happens |
|---|---|---|
| merge-sort, union-find, topological-sort | speed | wrong output |
| n-queens | size | wrong output (40 solutions; there are 4) |
| binary-search, quick-select, rpn-calculator | size | never ends; in `binary-search`, the assignment `hi = mid - 1` is gone |

Two sources were changed, in both languages, because Mindcode could not compile the first version right with either goal: `calendar` (`y % 4 == 0 and (y % 100 != 0 or y % 400 == 0)` as a function's whole body is an internal error) and `ackermann` (`ack(m - 1, ack(m, n - 1))` gives 9, not 15; the inner call now has a name).

## What could be improved

From running both compilers' MLOG line by line and comparing the kinds of instruction each executes. A saving is an upper bound: the geometric mean over the 142 programs if every such step went, with no cost for removing it. They overlap, so they don't add up. They were measured before anything in the table was built; 2 is now built, and 1, 3 and 5 in part.

| # | what Mist runs | saving | programs over 1% | most |
|---|---|---:|---:|---|
| 1 | bounds checks (**in part**, O20, M10) | 2.8% | 29 | `priority-queue`, `stack-machine`, `cocktail-sort` 25% |
| 2 | copies at the end of a loop (**built**, O19) | 2.2% | 18 | `gcd-sum` 44%, `fib-iter` 39%, `stair-climb` 37% |
| 3 | `a[i] += x` as 5 steps, not 3 (**in part**, M10) | 1.3% | 26 | `coin-change`, `heap-sort` 15% |
| 4 | an element copied before a test | 0.5% | 4 | `common-subsequence` 27%, `lru-cache` 18% |
| 5 | a jump around one `set` (**built**, G17) | 0.1% | 6 | `tic-tac-toe`, `item-balancer` 3% |
| 6 | `x + 0` | 0.1% | 2 | `turret-aim` 5% |
| 7 | an operation repeated on the same values | 0.0% | 1 | `totient` 2% |

1. **Bounds checks.** Mindcode has none: a wrong index there silently reads or writes another element or nothing. Mist stops the program, so they must stay unless proven, but many can cost less. Each side is now proven on its own (OPTIMIZE.md O20), and a program can leave them out in an `unsafe` block (SEMANTICS.md S20); no program here does, but the `--unsafe` columns show what that saves.
   - *One test for two.* An index unproven at both ends takes two jumps (`i <= -1`, `i >= n`). The second jump alone is 1.0%, in 17 programs. A key looked up past the end of its table is `null`, but one test of the key can't do both: by the game's source, `read v @this null` reads link 0. A jump table does both for nothing (3).
   - *One check for a loop* (not built). `for s in c..top + 1 { ways[s] += ways[s - c]; }` checks both elements in every pass. Testing `top` once, before the loop, can choose between a copy without checks and the one with them.
   - *The stronger check first.* `s < 137` makes `s - 20 < 137` true, but it comes second, so both ran. Now only the second does (**built**).
2. **Copies at the end of a loop.** `let t = a % b; a = b; b = t;` copies two variables for one `mod`, in both compilers. Mist now writes the body twice, or once for each variable in turn, and the names trade places instead (OPTIMIZE.md O19). Mindcode doesn't. `fib-iter` went from 187 steps to 115, `stair-climb` from 5,768 to 3,605, `gcd-sum` from 22,558 to 15,523 and `integer-sqrt` from 18,557 to 13,571, where Mindcode was ahead before. Copies that hand no value from one variable to another are left, as in `digital-root`.
3. **`a[i] += x` with an unknown `i`.** Mist finds the element's name (`lookup`, `sensor`), reads, adds and writes. Mindcode jumps through a table in a string (`read @counter "…" i`) to an `op add` on the element itself, and back. Mist does so for arrays of up to 8 elements whose index is proven (STORAGE.md M9, `SIZE_MAX`); Mindcode does for any size that fits, two lines an element. Now any access by name can have a table, and the table checks the bounds too (STORAGE.md M10): `counting-sort` went from 8,138 steps to 6,659 and `radix-sort` from 7,087 to 4,488, where Mindcode runs 7,126 and 5,628. `coin-change` and `fewest-coins` still lose: not all their unrolled accesses fit.
4. **An element copied before a test.** In an unrolled loop, `set _v9 _a1_3` comes before `jump … _a1_3 …`, though the element doesn't change while the copy is in use.
5. **`select`.** `if c { at = i; }` was a jump and at times a `set`. `select` does it in one step whichever way it goes, and Mist now uses it where no way gets longer (CODEGEN.md G17). It also joins paths: `number-names` prints either of two strings, and with `select` Mindcode can merge all its prints into one `format` chain, 76 steps to Mist's 95. The gain in the table is only for the simplest shape; `elevator`, `lru-cache` and `majority-vote` have others.
6. **`x + 0`.** Unrolling `t = 0; … tx + vx * t` leaves `op add x x 0`, kept because it turns `null` into 0. When every use does that too, as in another `op`, it can go.
7. **A test repeated at a loop's entry.** `if n % p == 0 { while n % p == 0 … }` computes the first `n % p` twice. Mindcode reuses it.

Two more have no figure. Arrays too large for any category but `block` share it, so each access multiplies the index and adds an offset first: the 120-element arrays of `run-length`, and those of `flood-fill` and `merge-sort`. And Mist leaves some arithmetic alone on purpose: Mindcode turns `floor(y * 100)` into `idiv y 0.01` (`horner`) and `0.8 * @links / 36` into `@links / 45` (`reactor-model`), which saves a step but can round differently.

**The speed level was a guess.** Mist kept the program of the highest unrolling budget that fits, which isn't always the fastest: a higher one can use the room that tail duplication would have spent better. Where the program fills the processor, the next two levels are now finished too and compared by the estimate (DECISIONS.md V8): `topological-sort` went from 4,216 steps to 2,975 and `bank-transpose` from 2,885 to 2,556. The estimate guesses how often loops run, so `goldbach` and `item-balancer` run 0.6% more.

**Built from this analysis.** The figure against the better goal went from 0.896 to 0.831:

- A loop whose values are used anywhere after it can now be unrolled (OPTIMIZE.md O12): 0.879. `lru-cache` ran 47,349 steps before, `tic-tac-toe` 9,207 and `wave-planner` 1,325.
- There are speed levels at 2,000 and 1,000 (DECISIONS.md V8): 0.872. Without them, `selection-sort` and `majority-vote`, which no longer fit at one level once more loops unrolled, lost 11% and 16% by falling to the next. `game-of-life` went from 32,210 steps to 15,222 and `dijkstra` from 2,694 to 2,181; three programs besides `topological-sort` and `bank-transpose` lost 1% to 4%.
- Loops that shift their values copy nothing (O19): 0.859.

The two changes of `main` to declarations (CODEGEN.md G7, G16) then made it 0.858: a few steps fewer in 32 programs, and 12% and 21% fewer in `pascal-row` and `grid-paths`. Two run more: `rod-cutting` 24%, from having the declarations after the program (`--declare-first` avoids it); and `heap-sort` 10%, wherever they go.

Cheaper bounds checks, jump tables at single accesses, `select` and comparing speed levels (O20, M10, G17, V8) made it 0.831, and 31 programs lose, not 39.

Copy propagation past jumps (CODEGEN.md G10) made `lru-cache` 14,296 steps, from 16,291: it copied each element of `used` into a temporary before a jump table and read the copy in every arm, often through a `select` that chose between two equal values. It now runs fewer steps than Mindcode, and 30 programs lose. `n-queens` went from 33,295 steps to 24,191, `stack-machine` from 48,984 to 38,544 and `quick-select` from 1,975 to 1,502.

Constant division folded in the MLOG rewrites, and branches turned around only after tail duplication (CODEGEN.md G10), made it 0.803. In `lcm-range` the least common multiple of 1 to 20 doesn't depend on `@links`: once its loop is unrolled, every division has constant operands, so it folds to a constant and the program runs 75 steps, from 5,119. `roman-numerals` went from 532 steps to 358, `sieve` from 1,607 to 1,462 and `primes-trial` from 7,411 to 7,143. `extended-gcd` runs 2% more, 8,376 steps from 8,198. The same 30 programs lose.

A better estimate of how often lines run (CODEGEN.md G11) made it 0.807, from 0.798, though it is 3.6 times closer: `lcm-range` runs 384 steps, as its copied lines no longer fold all the way, and `roman-numerals` 396, from 358. Without `lcm-range` the mean hardly moves. Again 30 programs lose.

Loops run on constants, ranges that settle branches and one test for several laps (OPTIMIZE.md O21 to O24) made it 0.746, and 21 programs lost. Keeping the blocks of a loop together (CODEGEN.md G4), and computing values in the element they are stored in, reusing operations and wider templates (G10) then made it 0.732, and 12 lose. `n-queens` runs 18% more steps than before, `roman-numerals` 14%, `digit-sum` 7% and `binary-search` 5%: the estimate prefers the new layout there, wrongly.

Reading each element once where a lap before already had it (OPTIMIZE.md O26) makes 8 programs faster and 1 slower, 0.5% fewer steps in the mean over the 142: `insertion-sort` 2,419 steps, from 2,981, `selection-sort` 2,759, from 3,377, `two-sum` 38,485, from 43,050, `shell-sort` 7,489, from 8,128, `item-balancer` 2,622, from 2,806, `merge-sort` 8,228, from 8,677, `bubble-sort` 1,923, from 2,009, and `game-of-life` 14,731, from 14,758. `coin-change` runs 7,560, from 7,320: the estimate chose jump tables for it.

Running each program on made-up inputs while compiling, to weigh its lines (CODEGEN.md G11), makes 25 programs faster and 7 slower than that, 0.7% fewer steps in the mean over the 142: `priority-queue` 5,751 steps, from 8,097, `vending-machine` 4,606, from 5,403, `coin-change` 6,541, from 7,560, `cocktail-sort` 2,460, from 2,755, `pythagorean-triples` 20,560, from 22,420, `heap-sort` 4,452, from 4,702, and `integer-sqrt` 13,211, from 13,680. The slower ones are `roman-numerals` 390, from 358, `reactor-model` 14,748, from 14,589, and by 0.2% or less `selection-sort`, `miller-rabin`, `task-queue`, `hash-table` and `float-math`. `@links` is 36 here, which the trial runs don't use. On 12 values from 1 to 75, the mean is 0.8% fewer, and `roman-numerals` is faster on 8 of them. With `@time` instead, which the trial runs know nothing of, 4 programs are faster and none slower, 0.25% fewer steps in the mean.

The tables below are from 31 December 2026, with Mindcode 3.21.8, whose steps are the same as 3.21.5's in every program. Since the tables before, which came before the last two changes above, Mist's figure went from 0.732 to 0.674, and 9 programs lose, not 12. 65 programs run fewer steps and 6 more: 8.0% fewer in the mean, or 1.5% without `sieve` and `pascal-row`. The largest loss is `roman-numerals`, 467 steps from 390; `reactor-model` runs 1.1% more, and the others 0.2% or less.

Mist also has a limit Mindcode doesn't: three arrays of 100 elements don't fit the names `lookup` can give (STORAGE.md M5), so the first version of `bfs-grid`, on a 10 by 10 grid, needed a memory block. The program here is 8 by 8 in both languages.

## Caveats

- Small programs, one input size each. Counts are exact for the given input, not weighted by real workloads.
- They compute, print and use memory blocks. Neither emulator has units or a world, so no program controls buildings or units.
- Lines matter only as the 1,000-line limit, so Mist spends them freely to save steps.

<!-- generated by run.py --write -->
## Summary

Geometric means of the steps, as a share of Mindcode's. The last two columns keep the recursion stack in `bank1`, as Mindcode does.

| Steps over 142 programs | Mist | Mist `--unsafe` | Mist, `bank1` | Mist `--unsafe`, `bank1` |
|---|---:|---:|---:|---:|
| ÷ Mindcode speed | 0.682 | 0.675 | 0.674 | 0.667 |
| ÷ Mindcode size | 0.530 | 0.522 | 0.524 | 0.516 |
| ÷ the better goal of each program | 0.681 | 0.671 | 0.674 | 0.664 |

Steps against the better of Mindcode's goals, by category, with the stack in `bank1`. *Fewer / same / more* counts the programs where Mist runs that many steps against Mindcode. The last column is what the checks cost: Mist `--unsafe` against Mist.

| category | programs | Mist ÷ Mindcode | fewer / same / more | unsafe ÷ Mindcode | fewer / same / more | unsafe ÷ Mist |
|---|---:|---:|---:|---:|---:|---:|
| first | 17 | 0.432 | 16 / 1 / 0 | 0.432 | 16 / 1 / 0 | 1.000 |
| bits | 13 | 0.903 | 10 / 2 / 1 | 0.901 | 11 / 2 / 0 | 0.998 |
| dynamic | 12 | 0.562 | 12 / 0 / 0 | 0.552 | 12 / 0 / 0 | 0.983 |
| graphs | 14 | 0.655 | 14 / 0 / 0 | 0.627 | 14 / 0 / 0 | 0.957 |
| memory | 6 | 0.849 | 6 / 0 / 0 | 0.849 | 6 / 0 / 0 | 1.000 |
| numbers | 18 | 0.548 | 16 / 1 / 1 | 0.548 | 16 / 1 / 1 | 1.000 |
| numeric | 23 | 0.743 | 18 / 0 / 5 | 0.743 | 18 / 0 / 5 | 1.000 |
| sorting | 16 | 0.772 | 16 / 0 / 0 | 0.734 | 16 / 0 / 0 | 0.952 |
| systems | 18 | 0.786 | 17 / 0 / 1 | 0.770 | 18 / 0 / 0 | 0.980 |
| text | 5 | 0.893 | 3 / 1 / 1 | 0.893 | 3 / 1 / 1 | 1.000 |
| all | 142 | 0.674 | 128 / 5 / 9 | 0.664 | 130 / 5 / 7 | 0.986 |

## Every program

Steps in `bank1` are for programs that use a stack. The ratios are to the better Mindcode goal, with the stack in `bank1`.

| program | what it does | mist lines | mist steps | in `bank1` | unsafe lines | unsafe steps | in `bank1` | mc speed lines | mc speed steps | mc size lines | mc size steps | Mist ÷ mc | unsafe ÷ mc |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| sum-squares | loop, one accumulator | 78 | 14633 |  | 78 | 14633 |  | 11 | 18006 | 11 | 18006 | 0.813 | 0.813 |
| fib-iter | two-variable loop | 24 | 63 |  | 24 | 63 |  | 12 | 187 | 12 | 187 | 0.337 | 0.337 |
| fib-rec | recursion, one parameter | 988 | 8825 | 5345 | 988 | 8825 | 5345 | 48 | 6039 | 31 | 6044 | 0.885 | 0.885 |
| gcd-sum | function with a loop, called in nested loops | 772 | 14972 |  | 772 | 14972 |  | 20 | 23008 | 20 | 23008 | 0.651 | 0.651 |
| collatz | while loop, branch on parity | 964 | 38986 |  | 964 | 38986 |  | 20 | 43782 | 20 | 43782 | 0.890 | 0.890 |
| primes-trial | nested loop with break | 279 | 4924 |  | 279 | 4924 |  | 20 | 8700 | 20 | 10124 | 0.566 | 0.566 |
| sieve | array of bool, odd-only sieve | 2 | 2 |  | 2 | 2 |  | 233 | 2838 | 75 | 3640 | 0.001 | 0.001 |
| bubble-sort | array of numbers, nested loops, swap | 972 | 1923 |  | 972 | 1923 |  | 809 | 2985 | 56 | 4599 | 0.644 | 0.644 |
| matmul | 4x4 matrix product, array reads | 128 | 128 |  | 128 | 128 |  | 490 | 302 | 60 | 1287 | 0.424 | 0.424 |
| match-dispatch | match / case on a small integer | 202 | 6730 |  | 202 | 6730 |  | 25 | 9167 | 25 | 9167 | 0.734 | 0.734 |
| fizzbuzz | boolean logic, and/or, counters | 781 | 3758 |  | 781 | 3758 |  | 30 | 6395 | 30 | 6395 | 0.588 | 0.588 |
| digit-sum | idiv / mod in a while loop | 627 | 29761 |  | 627 | 29761 |  | 14 | 31558 | 14 | 31558 | 0.943 | 0.943 |
| float-math | sqrt, sin, cos, floor, min, max | 179 | 8329 |  | 179 | 8329 |  | 20 | 10086 | 20 | 10086 | 0.826 | 0.826 |
| small-calls | small non-recursive helpers, many calls | 187 | 7253 |  | 187 | 7253 |  | 17 | 7926 | 17 | 7926 | 0.915 | 0.915 |
| call-twice | one 8-line function with two call sites | 62 | 2459 |  | 62 | 2459 |  | 45 | 14046 | 28 | 28447 | 0.175 | 0.175 |
| print-heavy | string and number prints, straight line | 10 | 10 |  | 10 | 10 |  | 10 | 10 | 10 | 10 | 1.000 | 1.000 |
| unit-ish-search | min / max tracking over a pseudo-random stream | 112 | 12258 |  | 112 | 12258 |  | 18 | 16010 | 18 | 16010 | 0.766 | 0.766 |
| popcount | set bits of 1800 numbers, clearing the lowest each time | 551 | 43439 |  | 551 | 43439 |  | 14 | 45238 | 14 | 45238 | 0.960 | 0.960 |
| gray-code | Gray code there and back | 35 | 10089 |  | 35 | 10089 |  | 24 | 10089 | 22 | 17289 | 1.000 | 1.000 |
| bit-reverse | reverse the 12 bits of each index | 237 | 15942 |  | 237 | 15942 |  | 54 | 17286 | 18 | 28086 | 0.922 | 0.922 |
| crc16 | CRC-16-CCITT of 100 bytes, bit by bit | 815 | 4294 |  | 815 | 4294 |  | 77 | 4783 | 24 | 6483 | 0.898 | 0.898 |
| adler32 | Adler-32 checksum of 1000 bytes | 146 | 8175 |  | 146 | 8175 |  | 18 | 10008 | 18 | 10008 | 0.817 | 0.817 |
| fnv-hash | 24-bit multiply-and-xor hash of 800 bytes | 101 | 4854 |  | 101 | 4854 |  | 11 | 5604 | 11 | 5604 | 0.866 | 0.866 |
| lfsr | period of a 10-bit linear feedback shift register | 13 | 8189 |  | 13 | 8189 |  | 13 | 8189 | 13 | 8189 | 1.000 | 1.000 |
| xorshift | 700 rounds of a 32-bit xorshift generator | 147 | 7105 |  | 147 | 7105 |  | 17 | 8405 | 17 | 8405 | 0.845 | 0.845 |
| hamming | total Hamming distance between 16 words | 771 | 3491 |  | 771 | 3491 |  | 787 | 3507 | 37 | 4495 | 0.995 | 0.995 |
| luhn | Luhn check digits of 300 card numbers | 44 | 16218 |  | 44 | 16218 |  | 23 | 21917 | 23 | 21917 | 0.740 | 0.740 |
| tea-cipher | 16 rounds of a 32-bit Feistel cipher, 12 blocks | 331 | 3928 |  | 331 | 3928 |  | 334 | 3964 | 40 | 4756 | 0.991 | 0.991 |
| run-length | run-length encode 120 cells into pairs | 958 | 3510 |  | 960 | 3409 |  | 786 | 3430 | 218 | 4092 | 1.023 | 0.994 |
| hash-table | open addressing: 60 inserts, 120 lookups | 982 | 2882 |  | 982 | 2882 |  | 636 | 3832 | 202 | 5056 | 0.752 | 0.752 |
| knapsack | 0/1 knapsack, 12 items, capacity 50, one row | 980 | 6233 |  | 980 | 6233 |  | 264 | 6838 | 64 | 8244 | 0.912 | 0.912 |
| longest-increasing | longest increasing subsequence of 40 numbers | 961 | 6937 |  | 961 | 6937 |  | 463 | 11129 | 66 | 12440 | 0.623 | 0.623 |
| common-subsequence | longest common subsequence of two 30-letter texts | 992 | 3215 |  | 992 | 3215 |  | 453 | 4774 | 104 | 22423 | 0.673 | 0.673 |
| edit-distance | Levenshtein distance of two 24-letter words | 403 | 4397 |  | 403 | 4397 |  | 992 | 5753 | 97 | 15686 | 0.764 | 0.764 |
| coin-change | ways to pay 100 with six coins | 990 | 6541 |  | 955 | 5532 |  | 715 | 6785 | 71 | 8805 | 0.964 | 0.815 |
| fewest-coins | fewest coins for every sum up to 120 | 959 | 3391 |  | 961 | 3261 |  | 874 | 3614 | 61 | 6369 | 0.938 | 0.902 |
| max-subarray | Kadane's largest sum over a stream of 1000 | 145 | 8173 |  | 145 | 8173 |  | 16 | 10006 | 16 | 10006 | 0.817 | 0.817 |
| grid-paths | cheapest path down a 12 by 12 grid | 986 | 986 |  | 986 | 986 |  | 918 | 4125 | 94 | 4643 | 0.239 | 0.239 |
| rod-cutting | best way to cut rods up to length 30 | 932 | 1944 |  | 932 | 1944 |  | 173 | 4954 | 45 | 5631 | 0.392 | 0.392 |
| matrix-chain | cheapest order for a chain of 9 matrices | 439 | 439 |  | 439 | 439 |  | 346 | 3261 | 79 | 3925 | 0.135 | 0.135 |
| subset-sum | reachable sums of 10 numbers, as booleans | 978 | 8295 |  | 978 | 8295 |  | 510 | 9065 | 59 | 10183 | 0.915 | 0.915 |
| stair-climb | ways to climb stairs by 1, 2 or 3, modulo a prime | 102 | 2291 |  | 102 | 2291 |  | 16 | 5768 | 16 | 5768 | 0.397 | 0.397 |
| bfs-grid | breadth-first distance across a 8 by 8 maze | 609 | 909 |  | 598 | 869 |  | 980 | 1243 | 288 | 1806 | 0.731 | 0.699 |
| dijkstra | shortest paths in a dense graph of 12 nodes | 971 | 2000 |  | 967 | 1975 |  | 403 | 3320 | 100 | 4556 | 0.602 | 0.595 |
| floyd-warshall | all shortest paths between 8 nodes | 744 | 2849 |  | 744 | 2849 |  | 525 | 7474 | 63 | 8778 | 0.381 | 0.381 |
| bellman-ford | shortest paths over a list of 40 edges | 993 | 1562 |  | 993 | 1562 |  | 982 | 2540 | 152 | 5374 | 0.615 | 0.615 |
| union-find | disjoint sets with path halving, 50 elements | 985 | 2464 |  | 136 | 2021 |  | 105 | wrong output | 60 | 3617 | 0.681 | 0.559 |
| minimum-tree | Prim's minimum spanning tree, 12 nodes | 971 | 1853 |  | 970 | 1766 |  | 776 | 3452 | 106 | 5120 | 0.537 | 0.512 |
| topological-sort | Kahn's algorithm on 16 tasks | 984 | 2913 |  | 950 | 2479 |  | 594 | wrong output | 139 | 5076 | 0.574 | 0.488 |
| flood-fill | count the islands of a 10 by 10 map with a stack | 963 | 3033 |  | 963 | 2726 |  | 800 | 3192 | 232 | 3395 | 0.950 | 0.854 |
| game-of-life | 5 generations on a 10 by 10 torus | 964 | 14700 |  | 964 | 14700 |  | 889 | 31351 | 244 | 34697 | 0.469 | 0.469 |
| n-queens | solutions for 6 queens by backtracking | 146 | 24188 |  | 993 | 23848 |  | 71 | 30899 | 46 | wrong output | 0.783 | 0.772 |
| permutations | all orders of 6 items by Heap's algorithm | 254 | 15998 |  | 251 | 15543 |  | 56 | 24486 | 49 | 24530 | 0.653 | 0.635 |
| hanoi | towers of Hanoi, recursive, 9 discs | 156 | 34758 | 20423 | 156 | 34758 | 20423 | 91 | 22493 | 53 | 23010 | 0.908 | 0.908 |
| ackermann | Ackermann's function, recursive | 998 | 1467 | 864 | 998 | 1467 | 864 | 67 | 1083 | 41 | 1148 | 0.798 | 0.798 |
| subsets | sum over all 1024 subsets by bit mask | 184 | 28765 |  | 184 | 28765 |  | 66 | 38527 | 33 | 78014 | 0.747 | 0.747 |
| bank-checksum | fill a memory bank, then fold it | 993 | 4773 |  | 993 | 4773 |  | 17 | 6149 | 17 | 6149 | 0.776 | 0.776 |
| bank-reverse | reverse a memory bank in place | 997 | 2649 |  | 997 | 2649 |  | 617 | 3454 | 24 | 4057 | 0.767 | 0.767 |
| bank-histogram | 800 samples counted into a memory cell | 997 | 5899 |  | 997 | 5899 |  | 337 | 7402 | 27 | 7722 | 0.797 | 0.797 |
| bank-sort | insertion sort of 50 numbers in a memory bank | 990 | 5417 |  | 990 | 5417 |  | 890 | 5436 | 33 | 5839 | 0.997 | 0.997 |
| bank-transpose | transpose a 16 by 16 matrix in a memory bank | 997 | 2410 |  | 997 | 2410 |  | 955 | 2602 | 31 | 3982 | 0.926 | 0.926 |
| message-log | a log of records in a memory bank, newest first | 995 | 3254 |  | 995 | 3254 |  | 40 | 3811 | 40 | 3811 | 0.854 | 0.854 |
| prime-factors | sum of the prime factors of 200 numbers | 994 | 8694 |  | 994 | 8694 |  | 22 | 8839 | 21 | 10599 | 0.984 | 0.984 |
| perfect-numbers | perfect numbers below 540 | 776 | 45736 |  | 776 | 45736 |  | 25 | 46350 | 24 | 53907 | 0.987 | 0.987 |
| amicable | amicable pairs with a divisor-sum function | 996 | 14116 |  | 996 | 14116 |  | 39 | 14763 | 34 | 17750 | 0.956 | 0.956 |
| lcm-range | least common multiple of 1 to 20, repeated | 44 | 82 |  | 44 | 82 |  | 169 | 9077 | 23 | 11345 | 0.009 | 0.009 |
| mod-pow | modular exponentiation by squaring | 30 | 19007 |  | 30 | 19007 |  | 22 | 19294 | 22 | 19294 | 0.985 | 0.985 |
| miller-rabin | primes below 2000 by strong tests to bases 2 and 3 | 186 | 107638 |  | 186 | 107638 |  | 81 | 112022 | 56 | 121488 | 0.961 | 0.961 |
| totient | Euler's totient summed over 1 to 300 | 999 | 12265 |  | 999 | 12265 |  | 27 | 13485 | 27 | 16237 | 0.910 | 0.910 |
| happy-numbers | happy numbers below 360 | 109 | 41277 |  | 109 | 41277 |  | 22 | 48810 | 22 | 48810 | 0.846 | 0.846 |
| armstrong | Armstrong numbers of three digits | 994 | 9011 |  | 994 | 9011 |  | 22 | 13510 | 22 | 13510 | 0.667 | 0.667 |
| palindromes | numbers that read the same backwards | 31 | 29243 |  | 31 | 29243 |  | 22 | 32112 | 22 | 32112 | 0.911 | 0.911 |
| extended-gcd | modular inverses by the extended Euclidean algorithm | 996 | 7564 |  | 996 | 7564 |  | 26 | 13238 | 26 | 13238 | 0.571 | 0.571 |
| pythagorean-triples | right triangles with sides up to 72 | 69 | 20560 |  | 69 | 20560 |  | 21 | 22420 | 21 | 22420 | 0.917 | 0.917 |
| integer-sqrt | integer square roots by Newton's method | 36 | 13211 |  | 36 | 13211 |  | 19 | 16243 | 19 | 16243 | 0.813 | 0.813 |
| goldbach | smallest prime splitting each even number | 997 | 13709 |  | 997 | 13709 |  | 57 | 18221 | 36 | 25731 | 0.752 | 0.752 |
| pascal-row | Pascal's triangle in one array, 30 rows | 92 | 92 |  | 92 | 92 |  | 199 | 5330 | 45 | 7041 | 0.017 | 0.017 |
| base-convert | digits of numbers in bases 2 to 16 | 782 | 15129 |  | 782 | 15129 |  | 198 | 15113 | 19 | 15144 | 1.001 | 1.001 |
| russian-multiply | multiplication by doubling and halving | 19 | 7824 |  | 19 | 7824 |  | 19 | 7824 | 19 | 7824 | 1.000 | 1.000 |
| digital-root | additive persistence and digital roots | 998 | 34117 |  | 998 | 34117 |  | 23 | 34747 | 23 | 34747 | 0.982 | 0.982 |
| mandelbrot | escape counts on a 12 by 12 grid | 773 | 19125 |  | 773 | 19125 |  | 246 | 30458 | 32 | 31464 | 0.628 | 0.628 |
| newton-sqrt | square roots by Newton's method to a tolerance | 799 | 9796 |  | 799 | 9796 |  | 22 | 9632 | 19 | 10777 | 1.017 | 1.017 |
| bisection | roots of x**3 - x - c by bisection | 996 | 7345 |  | 996 | 7345 |  | 242 | 8300 | 22 | 10750 | 0.885 | 0.885 |
| simpson | Simpson's rule on sin(x) / x | 82 | 2232 |  | 82 | 2232 |  | 17 | 3239 | 17 | 3239 | 0.689 | 0.689 |
| euler-spring | damped spring by Euler steps | 992 | 13767 |  | 992 | 13767 |  | 22 | 18019 | 22 | 18019 | 0.764 | 0.764 |
| runge-kutta | fourth-order Runge-Kutta on logistic growth | 182 | 8806 |  | 182 | 8806 |  | 39 | 10205 | 43 | 15306 | 0.863 | 0.863 |
| projectile | best launch angle against drag | 997 | 5553 |  | 997 | 5553 |  | 287 | 5980 | 31 | 6037 | 0.929 | 0.929 |
| n-body | four bodies under gravity, 20 steps | 196 | 3122 |  | 196 | 3122 |  | 188 | 3114 | 101 | 10527 | 1.003 | 1.003 |
| heat-rod | heat spreading along a rod of 40 cells | 310 | 13762 |  | 310 | 13762 |  | 448 | 41242 | 71 | 73649 | 0.334 | 0.334 |
| moving-average | 16-sample moving average with a ring buffer | 999 | 8183 |  | 999 | 8183 |  | 69 | 10155 | 39 | 9593 | 0.853 | 0.853 |
| pid-controller | PID loop heating a tank to a set point | 125 | 18092 |  | 125 | 18092 |  | 36 | 20011 | 36 | 20011 | 0.904 | 0.904 |
| kalman-filter | one-dimensional Kalman filter on noisy readings | 140 | 9248 |  | 140 | 9248 |  | 22 | 10507 | 22 | 10507 | 0.880 | 0.880 |
| linear-regression | least squares line through 500 points | 160 | 6567 |  | 160 | 6567 |  | 35 | 7021 | 35 | 7021 | 0.935 | 0.935 |
| statistics | mean, deviation, least and greatest of 50 samples | 509 | 509 |  | 509 | 509 |  | 508 | 508 | 55 | 1270 | 1.002 | 1.002 |
| gauss-elimination | solve a 6 by 6 linear system | 289 | 289 |  | 289 | 289 |  | 486 | 1400 | 98 | 2182 | 0.206 | 0.206 |
| horner | a degree 7 polynomial at 300 points | 131 | 6354 |  | 131 | 6354 |  | 25 | 6304 | 25 | 6304 | 1.008 | 1.008 |
| taylor-exp | e to the x by its series | 995 | 6780 |  | 995 | 6780 |  | 19 | 8512 | 19 | 8512 | 0.797 | 0.797 |
| fourier | discrete Fourier transform of 24 samples | 271 | 4089 |  | 271 | 4089 |  | 267 | 4085 | 43 | 8479 | 1.001 | 1.001 |
| convolution | a 5-tap filter over 60 samples | 691 | 691 |  | 691 | 691 |  | 856 | 1700 | 50 | 4248 | 0.406 | 0.406 |
| polygon-area | shoelace area and winding test of 12 corners | 995 | 5964 |  | 995 | 5964 |  | 238 | 11671 | 103 | 56541 | 0.511 | 0.511 |
| bresenham | cells of 70 lines by Bresenham's algorithm | 693 | 16857 |  | 693 | 16857 |  | 32 | 18029 | 32 | 18029 | 0.935 | 0.935 |
| nearest-pair | closest two of 30 points | 978 | 4910 |  | 978 | 4910 |  | 386 | 6543 | 63 | 7655 | 0.750 | 0.750 |
| monte-carlo-pi | pi from 1500 pseudo-random points | 992 | 19488 |  | 992 | 19488 |  | 23 | 22188 | 23 | 22188 | 0.878 | 0.878 |
| insertion-sort | insertion sort of 32 numbers | 939 | 2419 |  | 939 | 2419 |  | 720 | 3326 | 56 | 4354 | 0.727 | 0.727 |
| selection-sort | selection sort of 28 numbers | 990 | 2764 |  | 990 | 2764 |  | 249 | 3653 | 58 | 4360 | 0.757 | 0.757 |
| shell-sort | shell sort of 64 numbers, halving gaps | 923 | 7489 |  | 918 | 6536 |  | 541 | 9416 | 64 | 10075 | 0.795 | 0.694 |
| heap-sort | heap sort of 48 numbers with a sift-down function | 939 | 4452 |  | 939 | 4452 |  | 376 | 7190 | 88 | 8069 | 0.619 | 0.619 |
| merge-sort | bottom-up merge sort of 64 numbers with a second buffer | 883 | 8228 |  | 803 | 7088 |  | 738 | wrong output | 163 | 13227 | 0.622 | 0.536 |
| quick-sort | iterative quicksort of 64 numbers with an explicit stack | 921 | 6331 |  | 425 | 5248 |  | 456 | 6971 | 104 | 7616 | 0.908 | 0.753 |
| counting-sort | counting sort of a stream into 40 buckets | 999 | 6655 |  | 999 | 6655 |  | 409 | 7126 | 45 | 8489 | 0.934 | 0.934 |
| radix-sort | radix sort of 50 numbers, base 10, 4 digits | 913 | 4252 |  | 963 | 3666 |  | 998 | 5628 | 109 | 8723 | 0.756 | 0.651 |
| cocktail-sort | cocktail shaker sort of 24 numbers, stops when sorted | 972 | 2460 |  | 972 | 2460 |  | 199 | 4587 | 82 | 4833 | 0.536 | 0.536 |
| gnome-sort | gnome sort of 24 numbers | 248 | 4471 |  | 241 | 4136 |  | 172 | 6098 | 55 | 6344 | 0.733 | 0.678 |
| comb-sort | comb sort of 48 numbers, shrink factor 1.3 | 937 | 5087 |  | 941 | 4645 |  | 321 | 5901 | 64 | 6387 | 0.862 | 0.787 |
| binary-search | 400 binary searches in a sorted array of 100 | 980 | 26440 |  | 980 | 26440 |  | 191 | 30140 | 51 | never ends | 0.877 | 0.877 |
| quick-select | median of 61 numbers by quickselect | 927 | 1428 |  | 927 | 1428 |  | 289 | 1904 | 56 | never ends | 0.750 | 0.750 |
| linear-search | first index of each of 100 values in an array of 40 | 527 | 3971 |  | 527 | 3971 |  | 287 | 4027 | 38 | 21415 | 0.986 | 0.986 |
| two-sum | count pairs with a given sum, two pointers over a sorted array | 988 | 38485 |  | 988 | 38485 |  | 260 | 56277 | 46 | 61996 | 0.684 | 0.684 |
| majority-vote | Boyer-Moore majority element of an array | 999 | 1260 |  | 999 | 1260 |  | 797 | 1297 | 58 | 2110 | 0.971 | 0.971 |
| stack-machine | a bytecode interpreter running a loop | 382 | 38540 |  | 205 | 33139 |  | 132 | 50801 | 101 | 53682 | 0.759 | 0.652 |
| rpn-calculator | evaluates postfix expressions from a token list | 109 | 454 |  | 109 | 454 |  | 25 | 690 | 83 | never ends | 0.658 | 0.658 |
| state-machine | a door controller with five states | 500 | 9330 |  | 500 | 9330 |  | 43 | 11324 | 41 | 12266 | 0.824 | 0.824 |
| elevator | a lift serving requests from ten floors | 679 | 8142 |  | 617 | 7040 |  | 42 | 8068 | 42 | 8068 | 1.009 | 0.873 |
| vending-machine | coins in, snacks and change out | 222 | 4606 |  | 215 | 4325 |  | 55 | 6250 | 50 | 6270 | 0.737 | 0.692 |
| bank-ledger | transfers between 20 accounts with checks | 996 | 6309 |  | 996 | 6309 |  | 165 | 7380 | 93 | 7453 | 0.855 | 0.855 |
| task-queue | producer and consumer over a ring of 16 slots | 993 | 6864 |  | 993 | 6864 |  | 67 | 10343 | 44 | 10661 | 0.664 | 0.664 |
| priority-queue | binary heap: 60 pushes, then 60 pops | 978 | 5751 |  | 988 | 5755 |  | 86 | 7768 | 84 | 7976 | 0.740 | 0.741 |
| round-robin | a time-sliced scheduler of eight jobs | 109 | 323 |  | 109 | 323 |  | 69 | 779 | 47 | 833 | 0.415 | 0.415 |
| tic-tac-toe | winners of 60 random boards | 198 | 3579 |  | 198 | 3579 |  | 84 | 3728 | 77 | 9609 | 0.960 | 0.960 |
| calendar | weekday of the 13th of each month for 30 years | 478 | 1264 |  | 478 | 1264 |  | 69 | 1370 | 44 | 3572 | 0.923 | 0.923 |
| lru-cache | an 8-entry cache with least-recently-used eviction | 179 | 14208 |  | 179 | 14208 |  | 136 | 15178 | 51 | 47866 | 0.936 | 0.936 |
| battery-guard | generators switched with hysteresis | 998 | 11411 |  | 998 | 11411 |  | 32 | 14255 | 32 | 14255 | 0.800 | 0.800 |
| reactor-model | fuel, heat and coolant with an emergency stop | 162 | 14748 |  | 162 | 14748 |  | 38 | 15377 | 38 | 15377 | 0.959 | 0.959 |
| item-balancer | keeps six stores level by moving from most to least | 412 | 2622 |  | 412 | 2622 |  | 163 | 2798 | 65 | 7314 | 0.937 | 0.937 |
| turret-aim | leads a moving target, solving for time of flight | 169 | 8254 |  | 169 | 8254 |  | 46 | 8404 | 36 | 11204 | 0.982 | 0.982 |
| wave-planner | greedy defence buying over 40 waves | 999 | 608 |  | 999 | 608 |  | 42 | 905 | 48 | 2345 | 0.672 | 0.672 |
| robot-walk | follows a command list on a bounded grid | 344 | 3450 |  | 344 | 3450 |  | 167 | 5563 | 80 | 9067 | 0.620 | 0.620 |
| roman-numerals | 1 to 36 in Roman numerals | 988 | 467 |  | 988 | 467 |  | 24 | 651 | 24 | 651 | 0.717 | 0.717 |
| times-table | a 9 by 9 multiplication table | 993 | 558 |  | 993 | 558 |  | 16 | 558 | 16 | 558 | 1.000 | 1.000 |
| progress-bars | eight status bars with levels | 996 | 221 |  | 996 | 221 |  | 377 | 262 | 22 | 551 | 0.844 | 0.844 |
| clock-format | seconds as hours, minutes and seconds | 308 | 272 |  | 308 | 272 |  | 341 | 294 | 25 | 536 | 0.925 | 0.925 |
| number-names | items counted and named from a table | 646 | 77 |  | 646 | 77 |  | 76 | 76 | 21 | 217 | 1.013 | 1.013 |
<!-- end -->
