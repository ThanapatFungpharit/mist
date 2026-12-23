# Mist vs Mindcode 3.21.5: paired benchmarks

Reproduce: `python3 research/mindcode-bench/run.py [filter]` (needs `mindcode/toolapp/target/mindcode.jar` and a JDK). `filter` is part of a name or a category; `--write` replaces the tables below. The first 17 programs are in `programs.py`, with their MLOG in `out/`. The other 125 are in `pairs/`, one file for each category; their MLOG goes to `out/pairs/`, which isn't in git.

**Method.** 142 programs, each written once per language with the same algorithm. Every size or seed derives from `@links` (36 in both emulators), so neither compiler can fold a program to a constant. Each prints a result and flushes `message1`. *Lines* = MLOG lines. *Steps* = instructions executed in one run. Mindcode's emulator starts its step counter at 1 (`BasicEmulator.step`), so `run.py` subtracts that 1. Mist is the default pipeline, and Mist `--unsafe` the same with no bounds checks (SEMANTICS.md S20), as Mindcode has none. Mindcode runs under `#set goal = speed` (its default) and `#set goal = size`, at its default optimization level and target (8.2). Each program is compared with the better of the two. Recursive programs use `allocate stack in bank1` in Mindcode, so the like-for-like figure for them is the extra column after each, with `--stack bank1`.

**Checks.** `run.py` fails unless Mist's output is the same as at least one Mindcode goal's, and Mist `--unsafe` prints the same too. It also runs Mindcode's MLOG in Mist's emulator: the output and the step count are the same as in Mindcode's own for every run below that ends. Nothing here was run in the real game.

## What the bounds checks cost

With `--unsafe`, Mist runs 1.6% fewer steps (geometric mean), and its figure against the better Mindcode goal goes from 0.798 to 0.785. Most programs have nothing to gain: 23 run fewer steps, 119 the same and none more. The gains are in programs whose indices come from data:

| program | Mist steps | `--unsafe` steps | fewer | Mist ÷ Mindcode | unsafe ÷ Mindcode |
|---|---:|---:|---:|---:|---:|
| coin-change | 8473 | 6787 | 19.9% | 1.249 | 1.000 |
| union-find | 2518 | 2021 | 19.7% | 0.696 | 0.559 |
| radix-sort | 4488 | 3699 | 17.6% | 0.797 | 0.657 |
| quick-sort | 6475 | 5352 | 17.3% | 0.929 | 0.768 |
| topological-sort | 2975 | 2512 | 15.6% | 0.586 | 0.495 |

So the checks explain little of where Mist loses: 28 programs still run more steps than Mindcode, not 29. Only `elevator` changes sides (1.111 to 0.988). `run-length` goes from 1.177 to 1.118, and `number-names` stays at 1.250.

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
   - *One check for a loop* (not built). `for s in c..top + 1 do { ways[s] += ways[s - c]; }` checks both elements in every pass. Testing `top` once, before the loop, can choose between a copy without checks and the one with them.
   - *The stronger check first.* `s < 137` makes `s - 20 < 137` true, but it comes second, so both ran. Now only the second does (**built**).
2. **Copies at the end of a loop.** `let t = a % b; a = b; b = t;` copies two variables for one `mod`, in both compilers. Mist now writes the body twice, or once for each variable in turn, and the names trade places instead (OPTIMIZE.md O19). Mindcode doesn't. `fib-iter` went from 187 steps to 115, `stair-climb` from 5,768 to 3,605, `gcd-sum` from 22,558 to 15,523 and `integer-sqrt` from 18,557 to 13,571, where Mindcode was ahead before. Copies that hand no value from one variable to another are left, as in `digital-root`.
3. **`a[i] += x` with an unknown `i`.** Mist finds the element's name (`lookup`, `sensor`), reads, adds and writes. Mindcode jumps through a table in a string (`read @counter "…" i`) to an `op add` on the element itself, and back. Mist does so for arrays of up to 8 elements whose index is proven (STORAGE.md M9, `SIZE_MAX`); Mindcode does for any size that fits, two lines an element. Now any access by name can have a table, and the table checks the bounds too (STORAGE.md M10): `counting-sort` went from 8,138 steps to 6,659 and `radix-sort` from 7,087 to 4,488, where Mindcode runs 7,126 and 5,628. `coin-change` and `fewest-coins` still lose: not all their unrolled accesses fit.
4. **An element copied before a test.** In an unrolled loop, `set _v9 _a1_3` comes before `jump … _a1_3 …`, though the element doesn't change while the copy is in use.
5. **`select`.** `if c then { at = i; }` was a jump and at times a `set`. `select` does it in one step whichever way it goes, and Mist now uses it where no way gets longer (CODEGEN.md G17). It also joins paths: `number-names` prints either of two strings, and with `select` Mindcode can merge all its prints into one `format` chain, 76 steps to Mist's 95. The gain in the table is only for the simplest shape; `elevator`, `lru-cache` and `majority-vote` have others.
6. **`x + 0`.** Unrolling `t = 0; … tx + vx * t` leaves `op add x x 0`, kept because it turns `null` into 0. When every use does that too, as in another `op`, it can go.
7. **A test repeated at a loop's entry.** `if n % p == 0 then { while n % p == 0 … }` computes the first `n % p` twice. Mindcode reuses it.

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
| ÷ Mindcode speed | 0.821 | 0.810 | 0.811 | 0.800 |
| ÷ Mindcode size | 0.637 | 0.626 | 0.629 | 0.618 |
| ÷ the better goal of each program | 0.817 | 0.803 | 0.807 | 0.794 |

Steps against the better of Mindcode's goals, by category, with the stack in `bank1`. *Fewer / same / more* counts the programs where Mist runs that many steps against Mindcode. The last column is what the checks cost: Mist `--unsafe` against Mist.

| category | programs | Mist ÷ Mindcode | fewer / same / more | unsafe ÷ Mindcode | fewer / same / more | unsafe ÷ Mist |
|---|---:|---:|---:|---:|---:|---:|
| first | 17 | 0.755 | 13 / 4 / 0 | 0.755 | 13 / 4 / 0 | 1.000 |
| bits | 13 | 0.985 | 6 / 2 / 5 | 0.982 | 6 / 2 / 5 | 0.996 |
| dynamic | 12 | 0.692 | 9 / 0 / 3 | 0.675 | 9 / 0 / 3 | 0.975 |
| graphs | 14 | 0.666 | 14 / 0 / 0 | 0.635 | 14 / 0 / 0 | 0.953 |
| memory | 6 | 0.951 | 6 / 0 / 0 | 0.951 | 6 / 0 / 0 | 1.000 |
| numbers | 18 | 0.757 | 12 / 2 / 4 | 0.757 | 12 / 2 / 4 | 1.000 |
| numeric | 23 | 0.795 | 14 / 0 / 9 | 0.795 | 14 / 0 / 9 | 1.000 |
| sorting | 16 | 0.844 | 15 / 0 / 1 | 0.804 | 15 / 0 / 1 | 0.953 |
| systems | 18 | 0.913 | 12 / 0 / 6 | 0.885 | 14 / 0 / 4 | 0.969 |
| text | 5 | 0.924 | 2 / 1 / 2 | 0.924 | 2 / 1 / 2 | 1.000 |
| all | 142 | 0.807 | 103 / 9 / 30 | 0.794 | 105 / 9 / 28 | 0.983 |

## Every program

Steps in `bank1` are for programs that use a stack. The ratios are to the better Mindcode goal, with the stack in `bank1`.

| program | what it does | mist lines | mist steps | in `bank1` | unsafe lines | unsafe steps | in `bank1` | mc speed lines | mc speed steps | mc size lines | mc size steps | Mist ÷ mc | unsafe ÷ mc |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| sum-squares | loop, one accumulator | 14 | 18006 |  | 14 | 18006 |  | 11 | 18006 | 11 | 18006 | 1.000 | 1.000 |
| fib-iter | two-variable loop | 18 | 115 |  | 18 | 115 |  | 12 | 187 | 12 | 187 | 0.615 | 0.615 |
| fib-rec | recursion, one parameter | 996 | 10681 | 5814 | 996 | 10681 | 5814 | 48 | 6039 | 31 | 6044 | 0.963 | 0.963 |
| gcd-sum | function with a loop, called in nested loops | 996 | 15553 |  | 996 | 15553 |  | 20 | 23008 | 20 | 23008 | 0.676 | 0.676 |
| collatz | while loop, branch on parity | 937 | 38989 |  | 937 | 38989 |  | 20 | 43782 | 20 | 43782 | 0.891 | 0.891 |
| primes-trial | nested loop with break | 999 | 7206 |  | 999 | 7206 |  | 20 | 8700 | 20 | 10124 | 0.828 | 0.828 |
| sieve | array of bool, odd-only sieve | 955 | 1462 |  | 955 | 1462 |  | 233 | 2838 | 75 | 3640 | 0.515 | 0.515 |
| bubble-sort | array of numbers, nested loops, swap | 989 | 2094 |  | 989 | 2094 |  | 809 | 2985 | 56 | 4599 | 0.702 | 0.702 |
| matmul | 4x4 matrix product, array reads | 128 | 128 |  | 128 | 128 |  | 490 | 302 | 60 | 1287 | 0.424 | 0.424 |
| match-dispatch | match / case on a small integer | 53 | 8333 |  | 53 | 8333 |  | 25 | 9167 | 25 | 9167 | 0.909 | 0.909 |
| fizzbuzz | boolean logic, and/or, counters | 60 | 5815 |  | 60 | 5815 |  | 30 | 6395 | 30 | 6395 | 0.909 | 0.909 |
| digit-sum | idiv / mod in a while loop | 999 | 27388 |  | 999 | 27388 |  | 14 | 31558 | 14 | 31558 | 0.868 | 0.868 |
| float-math | sqrt, sin, cos, floor, min, max | 23 | 10086 |  | 23 | 10086 |  | 20 | 10086 | 20 | 10086 | 1.000 | 1.000 |
| small-calls | small non-recursive helpers, many calls | 20 | 7926 |  | 20 | 7926 |  | 17 | 7926 | 17 | 7926 | 1.000 | 1.000 |
| call-twice | one 8-line function with two call sites | 23 | 3610 |  | 23 | 3610 |  | 45 | 14046 | 28 | 28447 | 0.257 | 0.257 |
| print-heavy | string and number prints, straight line | 10 | 10 |  | 10 | 10 |  | 10 | 10 | 10 | 10 | 1.000 | 1.000 |
| unit-ish-search | min / max tracking over a pseudo-random stream | 20 | 16004 |  | 20 | 16004 |  | 18 | 16010 | 18 | 16010 | 1.000 | 1.000 |
| popcount | set bits of 1800 numbers, clearing the lowest each time | 997 | 45240 |  | 997 | 45240 |  | 14 | 45238 | 14 | 45238 | 1.000 | 1.000 |
| gray-code | Gray code there and back | 35 | 10089 |  | 35 | 10089 |  | 24 | 10089 | 22 | 17289 | 1.000 | 1.000 |
| bit-reverse | reverse the 12 bits of each index | 60 | 17289 |  | 60 | 17289 |  | 54 | 17286 | 18 | 28086 | 1.000 | 1.000 |
| crc16 | CRC-16-CCITT of 100 bytes, bit by bit | 259 | 4394 |  | 259 | 4394 |  | 77 | 4783 | 24 | 6483 | 0.919 | 0.919 |
| adler32 | Adler-32 checksum of 1000 bytes | 23 | 10003 |  | 23 | 10003 |  | 18 | 10008 | 18 | 10008 | 1.000 | 1.000 |
| fnv-hash | 24-bit multiply-and-xor hash of 800 bytes | 15 | 5601 |  | 15 | 5601 |  | 11 | 5604 | 11 | 5604 | 0.999 | 0.999 |
| lfsr | period of a 10-bit linear feedback shift register | 13 | 8189 |  | 13 | 8189 |  | 13 | 8189 | 13 | 8189 | 1.000 | 1.000 |
| xorshift | 700 rounds of a 32-bit xorshift generator | 26 | 8402 |  | 26 | 8402 |  | 17 | 8405 | 17 | 8405 | 1.000 | 1.000 |
| hamming | total Hamming distance between 16 words | 1000 | 3601 |  | 1000 | 3601 |  | 787 | 3507 | 37 | 4495 | 1.027 | 1.027 |
| luhn | Luhn check digits of 300 card numbers | 41 | 21918 |  | 41 | 21918 |  | 23 | 21917 | 23 | 21917 | 1.000 | 1.000 |
| tea-cipher | 16 rounds of a 32-bit Feistel cipher, 12 blocks | 334 | 3931 |  | 334 | 3931 |  | 334 | 3964 | 40 | 4756 | 0.992 | 0.992 |
| run-length | run-length encode 120 cells into pairs | 972 | 4037 |  | 970 | 3834 |  | 786 | 3430 | 218 | 4092 | 1.177 | 1.118 |
| hash-table | open addressing: 60 inserts, 120 lookups | 981 | 2880 |  | 981 | 2880 |  | 636 | 3832 | 202 | 5056 | 0.752 | 0.752 |
| knapsack | 0/1 knapsack, 12 items, capacity 50, one row | 781 | 6267 |  | 781 | 6267 |  | 264 | 6838 | 64 | 8244 | 0.916 | 0.916 |
| longest-increasing | longest increasing subsequence of 40 numbers | 975 | 7100 |  | 975 | 7100 |  | 463 | 11129 | 66 | 12440 | 0.638 | 0.638 |
| common-subsequence | longest common subsequence of two 30-letter texts | 992 | 3244 |  | 992 | 3244 |  | 453 | 4774 | 104 | 22423 | 0.680 | 0.680 |
| edit-distance | Levenshtein distance of two 24-letter words | 431 | 4981 |  | 431 | 4981 |  | 992 | 5753 | 97 | 15686 | 0.866 | 0.866 |
| coin-change | ways to pay 100 with six coins | 976 | 8261 |  | 977 | 6793 |  | 715 | 6785 | 71 | 8805 | 1.218 | 1.001 |
| fewest-coins | fewest coins for every sum up to 120 | 973 | 4280 |  | 979 | 3833 |  | 874 | 3614 | 61 | 6369 | 1.184 | 1.061 |
| max-subarray | Kadane's largest sum over a stream of 1000 | 21 | 10001 |  | 21 | 10001 |  | 16 | 10006 | 16 | 10006 | 1.000 | 1.000 |
| grid-paths | cheapest path down a 12 by 12 grid | 986 | 2592 |  | 986 | 2592 |  | 918 | 4125 | 94 | 4643 | 0.628 | 0.628 |
| rod-cutting | best way to cut rods up to length 30 | 979 | 2123 |  | 979 | 2123 |  | 173 | 4954 | 45 | 5631 | 0.429 | 0.429 |
| matrix-chain | cheapest order for a chain of 9 matrices | 475 | 475 |  | 475 | 475 |  | 346 | 3261 | 79 | 3925 | 0.146 | 0.146 |
| subset-sum | reachable sums of 10 numbers, as booleans | 973 | 9067 |  | 973 | 9067 |  | 510 | 9065 | 59 | 10183 | 1.000 | 1.000 |
| stair-climb | ways to climb stairs by 1, 2 or 3, modulo a prime | 52 | 3605 |  | 52 | 3605 |  | 16 | 5768 | 16 | 5768 | 0.625 | 0.625 |
| bfs-grid | breadth-first distance across a 8 by 8 maze | 612 | 911 |  | 602 | 872 |  | 980 | 1243 | 288 | 1806 | 0.733 | 0.702 |
| dijkstra | shortest paths in a dense graph of 12 nodes | 969 | 2004 |  | 971 | 1979 |  | 403 | 3320 | 100 | 4556 | 0.604 | 0.596 |
| floyd-warshall | all shortest paths between 8 nodes | 748 | 2853 |  | 748 | 2853 |  | 525 | 7474 | 63 | 8778 | 0.382 | 0.382 |
| bellman-ford | shortest paths over a list of 40 edges | 994 | 1563 |  | 994 | 1563 |  | 982 | 2540 | 152 | 5374 | 0.615 | 0.615 |
| union-find | disjoint sets with path halving, 50 elements | 991 | 2518 |  | 136 | 2021 |  | 105 | wrong output | 60 | 3617 | 0.696 | 0.559 |
| minimum-tree | Prim's minimum spanning tree, 12 nodes | 972 | 1856 |  | 969 | 1777 |  | 776 | 3452 | 106 | 5120 | 0.538 | 0.515 |
| topological-sort | Kahn's algorithm on 16 tasks | 951 | 2974 |  | 976 | 2512 |  | 594 | wrong output | 139 | 5076 | 0.586 | 0.495 |
| flood-fill | count the islands of a 10 by 10 map with a stack | 893 | 3064 |  | 851 | 2758 |  | 800 | 3192 | 232 | 3395 | 0.960 | 0.864 |
| game-of-life | 5 generations on a 10 by 10 torus | 956 | 14766 |  | 956 | 14766 |  | 889 | 31351 | 244 | 34697 | 0.471 | 0.471 |
| n-queens | solutions for 6 queens by backtracking | 152 | 24191 |  | 149 | 23147 |  | 71 | 30899 | 46 | wrong output | 0.783 | 0.749 |
| permutations | all orders of 6 items by Heap's algorithm | 263 | 16003 |  | 260 | 15548 |  | 56 | 24486 | 49 | 24530 | 0.654 | 0.635 |
| hanoi | towers of Hanoi, recursive, 9 discs | 164 | 38846 | 21450 | 164 | 38846 | 21450 | 91 | 22493 | 53 | 23010 | 0.954 | 0.954 |
| ackermann | Ackermann's function, recursive | 997 | 1520 | 918 | 997 | 1520 | 918 | 67 | 1083 | 41 | 1148 | 0.848 | 0.848 |
| subsets | sum over all 1024 subsets by bit mask | 66 | 30317 |  | 66 | 30317 |  | 66 | 38527 | 33 | 78014 | 0.787 | 0.787 |
| bank-checksum | fill a memory bank, then fold it | 994 | 5452 |  | 994 | 5452 |  | 17 | 6149 | 17 | 6149 | 0.887 | 0.887 |
| bank-reverse | reverse a memory bank in place | 995 | 3198 |  | 995 | 3198 |  | 617 | 3454 | 24 | 4057 | 0.926 | 0.926 |
| bank-histogram | 800 samples counted into a memory cell | 998 | 7390 |  | 998 | 7390 |  | 337 | 7402 | 27 | 7722 | 0.998 | 0.998 |
| bank-sort | insertion sort of 50 numbers in a memory bank | 990 | 5426 |  | 990 | 5426 |  | 890 | 5436 | 33 | 5839 | 0.998 | 0.998 |
| bank-transpose | transpose a 16 by 16 matrix in a memory bank | 997 | 2556 |  | 997 | 2556 |  | 955 | 2602 | 31 | 3982 | 0.982 | 0.982 |
| message-log | a log of records in a memory bank, newest first | 922 | 3518 |  | 922 | 3518 |  | 40 | 3811 | 40 | 3811 | 0.923 | 0.923 |
| prime-factors | sum of the prime factors of 200 numbers | 953 | 8904 |  | 953 | 8904 |  | 22 | 8839 | 21 | 10599 | 1.007 | 1.007 |
| perfect-numbers | perfect numbers below 540 | 991 | 46885 |  | 991 | 46885 |  | 25 | 46350 | 24 | 53907 | 1.012 | 1.012 |
| amicable | amicable pairs with a divisor-sum function | 996 | 14116 |  | 996 | 14116 |  | 39 | 14763 | 34 | 17750 | 0.956 | 0.956 |
| lcm-range | least common multiple of 1 to 20, repeated | 999 | 384 |  | 999 | 384 |  | 169 | 9077 | 23 | 11345 | 0.042 | 0.042 |
| mod-pow | modular exponentiation by squaring | 30 | 19007 |  | 30 | 19007 |  | 22 | 19294 | 22 | 19294 | 0.985 | 0.985 |
| miller-rabin | primes below 2000 by strong tests to bases 2 and 3 | 183 | 107541 |  | 183 | 107541 |  | 81 | 112022 | 56 | 121488 | 0.960 | 0.960 |
| totient | Euler's totient summed over 1 to 300 | 992 | 13886 |  | 992 | 13886 |  | 27 | 13485 | 27 | 16237 | 1.030 | 1.030 |
| happy-numbers | happy numbers below 360 | 992 | 48271 |  | 992 | 48271 |  | 22 | 48810 | 22 | 48810 | 0.989 | 0.989 |
| armstrong | Armstrong numbers of three digits | 27 | 11714 |  | 27 | 11714 |  | 22 | 13510 | 22 | 13510 | 0.867 | 0.867 |
| palindromes | numbers that read the same backwards | 998 | 29802 |  | 998 | 29802 |  | 22 | 32112 | 22 | 32112 | 0.928 | 0.928 |
| extended-gcd | modular inverses by the extended Euclidean algorithm | 999 | 8230 |  | 999 | 8230 |  | 26 | 13238 | 26 | 13238 | 0.622 | 0.622 |
| pythagorean-triples | right triangles with sides up to 72 | 29 | 22420 |  | 29 | 22420 |  | 21 | 22420 | 21 | 22420 | 1.000 | 1.000 |
| integer-sqrt | integer square roots by Newton's method | 36 | 13571 |  | 36 | 13571 |  | 19 | 16243 | 19 | 16243 | 0.835 | 0.835 |
| goldbach | smallest prime splitting each even number | 999 | 15600 |  | 999 | 15600 |  | 57 | 18221 | 36 | 25731 | 0.856 | 0.856 |
| pascal-row | Pascal's triangle in one array, 30 rows | 999 | 2563 |  | 999 | 2563 |  | 199 | 5330 | 45 | 7041 | 0.481 | 0.481 |
| base-convert | digits of numbers in bases 2 to 16 | 782 | 15129 |  | 782 | 15129 |  | 198 | 15113 | 19 | 15144 | 1.001 | 1.001 |
| russian-multiply | multiplication by doubling and halving | 28 | 7824 |  | 28 | 7824 |  | 19 | 7824 | 19 | 7824 | 1.000 | 1.000 |
| digital-root | additive persistence and digital roots | 995 | 34132 |  | 995 | 34132 |  | 23 | 34747 | 23 | 34747 | 0.982 | 0.982 |
| mandelbrot | escape counts on a 12 by 12 grid | 816 | 19125 |  | 816 | 19125 |  | 246 | 30458 | 32 | 31464 | 0.628 | 0.628 |
| newton-sqrt | square roots by Newton's method to a tolerance | 999 | 9813 |  | 999 | 9813 |  | 22 | 9632 | 19 | 10777 | 1.019 | 1.019 |
| bisection | roots of x**3 - x - c by bisection | 997 | 7363 |  | 997 | 7363 |  | 242 | 8300 | 22 | 10750 | 0.887 | 0.887 |
| simpson | Simpson's rule on sin(x) / x | 36 | 3242 |  | 36 | 3242 |  | 17 | 3239 | 17 | 3239 | 1.001 | 1.001 |
| euler-spring | damped spring by Euler steps | 33 | 18018 |  | 33 | 18018 |  | 22 | 18019 | 22 | 18019 | 1.000 | 1.000 |
| runge-kutta | fourth-order Runge-Kutta on logistic growth | 37 | 9306 |  | 37 | 9306 |  | 39 | 10205 | 43 | 15306 | 0.912 | 0.912 |
| projectile | best launch angle against drag | 993 | 5553 |  | 993 | 5553 |  | 287 | 5980 | 31 | 6037 | 0.929 | 0.929 |
| n-body | four bodies under gravity, 20 steps | 208 | 3286 |  | 208 | 3286 |  | 188 | 3114 | 101 | 10527 | 1.055 | 1.055 |
| heat-rod | heat spreading along a rod of 40 cells | 316 | 13886 |  | 316 | 13886 |  | 448 | 41242 | 71 | 73649 | 0.337 | 0.337 |
| moving-average | 16-sample moving average with a ring buffer | 236 | 8398 |  | 236 | 8398 |  | 69 | 10155 | 39 | 9593 | 0.875 | 0.875 |
| pid-controller | PID loop heating a tank to a set point | 37 | 20012 |  | 37 | 20012 |  | 36 | 20011 | 36 | 20011 | 1.000 | 1.000 |
| kalman-filter | one-dimensional Kalman filter on noisy readings | 23 | 10508 |  | 23 | 10508 |  | 22 | 10507 | 22 | 10507 | 1.000 | 1.000 |
| linear-regression | least squares line through 500 points | 41 | 7013 |  | 41 | 7013 |  | 35 | 7021 | 35 | 7021 | 0.999 | 0.999 |
| statistics | mean, deviation, least and greatest of 50 samples | 509 | 509 |  | 509 | 509 |  | 508 | 508 | 55 | 1270 | 1.002 | 1.002 |
| gauss-elimination | solve a 6 by 6 linear system | 290 | 290 |  | 290 | 290 |  | 486 | 1400 | 98 | 2182 | 0.207 | 0.207 |
| horner | a degree 7 polynomial at 300 points | 26 | 6604 |  | 26 | 6604 |  | 25 | 6304 | 25 | 6304 | 1.048 | 1.048 |
| taylor-exp | e to the x by its series | 33 | 8298 |  | 33 | 8298 |  | 19 | 8512 | 19 | 8512 | 0.975 | 0.975 |
| fourier | discrete Fourier transform of 24 samples | 272 | 4090 |  | 272 | 4090 |  | 267 | 4085 | 43 | 8479 | 1.001 | 1.001 |
| convolution | a 5-tap filter over 60 samples | 691 | 691 |  | 691 | 691 |  | 856 | 1700 | 50 | 4248 | 0.406 | 0.406 |
| polygon-area | shoelace area and winding test of 12 corners | 999 | 5968 |  | 999 | 5968 |  | 238 | 11671 | 103 | 56541 | 0.511 | 0.511 |
| bresenham | cells of 70 lines by Bresenham's algorithm | 142 | 16858 |  | 142 | 16858 |  | 32 | 18029 | 32 | 18029 | 0.935 | 0.935 |
| nearest-pair | closest two of 30 points | 989 | 5364 |  | 989 | 5364 |  | 386 | 6543 | 63 | 7655 | 0.820 | 0.820 |
| monte-carlo-pi | pi from 1500 pseudo-random points | 39 | 22189 |  | 39 | 22189 |  | 23 | 22188 | 23 | 22188 | 1.000 | 1.000 |
| insertion-sort | insertion sort of 32 numbers | 994 | 2998 |  | 994 | 2998 |  | 720 | 3326 | 56 | 4354 | 0.901 | 0.901 |
| selection-sort | selection sort of 28 numbers | 987 | 3386 |  | 987 | 3386 |  | 249 | 3653 | 58 | 4360 | 0.927 | 0.927 |
| shell-sort | shell sort of 64 numbers, halving gaps | 988 | 8189 |  | 981 | 8175 |  | 541 | 9416 | 64 | 10075 | 0.870 | 0.868 |
| heap-sort | heap sort of 48 numbers with a sift-down function | 989 | 4769 |  | 989 | 4769 |  | 376 | 7190 | 88 | 8069 | 0.663 | 0.663 |
| merge-sort | bottom-up merge sort of 64 numbers with a second buffer | 912 | 8741 |  | 908 | 8059 |  | 738 | wrong output | 163 | 13227 | 0.661 | 0.609 |
| quick-sort | iterative quicksort of 64 numbers with an explicit stack | 984 | 6455 |  | 509 | 5352 |  | 456 | 6971 | 104 | 7616 | 0.926 | 0.768 |
| counting-sort | counting sort of a stream into 40 buckets | 996 | 6659 |  | 996 | 6659 |  | 409 | 7126 | 45 | 8489 | 0.934 | 0.934 |
| radix-sort | radix sort of 50 numbers, base 10, 4 digits | 935 | 4488 |  | 972 | 3699 |  | 998 | 5628 | 109 | 8723 | 0.797 | 0.657 |
| cocktail-sort | cocktail shaker sort of 24 numbers, stops when sorted | 234 | 3531 |  | 229 | 3035 |  | 199 | 4587 | 82 | 4833 | 0.770 | 0.662 |
| gnome-sort | gnome sort of 24 numbers | 479 | 4495 |  | 937 | 4160 |  | 172 | 6098 | 55 | 6344 | 0.737 | 0.682 |
| comb-sort | comb sort of 48 numbers, shrink factor 1.3 | 344 | 5485 |  | 342 | 5043 |  | 321 | 5901 | 64 | 6387 | 0.930 | 0.855 |
| binary-search | 400 binary searches in a sorted array of 100 | 982 | 25232 |  | 982 | 25232 |  | 191 | 30140 | 51 | never ends | 0.837 | 0.837 |
| quick-select | median of 61 numbers by quickselect | 988 | 1502 |  | 988 | 1502 |  | 289 | 1904 | 56 | never ends | 0.789 | 0.789 |
| linear-search | first index of each of 100 values in an array of 40 | 527 | 3971 |  | 527 | 3971 |  | 287 | 4027 | 38 | 21415 | 0.986 | 0.986 |
| two-sum | count pairs with a given sum, two pointers over a sorted array | 483 | 46913 |  | 483 | 46913 |  | 260 | 56277 | 46 | 61996 | 0.834 | 0.834 |
| majority-vote | Boyer-Moore majority element of an array | 986 | 1372 |  | 986 | 1372 |  | 797 | 1297 | 58 | 2110 | 1.058 | 1.058 |
| stack-machine | a bytecode interpreter running a loop | 425 | 38544 |  | 230 | 33143 |  | 132 | 50801 | 101 | 53682 | 0.759 | 0.652 |
| rpn-calculator | evaluates postfix expressions from a token list | 29 | 691 |  | 29 | 691 |  | 25 | 690 | 83 | never ends | 1.001 | 1.001 |
| state-machine | a door controller with five states | 92 | 11087 |  | 92 | 11087 |  | 43 | 11324 | 41 | 12266 | 0.979 | 0.979 |
| elevator | a lift serving requests from ten floors | 79 | 8949 |  | 75 | 7951 |  | 42 | 8068 | 42 | 8068 | 1.109 | 0.985 |
| vending-machine | coins in, snacks and change out | 83 | 5406 |  | 80 | 5125 |  | 55 | 6250 | 50 | 6270 | 0.865 | 0.820 |
| bank-ledger | transfers between 20 accounts with checks | 430 | 6986 |  | 430 | 6986 |  | 165 | 7380 | 93 | 7453 | 0.947 | 0.947 |
| task-queue | producer and consumer over a ring of 16 slots | 232 | 9166 |  | 232 | 9166 |  | 67 | 10343 | 44 | 10661 | 0.886 | 0.886 |
| priority-queue | binary heap: 60 pushes, then 60 pops | 989 | 7813 |  | 984 | 6105 |  | 86 | 7768 | 84 | 7976 | 1.006 | 0.786 |
| round-robin | a time-sliced scheduler of eight jobs | 190 | 620 |  | 190 | 620 |  | 69 | 779 | 47 | 833 | 0.796 | 0.796 |
| tic-tac-toe | winners of 60 random boards | 108 | 3612 |  | 108 | 3612 |  | 84 | 3728 | 77 | 9609 | 0.969 | 0.969 |
| calendar | weekday of the 13th of each month for 30 years | 113 | 1280 |  | 113 | 1280 |  | 69 | 1370 | 44 | 3572 | 0.934 | 0.934 |
| lru-cache | an 8-entry cache with least-recently-used eviction | 206 | 14296 |  | 206 | 14296 |  | 136 | 15178 | 51 | 47866 | 0.942 | 0.942 |
| battery-guard | generators switched with hysteresis | 48 | 13252 |  | 48 | 13252 |  | 32 | 14255 | 32 | 14255 | 0.930 | 0.930 |
| reactor-model | fuel, heat and coolant with an emergency stop | 64 | 16142 |  | 64 | 16142 |  | 38 | 15377 | 38 | 15377 | 1.050 | 1.050 |
| item-balancer | keeps six stores level by moving from most to least | 435 | 2809 |  | 435 | 2809 |  | 163 | 2798 | 65 | 7314 | 1.004 | 1.004 |
| turret-aim | leads a moving target, solving for time of flight | 48 | 8804 |  | 48 | 8804 |  | 46 | 8404 | 36 | 11204 | 1.048 | 1.048 |
| wave-planner | greedy defence buying over 40 waves | 999 | 679 |  | 999 | 679 |  | 42 | 905 | 48 | 2345 | 0.750 | 0.750 |
| robot-walk | follows a command list on a bounded grid | 345 | 3451 |  | 345 | 3451 |  | 167 | 5563 | 80 | 9067 | 0.620 | 0.620 |
| roman-numerals | 1 to 36 in Roman numerals | 993 | 396 |  | 993 | 396 |  | 24 | 651 | 24 | 651 | 0.608 | 0.608 |
| times-table | a 9 by 9 multiplication table | 562 | 560 |  | 562 | 560 |  | 16 | 558 | 16 | 558 | 1.004 | 1.004 |
| progress-bars | eight status bars with levels | 999 | 231 |  | 999 | 231 |  | 377 | 262 | 22 | 551 | 0.882 | 0.882 |
| clock-format | seconds as hours, minutes and seconds | 341 | 294 |  | 341 | 294 |  | 341 | 294 | 25 | 536 | 1.000 | 1.000 |
| number-names | items counted and named from a table | 874 | 95 |  | 874 | 95 |  | 76 | 76 | 21 | 217 | 1.250 | 1.250 |
<!-- end -->
