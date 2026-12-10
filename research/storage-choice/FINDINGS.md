# Storage choice: findings and recommended design

This investigation covers research/ARRAY-GAP.md D1–D3. Steps 1–4 of §7 are now built; see §8. §§1–6 describe the compiler before them.

Data sources:

- `bench.py`, for Mist's results, in `results.md`;
- `mindcode_bench.py`, for Mindcode's results, in `mindcode_results.md`. The sources and mlog are in `mindcode/`.

"Steps" means instructions executed in one run of Mist's emulator, or of Mindcode's for the Mindcode rows. Mindcode's emulator starts its count at 1 (`BasicEmulator.step`), so its reported figure is reduced by 1. "Lines" means program size. Every configuration of a benchmark prints the same checksum, and the checksums are non-trivial. For `bool-flags` they were checked against a Python model: 1341, 7519 and 140051.

## 1. Cost of one access

The table shows the instructions each layout adds to a dynamic access, read from the generated code. Every layout pays the same bounds check (2 jumps), so it is left out.

| Layout | Read | Write | Constant index | Lines per element |
|---|---|---|---|---|
| scalar | constant index only | — | 0 | 1 if initialized |
| memory | 0 | 0 | 0 | 1 if unrolled; a fill loop is about 5 lines in total |
| keyed | +2 (`lookup`, `sensor`) | +2 | 0 | 1/6 (`draw triangle`), plus initialization |
| spanned | +4 (`shr`, `add`, a table `read`, `and`) | +4 | 0 | as memory, plus 1 table write per block |
| packed | +6 (`or x 0`, `idiv`, `mod`, `shr`, `and`, `notEqual`) | +5 to +7 (read, modify, write) | +2 to +3 | 1/53 |
| Mindcode compact table, folded | about +5 (set the return, set the index, `select`, `set @counter`, `read`) | about +5 | 0 | about 1, plus 1/6 |

## 2. Benchmarks

The programs are in `bench.py`. "fills as loops" means the same memory layout, with the initialization emitted as a loop.

| Benchmark | N | Memory, unrolled | Memory, fills as loops | Keyed | Spanned | Packed (words in bank) |
|---|---|---|---|---|---|---|
| sequential | 500 | 10,033 / 527 | 11,034 / **31** | — | 18,041 / 543 | — |
| random | 500 | 18,613 / 530 | 19,614 / **34** | — | 27,821 / 546 | — |
| read-heavy | 200 | 26,209 / 221 | 26,610 / **25** | 36,645 / 261 | 47,016 / 236 | — |
| sparse-init | 500 | 2,069 / 522 | 3,070 / **26** | — | 3,320 / 541 | — |
| strings | 500 | 7,278 / 528 | 8,279 / **32** | — | 11,686 / 548 | — |
| bool-flags | 200 | **17,036** / 226 | 17,437 / **30** | 21,026 / 266 | 24,951 / 241 | 37,187 / 45 |
| bool-flags | 500 | **18,556** / 526 | 19,557 / **30** | — | 27,675 / 545 | 39,613 / 51 |
| bool-flags | 2000 | — | — | — | **45,415** / 57 (5 banks) | 51,881 / 79 (1 bank) |
| sieve | 500 | **5,083** / 531 | 6,084 / **35** | — | 8,978 / 554 | 9,406 / 56 |
| sieve | 2000 | — | — | — | 42,647 / 66 (4 banks) | **41,085** / 84 (1 bank) |
| sieve | 2500 (`8_primes`) | — | — | — | 55,777 / 82 (5 banks) | **53,940** / 105 (1 bank) |

Each cell is steps / lines.

### What this says

1. **Packing loses on steps** wherever an unpacked layout fits. It costs 1.8× to 2.2× memory's steps, and 1.14× spanning's on `bool-flags` at 2000. It wins only on the large sieves, by 3–4%. That gain comes from initialization: 48 word stores, against a loop that clears 2,000 to 2,500 elements. Per access, packing is slower; the earlier "packing is cheaper" came from this one program.
2. **Packing does not win on lines once memory is available.** Memory with fills as loops is 25–35 lines, smaller than packing (45–56), and costs only about 2 steps per element for the loop. Packing's line advantage over unrolled memory only measures against the unrolled initialization. Packing is still the only choice in three cases:
   - there is no memory, and the array is bool with more than 262 elements;
   - memory is scarce: one bank holds 53 times as many bools;
   - the program is dominated by initialization, as in the large sieves.
3. **Today's default spends lines freely.** Fills become loops only when the program would exceed the limit, so a 500-element array costs 520 lines to save about 1,000 steps. Choosing between unrolled and loop fills is a size-or-speed trade-off. It is not a matter of which layout to use.
4. **Spanning costs about 1.5× to 1.8× memory's steps** on loops that do mostly array accesses. The extra 4 instructions land on a loop body of roughly 5 to 9.
5. **Bug: dead scalar initialization survives.** `const-index` with N = 500 is scalar storage and 521 lines, although only 3 elements are ever read: the other 497 `set _a0_k 0` lines are dead and survive. At N = 2000 this makes the default fail with "needs 2020 instructions". The fix belongs in dead-code elimination after scalar promotion, not in storage choice.
6. **Missed optimization: initialization that is overwritten before any read is kept.** In `read-heavy`, `[0; N]` is unrolled although the loop `a[i] = …` overwrites every element before reading one: 521 lines. (Mindcode's 16-line bank build isn't comparable: its source declares the array without initializing it.)

## 3. Mindcode's tables (D3)

This section draws on `mindcode/doc/syntax/optimizations/ARRAY-OPTIMIZATION.markdown` and the compiled output in `mindcode/*.mlog`.

- **Up to the content capacity (block: 260),** Mindcode uses the same mechanism as Mist's keyed arrays: `lookup`, then `sensor @name`, then `read` or `write @this`.
- **Above that, without memory,** it uses a compact table:
  - The table is folded: one branch serves two elements, `select name idx < n/2 "a*i" "a*(i+n/2)"` followed by `set @counter ret`.
  - An access sets the return address and the index, jumps into the table, then runs `read` or `write @this name`.
  - The table costs about 1 line per element plus `draw triangle` declarations, and about 5–6 steps per access.
  - Folding needs `select`, which build 160 has (`SelectI` in `LExecutor.java`).
- **Inlined or text-dispatched tables** save a step or two per access, but they copy the table at each use site.

At N = 500 (steps / lines):

| | Mindcode table | Mindcode bank | Mist memory | Mist spanned (cells) | Mist packed, no memory |
|---|---|---|---|---|---|
| random | 30,811 / 626 | 18,606 / 521 | 18,613 / 530 | 27,821 / 546 | — |
| read-heavy | 54,508 / 612 | 32,505 / 16 | **28,009** / 521 | 50,020 / 540 | — |
| bool-flags (old version of the program) | 30,009 / 622 | 16,505 / 517 | 14,509 / 522 | 24,520 / 541 | 43,023 / 55 |

- **Tables against Mist's layouts:**
  - against spanning, tables cost about the same: slightly more steps, more lines;
  - against memory, tables cost 1.65× to 2× the steps.
- **Mist against Mindcode, both with memory:**
  - on `random` they are within 1%;
  - on `read-heavy` Mist is 14% faster, but its build is 505 lines longer, because of the dead initialization in §2.6.
- **Where tables could fit:** without memory, above 262 elements:
  - for numbers, strings and enums, tables are the only option;
  - for bools, a table competes with packing. On `bool-flags` at 500 it is 30,009 / 622 against 43,023 / 55: it trades lines for speed.

## 4. Making spanned access cheaper (D2)

Each spanned access now costs 4 extra steps: `shr`, `add base`, a table `read`, `and`.

| Idea | Saves | Condition |
|---|---|---|
| Put the table at offset 0 of its block | `add`: 1 step per access, 25% of the overhead | The table takes the head of a block instead of its tail |
| Strip-mine sequential loops: an outer loop over blocks, an inner loop with the block fixed | All 4, inside the loop | The index must be affine with a known step, and the range facts are already available. Costs about 3 lines per loop. This is where most spanned accesses are (scans and clearing). |
| Share one bank between nearby indices (`i`, `i+1`) | 3 of the 4, on the repeat | Needs `(i & (C-1)) + 1 < C`, which can rarely be proved |
| With two blocks, compare and jump instead of the table | about 1 | Costs 1 line per access |

Bank lookups are pure, so loop-invariant motion and GVN already share them.

## 5. Making packed access cheaper (D1)

Two of the 6 extra read steps can often be removed:

- `op or x x 0` truncates the index to an integer, as `read` would. It can be dropped only where range analysis proves the index is already an integer, which `floor` and loop counters give. Elsewhere it is needed.
- `op notEqual b b 0` turns the result of `and 1` into a bool. That result is already 0 or 1, which is Mist's bool, so the instruction can always go.

Removing both brings a read down to about +4, the same as spanning. Strength-reducing `idiv` and `mod` in sequential loops, by keeping the word index and the bit index as loop variables, would bring scans down to about +2.

## 6. Recommended design: choose storage by cost

The fixed hierarchy (scalar, then memory, keyed, spanned, packed) gives way to scored candidates for each array group.

**What exists today.** M6 already scores layouts with a cost per access, for example spanned at 4 per access plus 4 for the table. It scores each group alone, in a fixed order of preference, with no loop weights. Initialization is outside the score. The new parts are:

1. **Feasibility as a filter.** The rules of M6 and `packable()` decide which layouts a group may take, not the order in which they are tried.
2. **Weights.** An access counts once per expected execution of its block: the loop's trip count where ranges give one, otherwise 10^depth.
3. **Initialization as part of the candidate.** It may be unrolled, a fill loop, whole words for packing, or dropped when it is dead.
4. **A joint assignment.** All groups are scored together, because they share memory blocks, content categories and the line limit. Groups are few, so every assignment can be tried; above about 6 groups, place them greedily, largest saving first.

**Decision rule.** Take the assignment with the fewest weighted steps that fits the line limit, and break ties on lines. A `--prefer-size` option swaps the two, for programs that need the room.

**What changes in today's results.** Ranking steps first changes three benchmarks:

| Benchmark | Today | Under the cost model |
|---|---|---|
| sieve, N = 2000, 4 banks | spanned, 42,647 steps | packed in 1 bank, 41,085 steps |
| sieve, N = 2500, 5 banks | spanned, 55,777 steps | packed in 1 bank, 53,940 steps |
| const-index, N = 2000 | fails | spanned, 17,021 steps / 44 lines (until §2.5 is fixed, after which it stays scalar) |

Margins are as thin as 3–4%. The weight estimate has not been checked against these measurements and could rank the two sieves either way. Before switching, the model must reproduce the measured ordering on this benchmark set; `bench.py` becomes that check.

**What this means for D1–D3:**

- **D1 (packing).** Packing becomes an ordinary candidate. On this data the model picks it in three cases:
  - initialization dominates, as in the large sieves;
  - memory is too scarce for unpacked storage;
  - a bool array exceeds 262 elements with no memory.

  Its line advantage is not a reason to pick it: memory with a fill loop is smaller. `--pack` stays as a way to force it. The cleanups in §5 come first.
- **D2 (spanning).** Spanning stays an independent candidate. First move its table to offset 0, then strip-mine sequential loops.
- **D3 (tables).** Tables become a candidate only where there is no memory and an array exceeds 262 elements:
  - for numbers, strings and enums, they are the only option;
  - for bools, they are a speed choice against packing.

  Build tables after the cost model, which keeps them out wherever memory or spanning is better.

**Compatibility.**

- Forced choices stay: `prefer`, `--pack`, `--memory`, `--memory-numbers-only`.
- Every output that changes gets a regression test naming the layout it expects.

## 7. Suggested order

1. Fix the dead scalar initialization and the overwritten-before-read initialization (§2.5, §2.6). These are bugs, independent of the design, and they shrink most programs.
2. Packed cleanups (§5).
3. Move the spanned table to offset 0 (§4).
4. Cost-based selection (§6), with `bench.py` as the check that the model ranks candidates the way the measurements do.
5. Strip-mine spanned and packed sequential loops.
6. Tables (D3), for arrays above 262 elements with no memory.

## 8. Built (steps 1–4)

1. **Dead initialization** (OPTIMIZE.md O5): stores to elements no load can read, and stores after which every element is written before any is read (a covering loop, a whole-array copy, or the end of the function). `const-index` went from 521 lines to 24 at N = 500, and compiles at 2,000. `read-heavy` went from 521 lines to 21.
2. **Packed reads:** the `and 1` is the bool; `or i 0` is dropped when `i` isn't negative. Packed programs ran 3–5% fewer steps.
3. **Spanned tables** go at the head of an unused block when one exists, so there is no `add`. If that would cost an array its place, they go where they went before. Spanned programs at 2,000 elements ran 3–19% fewer steps.
4. **Cost model** (STORAGE.md M6): steps first, size second (`--prefer-size` swaps them), each access weighted by its loops' trip counts, packing a candidate, and initializations of more than 1,000 stores costed as fill loops.

`results-model.md` holds the measurements after all four. Across its 42 default rows:

- every default pick is the fastest of the layouts available to it (with banks: memory, keyed, spanned over banks, packed; without: keyed, packed);
- against `results.md`, 19 got faster, 21 are unchanged, 2 now compile that didn't, and none got slower.

Known limits:

- A keyed array that nothing writes after its initialization has that initialization moved to the first-run block (`_constant_inits`), so it runs once, not on every run. The model still charges it on every run, which tilts read-only `bool` arrays without memory toward packing.
- With every bank holding spanned data, the 2,500-entry sieve keeps spanning (55,777 steps) though packing into one bank runs 51,109. The model counts its inner loop 2.6× too often, because a step that varies (`2p`) is taken at its least.

## 9. Built (steps 5–6)

### Step 5: strip-mining (STORAGE.md §5.6)

A counted loop over a spanned or packed array is split at block (or word) boundaries, so `bank` or the word's `load` leaves the inner loop. `results-strip.md` against `results-nostrip.md` (`bench.py --no-strip`), same 126 runs:

| | runs | steps | lines |
|---|---:|---|---|
| changed | 40 | all fewer: −0.5% to −23% | +3 to +10 each |
| unchanged | 86 | identical | identical |

The biggest gains are on walks of whole banks: `sequential` −23%, `strings`/`enum` at 2,000 −15%, `sieve` −10 to −14%, packed `bool-flags` at 2,000 −10%. No run got slower and every output agrees. **It stays on by default**, and is off under `--prefer-size`, which asks for lines first.

### Step 6: `@counter` tables (STORAGE.md §5.7), experimental

`bench.py --tables` → `results-tables.md`: nine workloads at N = 200, 500 and 750, with banks as a reference, without memory (today's default), keyed, packed (bool), a full table, a hybrid (keyed prefix of up to 262, the rest in the table), and both left to the cost model. Every layout printed the same.

Steps executed (lines in brackets), without memory:

| workload | N | today | full table | hybrid | banks, for reference |
|---|---:|---|---|---|---|
| sequential | 200 | keyed 5,666 (264) | 9,666 (470) | = keyed | 4,033 |
| sequential | 500 | doesn't compile | 28,617 (629) | 21,924 (866) | 10,033 |
| sequential | 750 | doesn't compile | 42,908 (920) | 41,418 (670) | 18,103 |
| random | 500 | doesn't compile | 39,297 (632) | 32,288 (869) | 18,613 |
| read-heavy | 500 | doesn't compile | 66,095 (617) | 60,067 (363) | 27,509 |
| strings | 500 | doesn't compile | 19,562 (635) | 13,845 (876) | 7,278 |
| enum | 750 | doesn't compile | 24,887 (926) | 24,039 (680) | 11,131 |
| bool-flags | 500 | packed 40,993 (63) | 39,082 (631) | 31,814 (868) | 18,556 |
| bool-flags | 750 | packed 42,871 (69) | 44,445 (922) | 42,910 (672) | 25,981 |
| sieve | 500 | packed 9,482 (69) | 16,467 (641) | 10,973 (882) | 5,083 |
| sieve | 750 | packed 14,640 (75) | 25,113 (932) | 24,333 (686) | 10,783 |

What it says:

- **Tables' real value is reach.** For number, string and enum arrays of 263 to about 800 elements with no memory, nothing compiles today; a table does. Their cost is two to three times memory's steps and most of the program.
- **Where something already fits, tables lose.** Keyed beats both table forms up to 262 elements (a hybrid there is keyed, at the same cost). Packing beats them on the sieve and on `bool-flags` at 750, by steps and by ten times in lines; the hybrid wins only on `bool-flags` at 500 (−22% steps, for 805 more lines).
- **Hybrid beats full** in steps everywhere (half the elements are two instructions instead of seven), and in lines once initialization runs as a loop. At 500 the hybrid's initialization is still unrolled, so it is larger than the full table.
- **The cost model mostly picks right** with tables enabled: keyed up to 262, scalar for constant indices, a hybrid where nothing else fits. It errs between hybrid and packing: on the sieve at 500 it picks the hybrid (10,973) over packing (9,482), and on `bool-flags` at 750 a hybrid that runs 0.1% more steps in ten times the lines. Packing's costs are the least accurate in the model (§8, known limits), and steps first means 600 extra lines buy nothing back.

Tables are not a consistent improvement where any layout fits, so they are not an ordinary candidate by default. Before they become one, the model would need packing's costs fixed and a tie-break toward fewer lines when steps differ by under a few percent.

### Decided: hybrid tables as the fallback (research/ARRAY-GAP.md D3)

By default a hybrid table is used only for an array every other strategy failed on, packing included, that isn't `bool` and has 263 to 800 elements (STORAGE.md §5.7). `--tables full|hybrid|both` still makes them ordinary candidates, for benchmarking and overrides. Such a program gets the build guard, since entries use `select`; with `--memory-numbers-only` tables are ruled out.

Regression check, `results-fallback.md` (default `bench.py`) against `results-strip.md`, same 138 runs:

- **132 identical** in layout, lines and steps;
- **6 now compile** that failed before: every workload at 500 elements without memory, except the `bool` ones, which pack as before. They match the `--tables hybrid` rows above plus one line and one step for the build guard (`sequential` 867 lines, 21,925 steps);
- the runs at 2,000 elements still fail, past the 800-element cap;
- every output agrees.
